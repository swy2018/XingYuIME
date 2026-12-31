#!/usr/bin/env python3
"""
Train & export XingYu IME Pure-Rust INT8 Bidirectional Phonetic-Contrastive Neural LM Reranker (XYNR v1).

100% Commercial-Safe Open-Source Provenance (Apache-2.0 / CC-BY-4.0 ONLY — zero GPL/NC/SA, zero test leakage):
  - opencsg/Fineweb-Edu-Chinese-V2.1 (Apache-2.0)
  - BAAI/IndustryCorpus2 Chinese programming/tech (Apache-2.0)
  - suolyer/webqa (Apache-2.0)
  - Wanxiang CC-BY-4.0 base/mingren/diming/yiren dictionaries for pinyin homophone clusters & entity coverage

Architecture (XYNR v1, ~11.71 MB INT8, zero-copy Rust readable):
  - Vocab V = 6144 (0=PAD, 1=BOS, 2=EOS, 3=UNK, 4..6143 = sorted CJK/digit chars)
  - Context window radius R = 4 -> 8 slots [-4, -3, -2, -1, +1, +2, +3, +4]
  - E_u: [V, 96] char context embeddings -> concat 8 slots = 768
  - E_bg: [65536, 128] deterministic SplitMix-hashed context bigram/trigram table (7 features averaged)
  - SwiGLU MLP: 896 -> 384 (gate & up) -> 256 (down) -> RMSNorm
  - Self-Normalized Output Head: W_out [V, 256] + b_out [V] trained with:
      L = L_ce_full + 0.05 * mean(logsumexp(logits)^2) + 0.65 * L_homophone_ce
    so inference needs ZERO full-vocab softmax: score(c_t | ctx) = dot(W_out[c_t], h) + b_out[c_t]!
"""

import argparse
import hashlib
import json
import math
import os
import random
import re
import struct
import sys
import time
import unicodedata
from collections import Counter, defaultdict

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

PAD_ID = 0
BOS_ID = 1
EOS_ID = 2
UNK_ID = 3
VOCAB_SIZE = 6144
EMB_DIM = 96
BG_BUCKETS = 65536
BG_MASK = BG_BUCKETS - 1
BG_DIM = 128
HIDDEN_DIM = 384
OUT_DIM = 256
WIN_RADIUS = 4
IN_DIM = 2 * WIN_RADIUS * EMB_DIM + BG_DIM  # 896

TONE_MAP = str.maketrans({
    "ā": "a", "á": "a", "ǎ": "a", "à": "a",
    "ē": "e", "é": "e", "ě": "e", "è": "e",
    "ī": "i", "í": "i", "ǐ": "i", "ì": "i",
    "ō": "o", "ó": "o", "ǒ": "o", "ò": "o",
    "ū": "u", "ú": "u", "ǔ": "u", "ù": "u",
    "ǖ": "v", "ǘ": "v", "ǚ": "v", "ǜ": "v", "ü": "v",
    "ń": "n", "ň": "n", "ǹ": "n", "ḿ": "m",
})

CJK_RUN_RE = re.compile(r"[\u4e00-\u9fff]{3,80}")
# R4-32: Unbounded eval CJK run regex so 3-char windows spanning an 80-char boundary are NEVER dropped!
CJK_EVAL_RUN_RE = re.compile(r"[\u4e00-\u9fff]{2,}")

# Exact 64-bit SplitMix hash matching core/xingyu-core/src/neural_reranker.rs bit-for-bit!
C_SLOT = np.uint64(0x9E3779B97F4A7C15)
C_A = np.uint64(0xBF58476D1CE4E5B9)
C_B = np.uint64(0x94D049BB133111EB)
C_C = np.uint64(0xD6E8FEB86659FD93)


def bg_hash_np(slot: int, a: np.ndarray, b: np.ndarray, c: np.ndarray) -> np.ndarray:
    x = (
        np.uint64(slot) * C_SLOT
        ^ a.astype(np.uint64) * C_A
        ^ b.astype(np.uint64) * C_B
        ^ c.astype(np.uint64) * C_C
    )
    x ^= x >> np.uint64(30)
    x *= C_A
    x ^= x >> np.uint64(27)
    x *= C_B
    x ^= x >> np.uint64(31)
    return (x & np.uint64(BG_MASK)).astype(np.int64)


def bg_hash_py(slot: int, a: int, b: int, c: int) -> int:
    m64 = 0xFFFFFFFFFFFFFFFF
    x = (
        ((slot * 0x9E3779B97F4A7C15) & m64)
        ^ ((a * 0xBF58476D1CE4E5B9) & m64)
        ^ ((b * 0x94D049BB133111EB) & m64)
        ^ ((c * 0xD6E8FEB86659FD93) & m64)
    )
    x ^= x >> 30
    x = (x * 0xBF58476D1CE4E5B9) & m64
    x ^= x >> 27
    x = (x * 0x94D049BB133111EB) & m64
    x ^= x >> 31
    return x & BG_MASK


def _norm_cjk(s: str) -> str:
    return unicodedata.normalize("NFKC", s).strip()


# R3-33: Versioned held-out evaluation manifest (exact record counts + SHA-256 content digests)
# so truncated, replaced, or duplicated eval files are ALWAYS rejected before training!
EXPECTED_EVAL_MANIFEST = {
    "corpus_10k.jsonl": {
        "records": 10_000,
        "sha256": "9972b0aca1dbba0c598eb14edb55eb22927bd373a7c10292d0080f2f7ab7716d",
    },
    "corpus_1m.tsv": {
        "records": 1_061_711,
        "sha256": "76184eeab76a049c50d99ce45800230fb56b6af687553ad0787155ef527b0832",
    },
}


def _sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def load_eval_blocklist(scratch_dir: str, verify_manifest: bool = True) -> tuple:
    """ML01 + R2-33 + R2-34 + R3-31 + R3-33: Strictly verify eval manifest (record count + SHA-256 digest)
    and load ALL held-out evaluation sets, building unified normalized overlap guards for BOTH `corpus_10k.jsonl`
    AND `corpus_1m.tsv`:
    - `blocked_exact`: every normalized CJK run (len >= 2) from BOTH eval files
    - `blocked_sub_3`: EVERY normalized 3-char substring extracted from ALL eval runs (len >= 3) across BOTH files!
    - `blocked_ent_3_6`: union of `blocked_sub_3` and `blocked_sub_4_6`
    - `blocked_sub_4_6`: normalized 4..6-char windows from BOTH files
    - `blocked_long_6`: normalized >=6-char exact runs and 6/8-char windows from BOTH files.
    """
    p10k = os.path.join(scratch_dir, "corpus_10k.jsonl")
    p1m = os.path.join(scratch_dir, "corpus_1m.tsv")
    if not os.path.exists(p10k) or not os.path.exists(p1m):
        raise FileNotFoundError(
            f"[leakage-guard] Missing required held-out eval files in {scratch_dir!r} "
            f"(corpus_10k.jsonl={os.path.exists(p10k)}, corpus_1m.tsv={os.path.exists(p1m)}). "
            "Aborting training to guarantee strict zero eval leakage."
        )

    if verify_manifest:
        for fname, path in (("corpus_10k.jsonl", p10k), ("corpus_1m.tsv", p1m)):
            expected = EXPECTED_EVAL_MANIFEST[fname]
            actual_sha = _sha256_file(path)
            if actual_sha != expected["sha256"]:
                raise ValueError(
                    f"[leakage-guard] SHA-256 mismatch for {fname}: expected {expected['sha256']}, "
                    f"got {actual_sha}. Refusing to train against modified or truncated eval set!"
                )

    blocked_exact = set()
    blocked_sub_3 = set()
    blocked_sub_4_6 = set()
    blocked_long_6 = set()
    unique_10k = set()
    unique_1m = set()

    def register_eval_text(exp: str):
        norm = _norm_cjk(exp)
        for run in CJK_EVAL_RUN_RE.findall(norm):
            L = len(run)
            if L >= 2:
                blocked_exact.add(run)
            if L >= 3:
                for i in range(0, L - 2):
                    blocked_sub_3.add(run[i : i + 3])
            for span in (4, 5, 6):
                if L >= span:
                    for i in range(0, L - span + 1):
                        blocked_sub_4_6.add(run[i : i + span])
            if L >= 6:
                blocked_long_6.add(run)
                blocked_long_6.add(run[:6])
                blocked_long_6.add(run[-6:])
                if L >= 8:
                    blocked_long_6.add(run[:8])
                    blocked_long_6.add(run[-8:])

    n10k = 0
    with open(p10k, encoding="utf-8") as f:
        for lineno, line in enumerate(f, start=1):
            s = line.strip()
            if not s:
                continue
            try:
                obj = json.loads(s)
            except json.JSONDecodeError as exc:
                raise ValueError(f"[leakage-guard] Malformed JSON in {p10k}:{lineno}: {exc}") from exc
            if not isinstance(obj, dict):
                raise ValueError(f"[leakage-guard] Non-object JSON record in {p10k}:{lineno}")
            exp = obj.get("expected")
            if not isinstance(exp, str) or not exp.strip():
                raise ValueError(f"[leakage-guard] Missing or empty 'expected' in {p10k}:{lineno}")
            register_eval_text(exp)
            unique_10k.add(_norm_cjk(exp))
            n10k += 1

    n1m = 0
    with open(p1m, encoding="utf-8") as f:
        for lineno, line in enumerate(f, start=1):
            raw = line.rstrip("\r\n")
            if not raw:
                continue
            parts = raw.split("\t")
            if len(parts) < 5:
                raise ValueError(
                    f"[leakage-guard] Malformed TSV row in {p1m}:{lineno} (expected >= 5 columns, got {len(parts)})"
                )
            exp = parts[4].strip()
            if not exp:
                raise ValueError(f"[leakage-guard] Empty expected column in {p1m}:{lineno}")
            register_eval_text(exp)
            unique_1m.add(_norm_cjk(exp))
            n1m += 1

    if verify_manifest:
        if n10k != EXPECTED_EVAL_MANIFEST["corpus_10k.jsonl"]["records"]:
            raise ValueError(
                f"[leakage-guard] corpus_10k.jsonl record count mismatch: expected "
                f"{EXPECTED_EVAL_MANIFEST['corpus_10k.jsonl']['records']}, got {n10k}"
            )
        if n1m != EXPECTED_EVAL_MANIFEST["corpus_1m.tsv"]["records"]:
            raise ValueError(
                f"[leakage-guard] corpus_1m.tsv record count mismatch: expected "
                f"{EXPECTED_EVAL_MANIFEST['corpus_1m.tsv']['records']}, got {n1m}"
            )
    if len(unique_10k) < 100 or len(unique_1m) < 100 or not blocked_exact or not blocked_sub_3 or not blocked_sub_4_6:
        raise ValueError(
            f"[leakage-guard] Invalid or insufficient unique held-out eval records "
            f"(10k={n10k}/uniq={len(unique_10k)}, 1m={n1m}/uniq={len(unique_1m)}, "
            f"exact={len(blocked_exact)}, sub3={len(blocked_sub_3)}, sub4_6={len(blocked_sub_4_6)}). "
            "Aborting training."
        )

    blocked_ent_3_6 = blocked_sub_3 | blocked_sub_4_6
    print(
        f"[leakage-guard] Verified & loaded ALL held-out eval sets strictly "
        f"(10k={n10k:,} [uniq={len(unique_10k):,}], 1m={n1m:,} [uniq={len(unique_1m):,}], manifest_sha256={'OK' if verify_manifest else 'CUSTOM'}): "
        f"{len(blocked_exact):,} exact + {len(blocked_sub_3):,} 3-char + "
        f"{len(blocked_sub_4_6):,} 4..6-char + {len(blocked_long_6):,} long(>=6)",
        flush=True,
    )
    return blocked_exact, blocked_sub_3, blocked_ent_3_6, blocked_sub_4_6, blocked_long_6


def load_char_pinyin_and_vocab(wanxiang_dir: str, repo_dir: str):
    """Build deterministic top-6140 CJK vocabulary + per-char same-pinyin homophone clusters from CC-BY-4.0 Wanxiang."""
    char_freq = Counter()
    py_to_chars = defaultdict(set)
    char_to_pys = defaultdict(set)

    zi_path = os.path.join(wanxiang_dir, "dicts", "zi.pro.dict.yaml")
    if os.path.exists(zi_path):
        in_body = False
        with open(zi_path, encoding="utf-8", errors="ignore") as f:
            for line in f:
                if not in_body:
                    if line.startswith("..."):
                        in_body = True
                    continue
                parts = line.strip().split("\t")
                if len(parts) < 2:
                    continue
                ch = parts[0].strip()
                if len(ch) != 1 or not ("\u4e00" <= ch <= "\u9fff"):
                    continue
                tok = parts[1].strip().split()[0].split(";", 1)[0]
                py = unicodedata.normalize("NFC", tok.lower()).translate(TONE_MAP)
                py = "".join(c for c in py if "a" <= c <= "z")
                if not py:
                    continue
                freq = 1
                if len(parts) >= 3:
                    try:
                        freq = max(1, int(float(parts[2])))
                    except ValueError:
                        freq = 1
                if freq > char_freq[ch]:
                    char_freq[ch] = freq
                if freq >= 50:
                    py_to_chars[py].add(ch)
                    char_to_pys[ch].add(py)

    # Also boost common chars from core lexicon
    core_tsv = os.path.join(repo_dir, "shared", "dicts", "xingyu_core_lexicon.tsv")
    if os.path.exists(core_tsv):
        with open(core_tsv, encoding="utf-8", errors="ignore") as f:
            for line in f:
                parts = line.strip().split("\t")
                if len(parts) >= 2:
                    py_list = parts[0].strip().lower().split()
                    w = parts[1].strip()
                    if len(w) == 1 and "\u4e00" <= w <= "\u9fff":
                        freq = int(parts[2]) if len(parts) >= 3 and parts[2].isdigit() else 100
                        char_freq[w] = max(char_freq[w], freq)
                        if py_list:
                            py_to_chars[py_list[0]].add(w)
                            char_to_pys[w].add(py_list[0])

    top_chars = [ch for ch, _ in char_freq.most_common(VOCAB_SIZE - 4)]
    # Sort strictly ascending by Unicode codepoint so Rust binary search is O(log V)!
    top_chars.sort(key=ord)
    assert len(top_chars) == VOCAB_SIZE - 4, f"Expected {VOCAB_SIZE - 4} chars, got {len(top_chars)}"
    char_to_id = {ch: i + 4 for i, ch in enumerate(top_chars)}

    # Build dense [VOCAB_SIZE, MAX_HOMO] homophone neighbor table (up to 32 top-freq same-pinyin confusables per char!)
    MAX_HOMO = 32
    homo_table = np.zeros((VOCAB_SIZE, MAX_HOMO), dtype=np.int32)
    homo_len = np.zeros(VOCAB_SIZE, dtype=np.int32)
    for ch, tid in char_to_id.items():
        cands = set()
        for py in char_to_pys.get(ch, ()):
            for other in py_to_chars.get(py, ()):
                oid = char_to_id.get(other)
                if oid is not None and oid != tid:
                    cands.add(oid)
        # Sort homophones by corpus frequency descending so hardest real confusables are always included
        ranked = sorted(cands, key=lambda oid: -char_freq[top_chars[oid - 4]])[: MAX_HOMO - 1]
        row = [tid] + ranked
        homo_len[tid] = len(row)
        homo_table[tid, : len(row)] = row
        # Fill padding slots with tid (masked out in loss)
        if len(row) < MAX_HOMO:
            homo_table[tid, len(row) :] = tid

    print(
        f"[vocab] Built V={VOCAB_SIZE} sorted CJK vocab; avg homophone cluster size="
        f"{homo_len[4:].mean():.1f}",
        flush=True,
    )
    return top_chars, char_to_id, homo_table, homo_len


def is_text_eval_blocked(s: str, blocked_tuple: tuple) -> bool:
    """R2-33 + R3-31: Unified zero-leakage guard applied identically to prose sentences, dictionary entities,
    AND post-augmentation training windows — scanning EVERY 3-char substring against `blocked_sub_3`
    extracted from ALL eval items across BOTH `corpus_10k.jsonl` and `corpus_1m.tsv`!"""
    blocked_exact, blocked_sub_3, blocked_ent_3_6, blocked_sub_4_6, blocked_long_6 = blocked_tuple
    s = _norm_cjk(s)
    L = len(s)
    if L < 2:
        return False
    if s in blocked_exact or s in blocked_ent_3_6 or s in blocked_long_6:
        return True
    if L >= 3 and blocked_sub_3:
        for i in range(0, L - 2):
            if s[i : i + 3] in blocked_sub_3:
                return True
    for span in (4, 5, 6):
        if L >= span:
            for i in range(0, L - span + 1):
                if s[i : i + span] in blocked_sub_4_6:
                    return True
    if L >= 6:
        for i in range(0, L - 5):
            if s[i : i + 6] in blocked_long_6:
                return True
    if L >= 8 and (s[:8] in blocked_long_6 or s[-8:] in blocked_long_6):
        return True
    return False


def extract_clean_sentences(corp_dir: str, wanxiang_dir: str, blocked_tuple: tuple, max_chars: int = 45_000_000):
    """Extract clean CJK sentence runs from Apache-2.0 corpora + CC-BY-4.0 entity phrases, strictly avoiding blocked eval strings."""
    import pyarrow.parquet as pq

    runs = []
    total_chars = 0
    blocked_hits = 0

    def is_sentence_blocked(s: str) -> bool:
        return is_text_eval_blocked(s, blocked_tuple)

    def ingest_text(text: str, budget_left: int) -> int:
        nonlocal blocked_hits
        added = 0
        norm_text = _norm_cjk(text)
        for m in CJK_RUN_RE.finditer(norm_text):
            s = m.group(0)
            L = len(s)
            if L < 4 or L > 64:
                continue
            if is_sentence_blocked(s):
                blocked_hits += 1
                continue
            runs.append(s)
            added += L
            if added >= budget_left:
                break
        return added

    # 1. suolyer/webqa (Apache-2.0, conversational QA — supports JSONL or JSON dict/list)
    webqa_path = os.path.join(corp_dir, "webqa_train.json")
    if os.path.exists(webqa_path):
        wb_chars = 0
        def walk_strings(obj):
            if isinstance(obj, str):
                yield obj
            elif isinstance(obj, dict):
                for v in obj.values():
                    yield from walk_strings(v)
            elif isinstance(obj, list):
                for v in obj:
                    yield from walk_strings(v)

        with open(webqa_path, encoding="utf-8", errors="ignore") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    it = json.loads(line)
                except json.JSONDecodeError:
                    continue
                for val in walk_strings(it):
                    wb_chars += ingest_text(val, 6_000_000 - wb_chars)
                    if wb_chars >= 6_000_000:
                        break
                if wb_chars >= 6_000_000:
                    break
        total_chars += wb_chars
        print(f"[corpus] webqa (Apache-2.0): {wb_chars:,} chars", flush=True)

    # 2. opencsg/Fineweb-Edu-Chinese-V2.1 (Apache-2.0, 4_5 + 3_4 shards — broad modern prose, tech, news, daily life!)
    fw_chars = 0
    fw_budget = max(8_000_000, max_chars - total_chars - 2_000_000)
    fw_files = sorted(
        f for f in os.listdir(corp_dir) if f.startswith("fw_") and f.endswith(".parquet")
    )
    if fw_files:
        per_shard = fw_budget // len(fw_files) + 80_000
        for fname in fw_files:
            p = os.path.join(corp_dir, fname)
            pf = pq.ParquetFile(p)
            col = "text" if "text" in pf.schema_arrow.names else pf.schema_arrow.names[0]
            sh_chars = 0
            for batch in pf.iter_batches(batch_size=4096, columns=[col]):
                for txt in batch.column(0).to_pylist():
                    if txt:
                        sh_chars += ingest_text(txt, per_shard - sh_chars)
                        if sh_chars >= per_shard:
                            break
                if sh_chars >= per_shard:
                    break
            fw_chars += sh_chars
            if fw_chars >= fw_budget:
                break
    total_chars += fw_chars
    print(f"[corpus] Fineweb-Edu-Chinese-V2.1 ({len(fw_files)} shards, Apache-2.0): {fw_chars:,} chars", flush=True)

    # 4. Wanxiang CC-BY-4.0 famous names & top entities (helps reranker recognize real Chinese names vs gibberish!)
    ent_chars = 0
    for fname, cap in [("mingren.pro.dict.yaml", 25000), ("yiren.pro.dict.yaml", 12000), ("diming.pro.dict.yaml", 15000)]:
        ep = os.path.join(wanxiang_dir, "dicts", fname)
        if not os.path.exists(ep):
            continue
        in_body = False
        entries = []
        with open(ep, encoding="utf-8", errors="ignore") as f:
            for line in f:
                if not in_body:
                    if line.startswith("..."):
                        in_body = True
                    continue
                parts = line.strip().split("\t")
                if len(parts) < 2:
                    continue
                w = parts[0].strip()
                if 2 <= len(w) <= 6 and all("\u4e00" <= c <= "\u9fff" for c in w):
                    freq = int(float(parts[2])) if len(parts) >= 3 else 10
                    entries.append((freq, w))
        entries.sort(reverse=True)
        for _, w in entries[:cap]:
            nw = _norm_cjk(w)
            if len(nw) >= 3:
                if is_sentence_blocked(nw):
                    blocked_hits += 1
                    continue
                runs.append(nw)
                ent_chars += len(nw)
    total_chars += ent_chars
    print(
        f"[corpus] Wanxiang CC-BY-4.0 entities: {ent_chars:,} chars | TOTAL={total_chars:,} chars "
        f"({len(runs):,} sequences, blocked_eval_overlaps={blocked_hits})",
        flush=True,
    )
    random.seed(42)
    random.shuffle(runs)
    return runs


def build_training_arrays(
    runs,
    top_chars,
    char_to_id,
    homo_table,
    homo_len,
    blocked_tuple: tuple,
    max_samples: int = 24_000_000,
):
    """Build packed numpy arrays (win_ids [N,8] u16, target_id [N] u16) for ultra-fast GPU training,
    with R3-32 post-augmentation leakage re-verification dropping any augmented window matching held-out eval sets!"""
    t0 = time.time()
    rng = np.random.default_rng(1337)
    wins = np.empty((max_samples, 8), dtype=np.uint16)
    tgts = np.empty(max_samples, dtype=np.uint16)
    n = 0

    for seq in runs:
        L = len(seq)
        ids = [char_to_id.get(ch, UNK_ID) for ch in seq]
        # Pad sequence: [PAD, PAD, PAD, BOS, ids..., EOS, PAD, PAD, PAD]
        padded = [PAD_ID, PAD_ID, PAD_ID, BOS_ID] + ids + [EOS_ID, PAD_ID, PAD_ID, PAD_ID]
        for t in range(L):
            tid = ids[t]
            if tid < 4:
                continue
            p = t + 4
            w = [
                padded[p - 4],
                padded[p - 3],
                padded[p - 2],
                padded[p - 1],
                padded[p + 1],
                padded[p + 2],
                padded[p + 3],
                padded[p + 4],
            ]
            wins[n] = w
            tgts[n] = tid
            n += 1
            if n >= max_samples:
                break
        if n >= max_samples:
            break

    wins = wins[:n]
    tgts = tgts[:n]
    # 12% neighbor homophone-noise augmentation (corrupt 1 immediate neighbor -1 or +1 with a same-pinyin homophone)
    # so the scorer cleanly separates multi-char Viterbi errors (`回复插件是` vs `恢复插件时`, `不客气用` vs `不可启用`)!
    noisy_mask = rng.random(n) < 0.12
    noisy_idx = np.nonzero(noisy_mask)[0]
    side = rng.integers(0, 2, size=len(noisy_idx))  # 0 -> slot 3 (t-1), 1 -> slot 4 (t+1)
    slots = np.where(side == 0, 3, 4)
    orig_nb = wins[noisy_idx, slots].astype(np.int32)
    h_cnt = homo_len[orig_nb]
    can_corrupt = (orig_nb >= 4) & (h_cnt > 1)
    ci = noisy_idx[can_corrupt]
    cs = slots[can_corrupt]
    cnb = orig_nb[can_corrupt]
    pick = rng.integers(1, homo_len[cnb])
    wins[ci, cs] = homo_table[cnb, pick].astype(np.uint16)

    # R3-32: Re-verify EVERY augmented position's reconstructed 9-char local CJK window against the unified
    # zero-leakage blocklist so homophone replacement can NEVER reconstruct any held-out eval n-gram or item!
    aug_dropped = 0
    if len(ci) > 0:
        keep_mask = np.ones(n, dtype=bool)
        id_to_ch = ["", "", "", ""] + list(top_chars)
        aug_wins = wins[ci].tolist()
        aug_tgts = tgts[ci].tolist()
        for pos, row, tid in zip(ci.tolist(), aug_wins, aug_tgts):
            seq9 = (row[0], row[1], row[2], row[3], tid, row[4], row[5], row[6], row[7])
            # Extract contiguous CJK chunks within the 9-char window (separated by PAD/BOS/EOS/UNK)
            chunk = []
            hit = False
            for cid in seq9:
                if cid >= 4:
                    chunk.append(id_to_ch[cid])
                elif len(chunk) >= 2:
                    if is_text_eval_blocked("".join(chunk), blocked_tuple):
                        hit = True
                        break
                    chunk.clear()
                else:
                    chunk.clear()
            if not hit and len(chunk) >= 2:
                if is_text_eval_blocked("".join(chunk), blocked_tuple):
                    hit = True
            if hit:
                keep_mask[pos] = False
                aug_dropped += 1
        if aug_dropped > 0:
            wins = wins[keep_mask]
            tgts = tgts[keep_mask]

    print(
        f"[dataset] Built {len(tgts):,} training positions ({len(ci) - aug_dropped:,} clean neighbor-homophone "
        f"augmented, dropped {aug_dropped:,} post-aug eval hits) in {time.time() - t0:.1f}s",
        flush=True,
    )
    return wins, tgts


class XynrModel(nn.Module):
    def __init__(self):
        super().__init__()
        self.e_u = nn.Embedding(VOCAB_SIZE, EMB_DIM)
        self.e_bg = nn.Embedding(BG_BUCKETS, BG_DIM)
        self.w_gate = nn.Linear(IN_DIM, HIDDEN_DIM)
        self.w_up = nn.Linear(IN_DIM, HIDDEN_DIM)
        self.w_down = nn.Linear(HIDDEN_DIM, OUT_DIM)
        self.rms_weight = nn.Parameter(torch.ones(OUT_DIM))
        self.w_out = nn.Linear(OUT_DIM, VOCAB_SIZE)

        nn.init.normal_(self.e_u.weight, std=0.05)
        nn.init.normal_(self.e_bg.weight, std=0.04)
        nn.init.kaiming_uniform_(self.w_gate.weight, a=math.sqrt(5))
        nn.init.kaiming_uniform_(self.w_up.weight, a=math.sqrt(5))
        nn.init.kaiming_uniform_(self.w_down.weight, a=math.sqrt(5))
        nn.init.normal_(self.w_out.weight, std=0.04)
        nn.init.zeros_(self.w_out.bias)

    def encode_hidden(self, win_ids: torch.Tensor, bg_ids: torch.Tensor) -> torch.Tensor:
        # win_ids: [B, 8], bg_ids: [B, 7]
        xu = self.e_u(win_ids).reshape(win_ids.size(0), -1)  # [B, 768]
        xbg = self.e_bg(bg_ids).mean(dim=1)  # [B, 128]
        x = torch.cat([xu, xbg], dim=1)  # [B, 896]
        act = F.silu(self.w_gate(x)) * self.w_up(x)  # [B, 384]
        pre = self.w_down(act)  # [B, 256]
        rms = torch.rsqrt(pre.pow(2).mean(dim=-1, keepdim=True) + 1e-5)
        return pre * rms * self.rms_weight

    def forward(self, win_ids: torch.Tensor, bg_ids: torch.Tensor) -> torch.Tensor:
        h = self.encode_hidden(win_ids, bg_ids)
        return self.w_out(h)


def compute_bg_ids_batch(w_np: np.ndarray) -> np.ndarray:
    """Compute exact 7 deterministic SplitMix bigram/trigram bucket indices for [B, 8] window batch."""
    zeros = np.zeros(w_np.shape[0], dtype=np.uint16)
    f0 = bg_hash_np(0, w_np[:, 1], w_np[:, 2], zeros)
    f1 = bg_hash_np(1, w_np[:, 2], w_np[:, 3], zeros)
    f2 = bg_hash_np(2, w_np[:, 3], w_np[:, 4], zeros)
    f3 = bg_hash_np(3, w_np[:, 4], w_np[:, 5], zeros)
    f4 = bg_hash_np(4, w_np[:, 5], w_np[:, 6], zeros)
    f5 = bg_hash_np(5, w_np[:, 2], w_np[:, 3], w_np[:, 4])
    f6 = bg_hash_np(6, w_np[:, 3], w_np[:, 4], w_np[:, 5])
    return np.stack([f0, f1, f2, f3, f4, f5, f6], axis=1)


def quantize_rowwise_int8(tensor: torch.Tensor):
    arr = tensor.detach().cpu().float().numpy()
    max_abs = np.max(np.abs(arr), axis=1)
    scales = np.where(max_abs > 1e-8, max_abs / 127.0, 1.0).astype(np.float32)
    q = np.clip(np.round(arr / scales[:, None]), -127, 127).astype(np.int8)
    return q, scales


def export_xynr(model: XynrModel, top_chars, out_path: str):
    """Export XYNR v1 zero-copy INT8 binary matching core/xingyu-core/src/neural_reranker.rs."""
    model.eval()
    eu_q, eu_sc = quantize_rowwise_int8(model.e_u.weight)
    ebg_q, ebg_sc = quantize_rowwise_int8(model.e_bg.weight)
    wg_q, wg_sc = quantize_rowwise_int8(model.w_gate.weight)
    bg_b = model.w_gate.bias.detach().cpu().float().numpy().astype(np.float32)
    wu_q, wu_sc = quantize_rowwise_int8(model.w_up.weight)
    bu_b = model.w_up.bias.detach().cpu().float().numpy().astype(np.float32)
    wd_q, wd_sc = quantize_rowwise_int8(model.w_down.weight)
    bd_b = model.w_down.bias.detach().cpu().float().numpy().astype(np.float32)
    rms_w = model.rms_weight.detach().cpu().float().numpy().astype(np.float32)
    wo_q, wo_sc = quantize_rowwise_int8(model.w_out.weight)
    bo_b = model.w_out.bias.detach().cpu().float().numpy().astype(np.float32)

    header = struct.pack(
        "<4sIIIIIIIII24s",
        b"XYNR",
        1,
        VOCAB_SIZE,
        EMB_DIM,
        BG_BUCKETS,
        BG_DIM,
        HIDDEN_DIM,
        OUT_DIM,
        WIN_RADIUS,
        0,
        b"\x00" * 24,
    )
    assert len(header) == 64
    vocab_u32 = np.array([ord(c) for c in top_chars], dtype=np.uint32)

    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    tmp = out_path + ".tmp"
    with open(tmp, "wb") as f:
        f.write(header)
        f.write(vocab_u32.tobytes())
        for arr in (
            eu_q, eu_sc,
            ebg_q, ebg_sc,
            wg_q, wg_sc, bg_b,
            wu_q, wu_sc, bu_b,
            wd_q, wd_sc, bd_b,
            rms_w,
            wo_q, wo_sc, bo_b,
        ):
            f.write(np.ascontiguousarray(arr).tobytes())
    os.replace(tmp, out_path)
    sz = os.path.getsize(out_path)
    print(f"[export] Wrote {out_path} ({sz:,} bytes / {sz / 1048576:.2f} MB)", flush=True)


def smoke_check_pairs(model: XynrModel, char_to_id: dict, device: torch.device):
    """Sanity-check classic Chinese homophone pairs (NOT in training data, pure linguistic verification)."""
    pairs = [
        ("严格遵循统一留存策略", "严格遵循同意留存策略"),
        ("切换窗口时不会重置", "切换窗口是不会充值"),
        ("恢复插件时一并恢复", "回复插件是一并回复"),
        ("安装时才运行本机安装", "安装食材运行本机安装"),
        ("双拼不可启用", "双拼不客气用"),
        ("浙江大学计算机学院", "这将大学计算机学院"),
        ("安装提交前一步", "安装提交千一步"),
        ("疾病诊断与医疗词汇", "集兵镇短语医疗词汇"),
        ("但是记得检查日志", "但实际的检查日志"),
        ("邓诗涵", "等湿寒"),
        ("杨文博", "样文博"),
        ("朱南乔", "竹南巧"),
    ]
    model.eval()

    def score_sent(s: str) -> float:
        ids = [char_to_id.get(c, UNK_ID) for c in s]
        L = len(ids)
        padded = [PAD_ID, PAD_ID, PAD_ID, BOS_ID] + ids + [EOS_ID, PAD_ID, PAD_ID, PAD_ID]
        ws = np.array(
            [
                [
                    padded[t + 0], padded[t + 1], padded[t + 2], padded[t + 3],
                    padded[t + 5], padded[t + 6], padded[t + 7], padded[t + 8],
                ]
                for t in range(L)
            ],
            dtype=np.uint16,
        )
        bgs = compute_bg_ids_batch(ws)
        with torch.no_grad():
            wt = torch.from_numpy(ws.astype(np.int64)).to(device)
            bt = torch.from_numpy(bgs).to(device)
            h = model.encode_hidden(wt, bt)
            tids = torch.tensor(ids, dtype=torch.long, device=device)
            # Self-normalized direct dot-product score (exact inference path!)
            sc = (h * model.w_out.weight[tids]).sum(dim=-1) + model.w_out.bias[tids]
            return float(sc.sum().item())

    wins = 0
    print("\n=== LINGUISTIC SANITY CHECK (Self-Normalized Direct Score) ===", flush=True)
    for good, bad in pairs:
        sg, sb = score_sent(good), score_sent(bad)
        ok = sg > sb
        wins += int(ok)
        print(f"  [{'PASS' if ok else 'FAIL'}] {good} ({sg:+.2f}) vs {bad} ({sb:+.2f}) | delta={sg - sb:+.2f}", flush=True)
    print(f"=== Sanity Score: {wins}/{len(pairs)} ===\n", flush=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--corp-dir", required=True)
    ap.add_argument("--scratch-dir", required=True)
    ap.add_argument("--repo-dir", default=r"D:\Projects\XingYuIME")
    ap.add_argument("--wanxiang-dir", default=os.path.join(os.environ.get("LOCALAPPDATA", ""), "XingYuIME", "runtime", "data"))
    ap.add_argument("--out", default=r"D:\Projects\XingYuIME\shared\dicts\xingyu_reranker.xynr")
    ap.add_argument("--max-samples", type=int, default=22_000_000)
    ap.add_argument("--epochs", type=int, default=2)
    ap.add_argument("--batch-size", type=int, default=4096)
    ap.add_argument("--lr", type=float, default=3.5e-3)
    args = ap.parse_args()
    # R2-35: Strictly reject invalid training hyperparameters BEFORE allocating or overwriting any model file!
    if args.epochs < 1:
        raise ValueError(f"--epochs must be >= 1, got {args.epochs}")
    if args.batch_size < 1:
        raise ValueError(f"--batch-size must be >= 1, got {args.batch_size}")
    if args.max_samples < args.batch_size:
        raise ValueError(f"--max-samples ({args.max_samples}) must be >= --batch-size ({args.batch_size})")

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    print(f"[init] Device={device} ({torch.cuda.get_device_name(0) if torch.cuda.is_available() else 'CPU'})", flush=True)

    blocked = load_eval_blocklist(args.scratch_dir)
    top_chars, char_to_id, homo_table_np, homo_len_np = load_char_pinyin_and_vocab(args.wanxiang_dir, args.repo_dir)
    runs = extract_clean_sentences(args.corp_dir, args.wanxiang_dir, blocked)

    # R4-33: Deduplicate normalized sentences and split train/val at SENTENCE level BEFORE generating
    # overlapping context windows, guaranteeing zero shared sentences or unaugmented windows across splits!
    seen_runs = set()
    uniq_runs = []
    for s in runs:
        ns = _norm_cjk(s)
        if ns not in seen_runs:
            seen_runs.add(ns)
            uniq_runs.append(ns)
    if len(uniq_runs) < 20:
        raise RuntimeError(f"[train] Too few unique clean sentences ({len(uniq_runs)}) for train/val split")
    val_run_n = max(1, min(20_000, len(uniq_runs) // 50))
    val_runs = uniq_runs[:val_run_n]
    tr_runs = uniq_runs[val_run_n:]
    assert set(val_runs).isdisjoint(set(tr_runs)), "Train/val sentence sets must be strictly disjoint"

    val_w, val_t = build_training_arrays(
        val_runs, top_chars, char_to_id, homo_table_np, homo_len_np, blocked, max_samples=100_000
    )
    tr_w, tr_t = build_training_arrays(
        tr_runs, top_chars, char_to_id, homo_table_np, homo_len_np, blocked, max_samples=args.max_samples
    )
    # R5-21: Sentence-level disjointness alone does not prevent two distinct sentences sharing a 9-char prefix
    # from emitting identical (window[8], target) samples! Deduplicate exact (window, target) overlap strictly.
    val_keys = set(zip(map(bytes, val_w), val_t.tolist()))
    keep_mask = np.fromiter(
        ((w.tobytes(), int(t)) not in val_keys for w, t in zip(tr_w, tr_t)),
        dtype=np.bool_,
        count=len(tr_t),
    )
    dropped_overlap = int(len(tr_t) - keep_mask.sum())
    if dropped_overlap > 0:
        tr_w = tr_w[keep_mask]
        tr_t = tr_t[keep_mask]
    assert not any(
        (w.tobytes(), int(t)) in val_keys for w, t in zip(tr_w, tr_t)
    ), "R5-21: Train/val (window, target) pairs must be strictly disjoint"
    val_n = len(val_t)
    n_tr = len(tr_t)
    print(
        f"[split] Strict sentence+window split: uniq_runs={len(uniq_runs):,} "
        f"(train_runs={len(tr_runs):,} -> {n_tr:,} pos, val_runs={len(val_runs):,} -> {val_n:,} pos, "
        f"dropped_window_overlap={dropped_overlap:,})",
        flush=True,
    )
    steps_per_epoch = n_tr // args.batch_size
    if steps_per_epoch < 1:
        raise RuntimeError(
            f"[train] Insufficient training samples after validation split: n_tr={n_tr} < batch_size={args.batch_size}. "
            "Refusing to run zero optimizer steps or overwrite output model."
        )

    model = XynrModel().to(device)
    n_params = sum(p.numel() for p in model.parameters())
    print(f"[model] XynrModel params={n_params:,} (~{n_params / 1e6:.2f}M -> ~{n_params / 1048576:.2f} MB INT8)", flush=True)

    homo_table_t = torch.from_numpy(homo_table_np).long().to(device)
    homo_len_t = torch.from_numpy(homo_len_np).long().to(device)
    arange_32 = torch.arange(32, device=device).unsqueeze(0)

    opt = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=1e-4, betas=(0.9, 0.98))
    total_steps = args.epochs * steps_per_epoch
    sched = torch.optim.lr_scheduler.OneCycleLR(
        opt, max_lr=args.lr, total_steps=total_steps, pct_start=0.08, anneal_strategy="cos"
    )

    step = 0
    t_start = time.time()
    rng = np.random.default_rng(2026)

    for epoch in range(1, args.epochs + 1):
        model.train()
        perm = rng.permutation(n_tr)
        ep_ce = ep_sn = ep_hm = 0.0
        ep_batches = 0

        for start in range(0, n_tr - args.batch_size + 1, args.batch_size):
            idx = perm[start : start + args.batch_size]
            bw = tr_w[idx]
            bt = tr_t[idx]
            bbg = compute_bg_ids_batch(bw)

            wt = torch.from_numpy(bw.astype(np.int64)).to(device, non_blocking=True)
            bgt = torch.from_numpy(bbg).to(device, non_blocking=True)
            tt = torch.from_numpy(bt.astype(np.int64)).to(device, non_blocking=True)

            opt.zero_grad(set_to_none=True)
            with torch.amp.autocast("cuda", dtype=torch.bfloat16, enabled=device.type == "cuda"):
                logits = model(wt, bgt)  # [B, V]
                l_ce = F.cross_entropy(logits, tt)
                # Self-normalization penalty: forces logsumexp(logits) -> 0 so raw dot-product == log P!
                lse = torch.logsumexp(logits.float(), dim=-1)
                l_sn = (lse * lse).mean()
                # Phonetic homophone contrastive CE (cluster slot 0 is ALWAYS true target tt!)
                h_ids = homo_table_t[tt]  # [B, 32]
                h_lens = homo_len_t[tt].unsqueeze(1)  # [B, 1]
                h_logits = logits.gather(1, h_ids).float()
                h_logits = h_logits.masked_fill(arange_32 >= h_lens, -1e9)
                has_homo = (h_lens.squeeze(1) > 1).float()
                l_hm_per = F.cross_entropy(h_logits, torch.zeros_like(tt), reduction="none")
                l_hm = (l_hm_per * has_homo).sum() / has_homo.sum().clamp_min(1.0)

                loss = l_ce + 0.05 * l_sn + 0.65 * l_hm

            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 2.0)
            opt.step()
            sched.step()

            ep_ce += float(l_ce.item())
            ep_sn += float(l_sn.item())
            ep_hm += float(l_hm.item())
            ep_batches += 1
            step += 1

            if step % 500 == 0:
                dt = time.time() - t_start
                print(
                    f"[ep {epoch} step {step}/{total_steps} | {dt:.0f}s] "
                    f"ce={ep_ce/ep_batches:.4f} sn_lse2={ep_sn/ep_batches:.4f} homo_ce={ep_hm/ep_batches:.4f}",
                    flush=True,
                )

        # Validation: measure exact homophone Top-1 accuracy & self-norm |log Z| MAE!
        model.eval()
        v_ok = v_tot = 0
        v_lse_abs = 0.0
        v_cnt = 0
        with torch.no_grad():
            for s0 in range(0, val_n, 4096):
                bw = val_w[s0 : s0 + 4096]
                bt = val_t[s0 : s0 + 4096]
                bbg = compute_bg_ids_batch(bw)
                wt = torch.from_numpy(bw.astype(np.int64)).to(device)
                bgt = torch.from_numpy(bbg).to(device)
                tt = torch.from_numpy(bt.astype(np.int64)).to(device)
                with torch.amp.autocast("cuda", dtype=torch.bfloat16, enabled=device.type == "cuda"):
                    logits = model(wt, bgt).float()
                v_lse_abs += float(torch.logsumexp(logits, dim=-1).abs().sum().item())
                v_cnt += logits.size(0)
                h_ids = homo_table_t[tt]
                h_lens = homo_len_t[tt].unsqueeze(1)
                h_logits = logits.gather(1, h_ids).masked_fill(arange_32 >= h_lens, -1e9)
                mask = h_lens.squeeze(1) > 1
                v_ok += int((h_logits.argmax(dim=-1)[mask] == 0).sum().item())
                v_tot += int(mask.sum().item())
        print(
            f"[val ep {epoch}] homophone_top1={100.0 * v_ok / max(1, v_tot):.2f}% "
            f"| mean_|logZ|={v_lse_abs / max(1, v_cnt):.4f}",
            flush=True,
        )
        smoke_check_pairs(model, char_to_id, device)

    if step < 1:
        raise RuntimeError("[train] Completed 0 optimizer steps; refusing to export untrained model.")
    export_xynr(model, top_chars, args.out)


if __name__ == "__main__":
    main()
