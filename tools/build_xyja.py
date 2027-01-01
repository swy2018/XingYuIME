#!/usr/bin/env python3
"""Build zero-copy read-only Japanese morphological lexicon & connection matrix (`shared/dicts/xingyu_ja.xyja`, format XYJA v1).

Sources (100% commercial-safe open source):
  - Google Mozc OSS dictionary (`BSD-3-Clause`): dictionary00..09.txt, connection_single_column.txt,
    single_kanji.tsv, reading_correction.tsv.
"""

from __future__ import annotations

import argparse
import os
import struct
import sys
from collections import defaultdict
from pathlib import Path

FNV_OFFSET = 0xCBF29CE484222325
FNV_PRIME = 0x00000100000001B3
MASK64 = (1 << 64) - 1

CURATED_JA_PREDS: dict[str, list[str]] = {
    "ありがとう": ["ございます", "ございました", "ね", "！"],
    "よろしく": ["お願いします", "お願いいたします", "お願い致します", "ね"],
    "お疲れ": ["様です", "様でした", "さまでした"],
    "おつかれ": ["さまです", "様です", "様でした"],
    "おはよう": ["ございます", "！"],
    "申し訳": ["ございません", "ありません", "ないです"],
    "ご迷惑": ["をおかけして", "をおかけしました"],
    "ご確認": ["お願いします", "よろしくお願いいたします", "ありがとうございます", "ください"],
    "ご連絡": ["ありがとうございます", "お待ちしております", "いたします", "ください"],
    "お世話": ["になっております", "になりました"],
    "失礼": ["いたします", "しました", "します"],
    "承知": ["いたしました", "しました"],
    "かしこまり": ["ました"],
    "お待たせ": ["いたしました", "しました"],
    "いただき": ["ありがとうございます", "ました", "ます"],
    "お願い": ["します", "いたします", "致します"],
    "お休み": ["なさい", "です"],
    "行って": ["きます", "らっしゃい", "みます"],
    "ただいま": ["帰りました", "戻りました"],
    "おかえり": ["なさい"],
    "ごちそう": ["さまでした", "様でした"],
    "いただきま": ["す", "した"],
    "今日": ["は", "も", "の", "から", "まで", "中に"],
    "明日": ["は", "も", "の", "から", "まで", "よろしく"],
    "昨日": ["は", "の", "から"],
    "今週": ["は", "の", "中に", "末"],
    "来週": ["は", "の", "から", "よろしく"],
    "今年": ["は", "も", "の"],
    "私": ["は", "の", "も", "が", "たち"],
    "僕": ["は", "の", "も", "が"],
    "これ": ["は", "から", "で", "を", "まで", "について"],
    "それ": ["は", "で", "から", "なら", "では", "について"],
    "あれ": ["は", "から", "で"],
    "ここ": ["に", "で", "から", "まで", "は"],
    "そこ": ["に", "で", "から", "まで", "は"],
    "どう": ["ですか", "でしょうか", "思いますか", "して", "ぞ"],
    "いつ": ["ですか", "から", "まで", "でも", "も"],
    "どこ": ["ですか", "に", "で", "から", "へ"],
    "何": ["ですか", "か", "を", "が", "も", "時"],
    "本当": ["に", "ですか", "ありがとう"],
    "大丈夫": ["です", "ですか", "ですよ", "でしょうか"],
    "問題": ["ありません", "ないです", "ないでしょうか", "です"],
    "時間": ["があります", "がない", "です", "になりました"],
    "予定": ["です", "があります", "通り", "を変更"],
    "会議": ["室", "があります", "の件", "について"],
    "資料": ["を送ります", "をご確認ください", "を添付しました", "です"],
    "東京": ["駅", "都", "タワー", "から", "へ"],
    "大阪": ["駅", "府", "から", "へ"],
    "京都": ["駅", "府", "から", "へ"],
    "日本": ["語", "人", "の", "では", "から"],
    "中国": ["語", "人", "の", "から"],
    "英語": ["で", "の", "を", "が"],
    "入力": ["方法", "できます", "しました", "ください"],
    "変換": ["できます", "しました", "精度"],
    "設定": ["画面", "から", "を変更", "しました"],
    "更新": ["しました", "されました", "してください"],
    "送信": ["しました", "してください", "ボタン"],
    "保存": ["しました", "してください"],
    "削除": ["しました", "してください"],
    "検索": ["結果", "してください"],
    "了解": ["です", "しました", "いたしました"],
    "了解しまし": ["た"],
    "わかり": ["ました", "ません", "やすい"],
    "分かり": ["ました", "ません", "やすい"],
    "思い": ["ます", "ました", "ません"],
    "でき": ["ます", "ました", "ません", "れば"],
    "あり": ["ます", "ました", "ません", "がとう"],
    "なり": ["ます", "ました", "ません"],
    "い": ["ます", "ました", "ません", "ただき"],
    "し": ["ます", "ました", "ません", "ております", "てください"],
    "て": ["います", "おります", "ください", "みました", "きました"],
    "で": ["す", "した", "しょうか", "きます", "はありません"],
    "が": ["あります", "ありません", "できます", "いい", "必要"],
    "を": ["お願いします", "ご確認ください", "送ります", "使っています"],
    "に": ["ついて", "なります", "あります", "します", "よって"],
    "の": ["件", "方", "ため", "こと", "中", "時"],
    "は": ["い", "どう", "ありません", "いかがですか"],
}


def fnv1a_64(data: bytes) -> int:
    h = FNV_OFFSET
    for b in data:
        h ^= b
        h = (h * FNV_PRIME) & MASK64
    return h


class StringPool:
    def __init__(self) -> None:
        self.buf = bytearray()
        self.cache: dict[bytes, tuple[int, int]] = {}

    def intern(self, s: str) -> tuple[int, int]:
        b = s.encode("utf-8")
        hit = self.cache.get(b)
        if hit is not None:
            return hit
        off = len(self.buf)
        self.buf.extend(b)
        res = (off, len(b))
        self.cache[b] = res
        return res


def is_valid_hiragana_reading(rd: str) -> bool:
    if not rd or len(rd.encode("utf-8")) > 96:
        return False
    for ch in rd:
        o = ord(ch)
        if (0x3041 <= o <= 0x3096) or ch in ("ー", "・", "ヴ", "ゔ", "ゝ", "ゞ"):
            continue
        # Allow ASCII digits/letters for Mozc readings like "3d" or "a4"
        if ("a" <= ch <= "z") or ("0" <= ch <= "9"):
            continue
        return False
    return True


def build_xyja(mozc_data_dir: Path, out_path: Path, max_cost: int = 8000, conn_scale: int = 64) -> None:
    dict_dir = mozc_data_dir / "dictionary_oss"
    sk_path = mozc_data_dir / "single_kanji" / "single_kanji.tsv"
    rc_path = dict_dir / "reading_correction.tsv"
    conn_path = dict_dir / "connection_single_column.txt"

    # 1. Load & quantize exact Mozc connection matrix (step=64 -> MAE 14.9, MAX 32, 6.81 MB)
    print(f"[build_xyja] Loading connection matrix from {conn_path} ...")
    with open(conn_path, "r", encoding="utf-8") as f:
        dim = int(f.readline().strip())
        conn_bytes = bytearray(dim * dim)
        idx = 0
        half = conn_scale // 2
        for line in f:
            v = int(line)
            if v <= 0:
                q = 0
            else:
                q = (v + half) // conn_scale
                if q > 255:
                    q = 255
            conn_bytes[idx] = q
            idx += 1
        assert idx == dim * dim, f"Expected {dim*dim} connection cells, got {idx}"
    assert dim < 4096, f"conn_dim {dim} does not fit in 12 bits!"
    print(f"[build_xyja] Connection matrix: {dim}x{dim} ({len(conn_bytes)/1024/1024:.2f} MB)")

    # 2. Load Mozc dictionary00..09.txt
    # Keep ALL entries with cost <= max_cost, plus ALWAYS keep core functional POS (particles/auxiliaries/verbs/adjectives/single-char readings)
    # Deduplicate exact (reading, lid, rid, surface) keeping lowest cost; per (reading, surface) keep up to 2 distinct POS tuples so verb/noun ambiguity stays intact!
    print(f"[build_xyja] Loading Mozc dictionary00..09.txt (max_cost={max_cost}) ...")
    by_rd_surf: dict[tuple[str, str], list[tuple[int, int, int]]] = defaultdict(list)
    raw_total = 0
    kept_before_dedup = 0
    for i in range(10):
        dp = dict_dir / f"dictionary0{i}.txt"
        with open(dp, "r", encoding="utf-8") as f:
            for line in f:
                raw_total += 1
                parts = line.rstrip("\n").split("\t")
                if len(parts) < 5:
                    continue
                rd, lid_s, rid_s, cost_s, surf = parts[0], parts[1], parts[2], parts[3], parts[4]
                cost = int(cost_s)
                if not surf or len(surf.encode("utf-8")) > 96:
                    continue
                if not is_valid_hiragana_reading(rd):
                    continue
                # Always keep short (<= 3 char) hiragana/functional readings up to cost 9000 so ALL particles/auxiliaries/conjugations survive!
                eff_max = 9000 if (len(rd) <= 3 or surf == rd) else max_cost
                if cost > eff_max:
                    continue
                lid = int(lid_s)
                rid = int(rid_s)
                if lid >= dim or rid >= dim or lid < 0 or rid < 0:
                    continue
                if cost < 0:
                    cost = 0
                elif cost > 65535:
                    cost = 65535
                kept_before_dedup += 1
                by_rd_surf[(rd, surf)].append((cost, lid, rid))

    # Group by reading: NEVER cap POS variants for Hiragana/functional entries (`surf == rd` or `len(rd) <= 3`)
    # so EVERY particle/auxiliary/verb inflection POS (`て` 348, `し` 637/638, `いる` 681, `い`, `た`, `なっ`, `おり`) stays 100% intact!
    by_reading: dict[str, list[tuple[int, int, int, str]]] = defaultdict(list)
    for (rd, surf), items in by_rd_surf.items():
        items.sort(key=lambda x: x[0])
        seen_pos = set()
        max_pos_variants = 99 if (surf == rd or len(rd) <= 3) else 3
        added = 0
        for cost, lid, rid in items:
            if (lid, rid) in seen_pos:
                continue
            seen_pos.add((lid, rid))
            by_reading[rd].append((cost, lid, rid, surf))
            added += 1
            if added >= max_pos_variants:
                break

    # Sort readings lexicographically by UTF-8 bytes so Rust binary search works identically!
    sorted_readings = sorted(by_reading.keys(), key=lambda s: s.encode("utf-8"))
    pool = StringPool()
    rd_recs: list[tuple[int, int, int, int, int]] = []
    ent_recs: list[tuple[int, int, int, int, int]] = []

    for rd in sorted_readings:
        entries = by_reading[rd]
        entries.sort(key=lambda x: x[0])
        # Keep up to 128 entries for short readings (<= 2 chars) so high-frequency particles/verbs/homophones never get truncated!
        cap = 128 if len(rd) <= 2 else 64
        if len(entries) > cap:
            entries = entries[:cap]
        rd_off, rd_len = pool.intern(rd)
        if rd_len > 255:
            continue
        ent_start = len(ent_recs)
        for cost, lid, rid, surf in entries:
            s_off, s_len = pool.intern(surf)
            if s_len > 255:
                continue
            ent_recs.append((s_off, s_len, lid, rid, cost))
        ent_cnt = len(ent_recs) - ent_start
        if ent_cnt > 0:
            rd_recs.append((rd_off, rd_len, ent_cnt, 0, ent_start))

    print(
        f"[build_xyja] Mozc raw={raw_total} -> unique_readings={len(rd_recs)}, entries={len(ent_recs)}"
    )

    # 3. Single kanji lookup (`single_kanji.tsv`)
    sk_map: dict[int, tuple[int, int]] = {}
    if sk_path.exists():
        with open(sk_path, "r", encoding="utf-8") as f:
            for line in f:
                if not line or line.startswith("#"):
                    continue
                parts = line.rstrip("\n").split("\t")
                if len(parts) < 2:
                    continue
                rd, kanjis = parts[0].strip(), parts[1].strip()
                if not rd or not kanjis:
                    continue
                # Keep up to 48 kanji per reading
                kanjis_cut = kanjis[:48]
                s_off, s_len = pool.intern(kanjis_cut)
                sk_map[fnv1a_64(rd.encode("utf-8"))] = (s_off, s_len)
    sk_recs = sorted(sk_map.items(), key=lambda x: x[0])
    print(f"[build_xyja] Single-kanji readings: {len(sk_recs)}")

    # 4. Reading corrections (`reading_correction.tsv`)
    rc_map: dict[int, tuple[int, int]] = {}
    if rc_path.exists():
        grouped_rc: dict[str, list[str]] = defaultdict(list)
        with open(rc_path, "r", encoding="utf-8") as f:
            for line in f:
                if not line or line.startswith("#"):
                    continue
                parts = line.rstrip("\n").split("\t")
                if len(parts) < 3:
                    continue
                surf, err_rd, corr_rd = parts[0].strip(), parts[1].strip(), parts[2].strip()
                if err_rd and surf and surf not in grouped_rc[err_rd]:
                    grouped_rc[err_rd].append(surf)
        for err_rd, surfs in grouped_rc.items():
            s_off, s_len = pool.intern("\t".join(surfs[:6]))
            rc_map[fnv1a_64(err_rd.encode("utf-8"))] = (s_off, s_len)
    rc_recs = sorted(rc_map.items(), key=lambda x: x[0])
    print(f"[build_xyja] Reading corrections: {len(rc_recs)}")

    # 5. Japanese contextual next-word predictions (curated + mined from Mozc compound phrases!)
    ja_pred_map: dict[str, list[str]] = {k: list(v) for k, v in CURATED_JA_PREDS.items()}
    # Also mine high-frequency continuations from Mozc multi-char surfaces starting with common 2-char prefixes
    prefix_cands: dict[str, list[tuple[int, str]]] = defaultdict(list)
    for (rd, surf), items in by_rd_surf.items():
        min_c = items[0][0]
        if min_c <= 5200 and 3 <= len(surf) <= 7:
            p2 = surf[:2]
            tail = surf[2:]
            if len(tail) >= 1 and len(tail) <= 4:
                prefix_cands[p2].append((min_c, tail))
    for p2, lst in prefix_cands.items():
        if len(lst) < 2 and p2 not in ja_pred_map:
            continue
        lst.sort(key=lambda x: x[0])
        dest = ja_pred_map.setdefault(p2, [])
        for _, tail in lst:
            if tail not in dest:
                dest.append(tail)
            if len(dest) >= 8:
                break

    pred_hashed: dict[int, tuple[int, int]] = {}
    for prev_w, nexts in ja_pred_map.items():
        if not nexts:
            continue
        s_off, s_len = pool.intern("\t".join(nexts[:8]))
        pred_hashed[fnv1a_64(prev_w.encode("utf-8"))] = (s_off, s_len)
    pred_recs = sorted(pred_hashed.items(), key=lambda x: x[0])
    print(f"[build_xyja] Japanese next-word prediction triggers: {len(pred_recs)}")

    # 6. Serialize binary sections
    sec0 = bytes(pool.buf)

    sec1 = bytearray(len(rd_recs) * 12)
    for i, (rd_off, rd_len, ent_cnt, flags, ent_start) in enumerate(rd_recs):
        struct.pack_into("<IBHBI", sec1, i * 12, rd_off, rd_len, ent_cnt, flags, ent_start)

    sec2 = bytearray(len(ent_recs) * 10)
    for i, (s_off, s_len, lid, rid, cost) in enumerate(ent_recs):
        packed24 = (lid & 0xFFF) | ((rid & 0xFFF) << 12)
        b0 = packed24 & 0xFF
        b1 = (packed24 >> 8) & 0xFF
        b2 = (packed24 >> 16) & 0xFF
        struct.pack_into("<IBBBBH", sec2, i * 10, s_off, s_len, b0, b1, b2, cost)

    sec3 = bytes(conn_bytes)

    sec4 = bytearray(len(sk_recs) * 16)
    for i, (h, (s_off, s_len)) in enumerate(sk_recs):
        struct.pack_into("<QII", sec4, i * 16, h, s_off, s_len)

    sec5 = bytearray(len(rc_recs) * 16)
    for i, (h, (s_off, s_len)) in enumerate(rc_recs):
        struct.pack_into("<QII", sec5, i * 16, h, s_off, s_len)

    sec6 = bytearray(len(pred_recs) * 16)
    for i, (h, (s_off, s_len)) in enumerate(pred_recs):
        struct.pack_into("<QII", sec6, i * 16, h, s_off, s_len)

    sections = [
        (sec0, len(sec0)),
        (bytes(sec1), len(rd_recs)),
        (bytes(sec2), len(ent_recs)),
        (sec3, len(sec3)),
        (bytes(sec4), len(sk_recs)),
        (bytes(sec5), len(rc_recs)),
        (bytes(sec6), len(pred_recs)),
        (b"", 0),
        (b"", 0),
        (b"", 0),
    ]

    header = bytearray(96)
    header[0:4] = b"XYJA"
    struct.pack_into("<III", header, 4, 1, dim, conn_scale)
    cur_off = 96
    for idx_s, (blob, cnt) in enumerate(sections):
        # 8-byte align each section
        if cur_off % 8 != 0:
            cur_off += 8 - (cur_off % 8)
        off_val = cur_off if cnt > 0 else 0
        struct.pack_into("<II", header, 16 + idx_s * 8, off_val, cnt)
        cur_off += len(blob)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    with open(out_path, "wb") as f:
        f.write(header)
        written = 96
        for blob, cnt in sections:
            if cnt == 0:
                continue
            if written % 8 != 0:
                pad = 8 - (written % 8)
                f.write(b"\x00" * pad)
                written += pad
            f.write(blob)
            written += len(blob)

    print(f"[build_xyja] WROTE {out_path} ({written / 1024 / 1024:.2f} MB)")
    print(
        f"  str_pool={len(sec0)/1024/1024:.2f}MB | readings={len(sec1)/1024/1024:.2f}MB | "
        f"entries={len(sec2)/1024/1024:.2f}MB | conn={len(sec3)/1024/1024:.2f}MB | "
        f"sk={len(sec4)/1024:.1f}KB | rc={len(sec5)/1024:.1f}KB | preds={len(sec6)/1024:.1f}KB"
    )


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--mozc-data", required=True, help="Path to mozc/src/data")
    ap.add_argument("--out", default="shared/dicts/xingyu_ja.xyja")
    ap.add_argument("--max-cost", type=int, default=7500)
    args = ap.parse_args()
    build_xyja(Path(args.mozc_data), Path(args.out), max_cost=args.max_cost)


if __name__ == "__main__":
    main()
