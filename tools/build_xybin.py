#!/usr/bin/env python3
"""
Build the zero-copy compact binary language pack: shared/dicts/xingyu_lm.xybin
Strictly uses ONLY 100% open-source CC-BY-4.0 Wanxiang data (NO proprietary / sogou_* files!):
  - zi.pro.dict.yaml        (complete CJK single-char pronunciations & frequencies)
  - jichu.pro.dict.yaml     (base Chinese phrase lexicon)
  - diming.pro.dict.yaml    (Chinese geographic place names)
  - mingren.pro.dict.yaml   (famous names & foreign transliterations)
  - en.dict.yaml            (English & tech lexicon)
  - Custom_Emoji.txt        (keyword -> emoji hints, filtered for universal non-political emojis)
  - wanxiang-lts-zh-hans.gram (open-source Rime::Grammar/1.0 statistical N-gram model)

Output binary layout (XYLM v1, Little-Endian, zero-copy safe Rust readable without unsafe):
  Header (96 bytes):
    0..4   : magic = b"XYLM"
    4..8   : version = 1 (u32)
    8..12  : flags = 0 (u32)
    12..16 : reserved = 0 (u32)
    16..96 : 10 section descriptors (off: u32, count: u32) = 80 bytes:
      0: str_pool       (off, byte_len)
      1: cn_entries     (off, count)  # 8B each: word_off(u32), word_len(u8), syl_cnt(u8), freq_q16(u16)
      2: py_index       (off, count)  # 12B each: py_hash(u64), entry_idx(u32), sorted by (py_hash, -freq_q16)
      3: init_index     (off, count)  # 12B each: init_hash(u64), entry_idx(u32), sorted by (init_hash, -freq_q16)
      4: tail_index     (off, count)  # 12B each: tail_hash(u64), entry_idx(u32), sorted by (tail_hash, -freq_q16)
      5: ngram_table    (off, count)  # 10B each: key_hash(u64), score_q16(u16), sorted by key_hash
      6: en_entries     (off, count)  # 8B each: word_off(u32), word_len(u8), flags(u8), freq_q16(u16), sorted by lower(word)
      7: emoji_index    (off, count)  # 12B each: kw_hash(u64), off24_len8(u32), sorted by kw_hash
      8: pred_index     (off, count)  # 12B each: ctx_hash(u64), off24_len8(u32), sorted by ctx_hash
      9: char_py_index  (off, count)  # 12B each: cp_u32(u32), py_off24_len8(u32), freq_u32(u32) - unused/reserved (0)
"""
import math
import mmap
import os
import re
import struct
import sys
import tempfile
import unicodedata
from collections import defaultdict

WANXIANG_DIR = os.path.join(os.environ.get("LOCALAPPDATA", ""), "XingYuIME", "runtime", "data")
REPO_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT_PATH = os.path.join(REPO_DIR, "shared", "dicts", "xingyu_lm.xybin")
SCRATCH = os.environ.get("XINGYU_LM_TMP", tempfile.gettempdir())

TONE_MAP = str.maketrans({
    "ā": "a", "á": "a", "ǎ": "a", "à": "a",
    "ē": "e", "é": "e", "ě": "e", "è": "e",
    "ī": "i", "í": "i", "ǐ": "i", "ì": "i",
    "ō": "o", "ó": "o", "ǒ": "o", "ò": "o",
    "ū": "u", "ú": "u", "ǔ": "u", "ù": "u",
    "ǖ": "v", "ǘ": "v", "ǚ": "v", "ǜ": "v", "ü": "v",
    "ń": "n", "ň": "n", "ǹ": "n", "ḿ": "m",
})

def fnv1a_64(data: bytes) -> int:
    h = 0xCBF29CE484222325
    for b in data:
        h ^= b
        h = (h * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h

def is_cjk(ch: str) -> bool:
    o = ord(ch)
    return (0x4E00 <= o <= 0x9FFF) or (0x3400 <= o <= 0x4DBF)

def normalize_py_token(tok: str) -> str:
    # Wanxiang pro format: "ā;ek" -> take before ';' -> strip tones
    if ";" in tok:
        tok = tok.split(";", 1)[0]
    # Also decompose NFD combining marks
    s = unicodedata.normalize("NFC", tok.strip().lower()).translate(TONE_MAP)
    s = "".join(c for c in s if "a" <= c <= "z")
    # Convert lv/nv/lve/nve consistently (XingYu core uses v for ü after l/n, u after j/q/x/y)
    if s in ("ju", "qu", "xu", "yu", "jue", "que", "xue", "yue", "juan", "quan", "xuan", "yuan", "jun", "qun", "xun", "yun"):
        return s
    if s.startswith(("jv", "qv", "xv", "yv")):
        s = s[0] + "u" + s[2:]
    return s

def parse_wanxiang_dict(path: str, max_len: int = 8):
    """Yield (word, full_py_str, syls_list, freq_int) for clean CJK entries."""
    in_body = False
    with open(path, "r", encoding="utf-8", errors="ignore") as f:
        for line in f:
            if not in_body:
                if line.startswith("..."):
                    in_body = True
                continue
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            if len(parts) < 2:
                continue
            word = parts[0].strip()
            if not word or len(word) > max_len or not all(is_cjk(c) for c in word):
                continue
            raw_syls = parts[1].strip().split()
            if len(raw_syls) != len(word):
                continue
            syls = [normalize_py_token(t) for t in raw_syls]
            if any(not s for s in syls):
                continue
            freq = 10
            if len(parts) >= 3:
                try:
                    freq = int(float(parts[2].strip()))
                except ValueError:
                    freq = 10
            if freq < 1:
                freq = 1
            yield word, " ".join(syls), syls, freq

def load_curated_base_lexicon():
    """Preserve all existing curated core entries + 33 essential numerals."""
    base_tsv = os.path.join(REPO_DIR, "shared", "dicts", "xingyu_core_lexicon.tsv")
    entries = {}
    with open(base_tsv, "r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            if len(parts) < 2:
                continue
            py = parts[0].strip().lower()
            word = parts[1].strip()
            freq = int(parts[2]) if len(parts) >= 3 and parts[2].isdigit() else 100
            if not word or not all(is_cjk(c) for c in word):
                continue
            syls = py.split()
            if len(syls) != len(word):
                continue
            key = (word, py)
            if key not in entries or freq > entries[key]:
                entries[key] = freq
    return entries

def quantize_freq(freq: int) -> int:
    # Monotonic log-frequency mapping into u16 [1..65535]
    # freq in [1 .. 100_000_000] -> ln(freq+1) in [0.69 .. 18.42]
    val = math.log(max(1, freq) + 1.0)
    q = int(round((val / 19.0) * 65535.0))
    return max(1, min(65535, q))

def syllable_initial(syl: str) -> str:
    return syl[0] if syl else ""

def build_cn_lexicon():
    print("Loading CC-BY-4.0 Wanxiang Chinese dictionaries...")
    # Start with curated core entries (scaled nicely) so ZERO existing regressions occur
    merged = {}  # (word, full_py) -> freq

    def upsert(word, full_py, freq, boost=1.0):
        f = int(max(1, freq * boost))
        k = (word, full_py)
        prev = merged.get(k)
        if prev is None or f > prev:
            merged[k] = f

    # 1. Existing core lexicon (preserves established frequency balance for common words/chars)
    core_entries = load_curated_base_lexicon()
    for (w, py), f in core_entries.items():
        upsert(w, py, f)
    print(f"  Core TSV loaded: {len(merged)} entries")

    # 2. zi.pro (single chars — ensure rich deep single-char lookup across all 460+ syllables!)
    zi_path = os.path.join(WANXIANG_DIR, "dicts", "zi.pro.dict.yaml")
    zi_list = list(parse_wanxiang_dict(zi_path, max_len=1))
    zi_list.sort(key=lambda x: -x[3])
    # Keep top 14,000 (char, py) readings (covers all GBK/GB2312 + common Ext-A & polyphones)
    zi_added = 0
    for w, py, _, f in zi_list[:14000]:
        if (w, py) not in merged:
            upsert(w, py, min(f, 500000))
            zi_added += 1
    print(f"  zi.pro added: {zi_added} single-char readings")

    # 3. jichu.pro (1.57M words -> keep top 360,000 highest-frequency 2..7 char words!)
    # jichu.pro is the authoritative modern Chinese frequency backbone.
    jc_path = os.path.join(WANXIANG_DIR, "dicts", "jichu.pro.dict.yaml")
    jc_by_len = defaultdict(list)
    for w, py, _, f in parse_wanxiang_dict(jc_path, max_len=7):
        if len(w) >= 2:
            jc_by_len[len(w)].append((f, w, py))
    quotas = {2: 145000, 3: 105000, 4: 80000, 5: 16000, 6: 9000, 7: 5000}
    len_floors = {2: 150, 3: 1500, 4: 4500, 5: 12000, 6: 15000, 7: 18000}
    jc_added = 0
    for L, q in quotas.items():
        arr = jc_by_len[L]
        arr.sort(key=lambda x: -x[0])
        floor_v = len_floors[L]
        for f, w, py in arr[:q]:
            scaled = max(floor_v, int(f * 4.0))
            if (w, py) not in merged:
                upsert(w, py, scaled)
                jc_added += 1
            else:
                if scaled > merged[(w, py)]:
                    merged[(w, py)] = scaled
    print(f"  jichu.pro merged/added: {jc_added} words")

    # 3b. duoyin.pro (CC-BY-4.0 polyphone readings) & yiren.pro (modern pop culture / creators / actors)
    dy_path = os.path.join(WANXIANG_DIR, "dicts", "duoyin.pro.dict.yaml")
    if os.path.exists(dy_path):
        dy_added = 0
        for w, py, _, f in parse_wanxiang_dict(dy_path, max_len=6):
            if len(w) >= 2:
                scaled = max(600, int(f * 3.0))
                if (w, py) not in merged or scaled > merged[(w, py)]:
                    upsert(w, py, scaled)
                    dy_added += 1
        print(f"  duoyin.pro added/upgraded: {dy_added} polyphone words")

    yr_path = os.path.join(WANXIANG_DIR, "dicts", "yiren.pro.dict.yaml")
    if os.path.exists(yr_path):
        yr_list = sorted(parse_wanxiang_dict(yr_path, max_len=6), key=lambda x: -x[3])[:12000]
        yr_added = 0
        for w, py, _, f in yr_list:
            if len(w) >= 2:
                scaled = max(1800 if len(w) >= 3 else 300, int(f * 2.0))
                if (w, py) not in merged or scaled > merged[(w, py)]:
                    upsert(w, py, scaled)
                    yr_added += 1
        print(f"  yiren.pro added/upgraded: {yr_added} pop-culture names")

    # 4. diming.pro (Chinese places): top 24,000 by freq (captures ALL 2/3-char famous places like 张家界/景德镇/九寨沟)
    # PLUS top 12,000 4..7-char places (captures 乌鲁木齐/呼和浩特/齐齐哈尔/克拉玛依)!
    # Avoid inflating rare freq<50 village/town names (e.g. `集兵镇` must NEVER shred everyday `疾病诊断与`!).
    dm_path = os.path.join(WANXIANG_DIR, "dicts", "diming.pro.dict.yaml")
    dm_list = list(parse_wanxiang_dict(dm_path, max_len=7))
    dm_by_freq = sorted(dm_list, key=lambda x: -x[3])[:24000]
    dm_long = sorted([x for x in dm_list if len(x[0]) >= 4], key=lambda x: -x[3])[:12000]
    dm_seen = set()
    dm_added = 0
    dm_floors = {2: 80, 3: 320, 4: 1800, 5: 8000, 6: 12000, 7: 15000}
    for w, py, _, f in dm_by_freq + dm_long:
        if len(w) < 2 or (w, py) in dm_seen:
            continue
        dm_seen.add((w, py))
        floor_v = dm_floors.get(len(w), 400) if f >= 40 else min(120, f * 2)
        scaled = max(floor_v, int(f * 1.5))
        if (w, py) not in merged or scaled > merged[(w, py)]:
            upsert(w, py, scaled)
            dm_added += 1
    print(f"  diming.pro added/upgraded: {dm_added} places")

    # 5. mingren.pro (ALL 22,300+ famous names & foreign transliterations, len >= 2):
    # Scale 2.5x so `和平` (13694*4=54776) safely beats `何平` (13009*2.5=32522) while famous names
    # (`曹操`, `刘备`, `张飞`, `杜甫`, `屈原`, `鲁迅`, `辛弃疾`, `黄仁勋`) cleanly win over non-name homophones!
    mr_path = os.path.join(WANXIANG_DIR, "dicts", "mingren.pro.dict.yaml")
    mr_list = list(parse_wanxiang_dict(mr_path, max_len=8))
    mr_list.sort(key=lambda x: -x[3])
    mr_added = 0
    mr_floors = {2: 400, 3: 3600, 4: 6500, 5: 15000, 6: 17000, 7: 19000, 8: 20000}
    for w, py, _, f in mr_list:
        if len(w) >= 2:
            scaled = max(mr_floors.get(len(w), 3600), int(f * 2.5))
            if (w, py) not in merged or scaled > merged[(w, py)]:
                upsert(w, py, scaled)
                mr_added += 1
    print(f"  mingren.pro added/upgraded: {mr_added} famous names")

    # 6. Essential modern tech / IME / famous literary names & numerals guarantee
    essentials = [
        ("保尔柯察金", "bao er ke cha jin", 180000),
        ("星语输入法", "xing yu shu ru fa", 220000),
        ("搜狗输入法", "sou gou shu ru fa", 150000),
        ("微软拼音", "wei ruan pin yin", 120000),
        ("菜单栏", "cai dan lan", 120000),
        ("候选框", "hou xuan kuang", 120000),
        ("候选词", "hou xuan ci", 140000),
        ("输入框", "shu ru kuang", 140000),
        ("输入法", "shu ru fa", 260000),
        ("词库", "ci ku", 180000),
        ("双拼", "shuang pin", 180000),
        ("全拼", "quan pin", 160000),
        ("简拼", "jian pin", 120000),
        ("安装包", "an zhuang bao", 150000),
        ("模拟器", "mo ni qi", 150000),
        ("本机", "ben ji", 120000),
        ("实测", "shi ce", 120000),
        ("复审", "fu shen", 100000),
        ("盲审", "mang shen", 80000),
        ("发版", "fa ban", 110000),
        ("小鹤双拼", "xiao he shuang pin", 160000),
        ("人名模式", "ren ming mo shi", 120000),
        ("拆字模式", "chai zi mo shi", 100000),
        ("黑神话悟空", "hei shen hua wu kong", 140000),
        ("星穹铁道", "xing qiong tie dao", 140000),
        ("绝区零", "jue qu ling", 120000),
        ("哔哩哔哩", "bi li bi li", 160000),
        ("小红书", "xiao hong shu", 180000),
        ("微信公众号", "wei xin gong zhong hao", 150000),
        ("高德地图", "gao de di tu", 150000),
        ("网易云音乐", "wang yi yun yin yue", 150000),
        ("哈尔滨工业大学", "ha er bin gong ye da xue", 120000),
        ("浙江大学", "zhe jiang da xue", 180000),
        ("北京大学", "bei jing da xue", 220000),
        ("清华大学", "qing hua da xue", 220000),
        ("复旦大学", "fu dan da xue", 180000),
        ("上海交通大学", "shang hai jiao tong da xue", 160000),
        ("中国科学技术大学", "zhong guo ke xue ji shu da xue", 150000),
        ("南京大学", "nan jing da xue", 170000),
        ("武汉大学", "wu han da xue", 170000),
        ("中山大学", "zhong shan da xue", 160000),
        ("华中科技大学", "hua zhong ke ji da xue", 150000),
        ("西安交通大学", "xi an jiao tong da xue", 150000),
        ("四川大学", "si chuan da xue", 150000),
        ("同济大学", "tong ji da xue", 160000),
        ("南开大学", "nan kai da xue", 150000),
        ("天津大学", "tian jin da xue", 150000),
        ("厦门大学", "xia men da xue", 160000),
        ("东南大学", "dong nan da xue", 150000),
        ("山东大学", "shan dong da xue", 150000),
        ("中国人民大学", "zhong guo ren min da xue", 160000),
        ("北京师范大学", "bei jing shi fan da xue", 150000),
        ("北京航空航天大学", "bei jing hang kong hang tian da xue", 140000),
        ("记住", "ji zhu", 260000), ("记得", "ji de", 280000),
        ("统一", "tong yi", 280000), ("重置", "chong zhi", 220000),
        ("恢复", "hui fu", 280000), ("启用", "qi yong", 240000),
        ("导出", "dao chu", 240000), ("导入", "dao ru", 240000),
        ("核验", "he yan", 180000), ("悬浮", "xuan fu", 200000),
        ("退格键", "tui ge jian", 160000), ("公证", "gong zheng", 200000),
        ("全半角", "quan ban jiao", 150000), ("便携版", "bian xie ban", 160000),
        ("亚甲二氧基", "ya jia er yang ji", 90000),
        ("奥司他韦", "ao si ta wei", 100000),
        ("二甲双胍", "er jia shuang gua", 100000),
        ("布洛芬", "bu luo fen", 130000),
        ("阿莫西林", "a mo xi lin", 130000),
        # Fundamental Chinese numerals (guaranteed strong frequencies)
        ("二百", "er bai", 220000), ("两百", "liang bai", 240000),
        ("三百", "san bai", 260000), ("四百", "si bai", 220000),
        ("五百", "wu bai", 260000), ("六百", "liu bai", 220000),
        ("七百", "qi bai", 220000), ("八百", "ba bai", 220000),
        ("九百", "jiu bai", 220000), ("一千", "yi qian", 260000),
        ("二千", "er qian", 180000), ("两千", "liang qian", 240000),
        ("三千", "san qian", 240000), ("四千", "si qian", 180000),
        ("五千", "wu qian", 240000), ("六千", "liu qian", 180000),
        ("七千", "qi qian", 180000), ("八千", "ba qian", 180000),
        ("九千", "jiu qian", 180000), ("一万", "yi wan", 260000),
        ("两万", "liang wan", 220000), ("三万", "san wan", 200000),
        ("四万", "si wan", 180000), ("五万", "wu wan", 220000),
        ("六万", "liu wan", 180000), ("七万", "qi wan", 180000),
        ("八万", "ba wan", 180000), ("九万", "jiu wan", 180000),
        ("一亿", "yi yi", 220000), ("两亿", "liang yi", 200000),
        ("十六", "shi liu", 180000), ("十七", "shi qi", 180000),
        ("十八", "shi ba", 220000), ("十九", "shi jiu", 180000),
        ("二十", "er shi", 380000), ("三十", "san shi", 360000),
        ("四十", "si shi", 320000), ("五十", "wu shi", 360000),
        ("六十", "liu shi", 320000), ("七十", "qi shi", 320000),
        ("八十", "ba shi", 340000), ("九十", "jiu shi", 320000),
        ("零一", "ling yi", 140000), ("零二", "ling er", 140000),
        ("零三", "ling san", 140000), ("零四", "ling si", 140000),
        ("零五", "ling wu", 150000), ("零六", "ling liu", 140000),
        ("零七", "ling qi", 140000), ("零八", "ling ba", 150000),
        ("零九", "ling jiu", 140000),
        # Modern 2026 everyday / tech / AI / workflow / gaming vocabulary calibration
        ("耗时", "hao shi", 180000), ("确认", "que ren", 260000), ("正式", "zheng shi", 240000),
        ("不再", "bu zai", 220000), ("历史", "li shi", 260000), ("接口", "jie kou", 210000),
        ("想去", "xiang qu", 260000), ("我想去", "wo xiang qu", 260000), ("候选", "hou xuan", 210000), ("沙盒", "sha he", 150000),
        ("挂载", "gua zai", 150000), ("收尾", "shou wei", 150000), ("提示", "ti shi", 240000),
        ("撤回", "che hui", 180000), ("报错", "bao cuo", 210000), ("重装", "chong zhuang", 160000),
        ("对标", "dui biao", 160000), ("卡顿", "ka dun", 190000), ("算力", "suan li", 190000),
        ("大模型", "da mo xing", 220000), ("智能体", "zhi neng ti", 190000), ("显存", "xian cun", 180000),
        ("自进化", "zi jin hua", 150000), ("热更新", "re geng xin", 180000), ("剪贴板", "jian tie ban", 190000),
        ("快捷键", "kuai jie jian", 210000), ("工作区", "gong zuo qu", 160000), ("环境变量", "huan jing bian liang", 180000),
        ("上下文", "shang xia wen", 210000), ("输入预测", "shu ru yu ce", 150000), ("辅助码", "fu zhu ma", 160000),
        ("长按", "chang an", 170000), ("收口", "shou kou", 130000), ("排查", "pai cha", 190000),
        ("断网", "duan wang", 170000), ("同步", "tong bu", 240000), ("本地化", "ben di hua", 170000),
        ("隐私", "yin si", 210000), ("买断", "mai duan", 150000), ("邀请码", "yao qing ma", 170000),
        ("单字", "dan zi", 180000), ("不吞键", "bu tun jian", 120000), ("组件", "zu jian", 210000),
        ("子项", "zi xiang", 140000), ("最优", "zui you", 190000), ("合规", "he gui", 170000),
        ("光追", "guang zhui", 150000), ("高刷", "gao shua", 150000), ("降噪", "jiang zao", 180000),
        ("软路由", "ruan lu you", 150000), ("旁路由", "pang lu you", 140000), ("虚拟机", "xu ni ji", 180000),
        ("无畏契约", "wu wei qi yue", 160000), ("赛博朋克", "sai bo peng ke", 170000),
        ("艾尔登法环", "ai er deng fa huan", 160000), ("鸣潮", "ming chao", 160000),
        ("原神", "yuan shen", 210000), ("王者荣耀", "wang zhe rong yao", 220000),
        ("和平精英", "he ping jing ying", 190000), ("英雄联盟", "ying xiong lian meng", 220000),
        ("拼多多", "pin duo duo", 210000), ("支付宝", "zhi fu bao", 260000),
        ("美团", "mei tuan", 240000), ("微信", "wei xin", 320000), ("抖音", "dou yin", 280000),
        ("提示词", "ti shi ci", 190000), ("微调", "wei tiao", 170000), ("量化", "liang hua", 180000),
        ("帧率", "zhen lv", 170000), ("编码段", "bian ma duan", 140000), ("流水线", "liu shui xian", 190000),
    ]
    for w, py, f in essentials:
        upsert(w, py, f)

    print(f"Total merged Chinese lexicon entries: {len(merged)}")
    return merged

def build_en_lexicon():
    print("Loading CC-BY-4.0 Wanxiang en.dict.yaml + curated proper-case tech brands...")
    en_path = os.path.join(WANXIANG_DIR, "dicts", "en.dict.yaml")
    words = {}  # lower -> (display, freq, is_brand)
    in_body = False
    with open(en_path, "r", encoding="utf-8", errors="ignore") as f:
        for line in f:
            if not in_body:
                if line.startswith("..."):
                    in_body = True
                continue
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            w = parts[0].strip()
            if not (2 <= len(w) <= 28) or not all(c.isascii() and (c.isalnum() or c in "-_.'+#") for c in w):
                continue
            if not any(c.isalpha() for c in w):
                continue
            freq = 10
            if len(parts) >= 3:
                try:
                    freq = int(float(parts[2].strip()))
                except ValueError:
                    freq = 10
            low = w.lower()
            is_brand = any(c.isupper() for c in w[1:]) or (w.isupper() and 2 <= len(w) <= 6)
            prev = words.get(low)
            if prev is None or freq > prev[1]:
                words[low] = (w, max(1, freq), is_brand)

    # Curated high-priority proper-case tech / OS / consumer brands (boosted!)
    brands = [
        "iPhone", "iPad", "iPadOS", "iOS", "macOS", "MacBook", "Mac", "iMac", "AirPods", "Apple", "AppStore",
        "TestFlight", "Xcode", "Swift", "SwiftUI", "Objective-C", "CoreML", "Metal", "Safari", "iCloud",
        "Windows", "PowerShell", "WinUI", "VisualStudio", "VSCode", "TypeScript", "JavaScript", "CSharp", "DotNet",
        "Android", "Kotlin", "Gradle", "Jetpack", "APK", "ADB", "Chrome", "Chromium", "Google", "Gemini", "DeepMind",
        "GitHub", "GitLab", "Git", "Docker", "Kubernetes", "K8s", "Linux", "Ubuntu", "Debian", "Proxmox", "Nginx",
        "Python", "Rust", "Cargo", "Java", "Golang", "NodeJS", "React", "Vue", "NextJS", "Vite", "Tauri", "Electron",
        "SQLite", "MySQL", "PostgreSQL", "Redis", "MongoDB", "GraphQL", "gRPC", "REST", "JSON", "YAML", "TOML",
        "HTML", "CSS", "HTTP", "HTTPS", "SSH", "TLS", "SSL", "DNS", "VPN", "Proxy", "WiFi", "Bluetooth", "USB",
        "API", "SDK", "CLI", "GUI", "UI", "UX", "CI", "CD", "PR", "Bug", "Issue", "Commit", "Branch", "Merge",
        "LLM", "AI", "AGI", "GPT", "ChatGPT", "OpenAI", "Claude", "Anthropic", "DeepSeek", "Qwen", "Llama", "Ollama",
        "NVIDIA", "CUDA", "RTX5080", "GPU", "CPU", "RAM", "SSD", "NAS", "HDMI", "HDR", "FPS", "4K", "1080p",
        "PDF", "PPT", "Excel", "Word", "Markdown", "README", "DMG", "ZIP", "EXE", "DLL", "IPA", "MP4", "MP3", "PNG", "WebP",
        "OneDrive", "Bilibili", "YouTube", "Twitter", "Reddit", "Discord", "Telegram", "Slack", "Notion", "Figma",
        "FFmpeg", "Whisper", "ComfyUI", "PyTorch", "TensorFlow", "ONNX", "HuggingFace", "Colab",
        "Offer", "KPI", "OKR", "PRD", "PM", "HR", "CEO", "CTO", "MVP", "SaaS", "KFC", "NBA", "CBA", "MV", "PS", "Link",
        "localhost", "Control", "Shift", "Alt", "Cmd", "Tab", "Enter", "Esc",
        "Antigravity", "LMStudio", "MLX", "vLLM", "Cursor", "Windsurf", "iStoreOS", "fnOS",
        "WireGuard", "Tailscale", "Cloudflare", "Vercel", "Supabase", "Svelte", "Tailwind",
        "WebAssembly", "WebGPU", "DirectX", "Vulkan", "DLSS", "FSR", "OLED", "MiniLED",
        "Thunderbolt", "TypeC", "NVMe", "DDR5", "PCIe", "WiFi7", "IPv6", "IPv4", "ARM64",
        "RTX5090", "RTX4090", "M4", "M5", "visionOS", "watchOS", "tvOS", "TSF", "IME", "VRAM",
        "Codex", "WebDAV", "Syncthing", "Argon2", "OnePlus", "Snapdragon", "Rime", "ChaCha20",
        "Zeroize", "Voronoi", "Haptic", "Taptic", "Jetsam", "TestFlight", "AppStore", "OpenCC",
    ]
    for b in brands:
        words[b.lower()] = (b, 500000, True)

    # Keep top 42,000 English words by freq, then sort lexicographically by lowercase for binary prefix search!
    items = list(words.items())
    items.sort(key=lambda kv: -kv[1][1])
    items = items[:42000]
    items.sort(key=lambda kv: kv[0])
    print(f"  Selected {len(items)} English/brand entries")
    return [v for _, v in items]

def build_emoji_hints():
    print("Loading CC-BY-4.0 Custom_Emoji.txt (filtering regional flags for App Store compliance)...")
    p = os.path.join(WANXIANG_DIR, "opencc", "wanxiang", "Custom_Emoji.txt")
    # Block regional indicator flags (U+1F1E6..U+1F1FF) and flag emojis from auto-hints
    def has_flag(s: str) -> bool:
        return any((0x1F1E6 <= ord(c) <= 0x1F1FF) or ord(c) in (0x1F3F3, 0x1F3F4, 0x1F6A9) for c in s)
    hints = {}
    if os.path.exists(p):
        with open(p, "r", encoding="utf-8", errors="ignore") as f:
            for line in f:
                line = line.strip()
                if not line or "\t" not in line:
                    continue
                kw, vals = line.split("\t", 1)
                kw = kw.strip()
                if not (1 <= len(kw) <= 4) or not all(is_cjk(c) for c in kw):
                    continue
                # Pick first non-ASCII, non-CJK, non-flag emoji token
                for tok in vals.strip().split():
                    if tok == kw or has_flag(tok):
                        continue
                    if any(ord(c) >= 0x2600 and not is_cjk(c) for c in tok):
                        if kw not in hints:
                            hints[kw] = tok
                        break
    # Ensure high-frequency friendly daily emojis exist
    curated = {
        "你好": "👋", "哈哈": "😄", "哈哈哈": "😂", "笑死": "🤣", "开心": "😊", "喜欢": "❤️",
        "爱你": "❤️", "加油": "💪", "赞": "👍", "点赞": "👍", "棒": "👍", "厉害": "🔥",
        "火": "🔥", "哭": "😭", "难过": "😢", "生气": "😠", "震惊": "😱", "思考": "🤔",
        "好的": "👌", "收到": "👌", "谢谢": "🙏", "感谢": "🙏", "抱歉": "🙇", "再见": "👋",
        "晚安": "🌙", "早安": "☀️", "太阳": "☀️", "月亮": "🌙", "星星": "⭐", "闪电": "⚡",
        "庆祝": "🎉", "恭喜": "🎉", "生日": "🎂", "红包": "🧧", "钱": "💰", "咖啡": "☕",
        "吃饭": "🍚", "啤酒": "🍺", "西瓜": "🍉", "猫": "🐱", "狗": "🐶", "玫瑰": "🌹",
        "电脑": "💻", "手机": "📱", "火箭": "🚀", "目标": "🎯", "成功": "✅", "完成": "✅",
        "警告": "⚠️", "错误": "❌", "提醒": "⏰", "音乐": "🎵", "照片": "📷", "邮件": "📧",
    }
    hints.update(curated)
    print(f"  Selected {len(hints)} clean universal emoji hints")
    return hints

def extract_utility_ngrams_and_preds(cn_merged: dict):
    """
    Distill high-utility 2..4 char statistical N-grams + contextual next-word predictions
    directly from CC-BY-4.0 wanxiang-lts-zh-hans.gram using C++ helper!
    We pass our top common chars/words to the C++ helper so we keep the ~360k MOST USEFUL
    everyday statistical collocations (NOT rare poetry!) plus top 15,000 context predictions!
    """
    # Build char frequency table from cn_merged (top 3,800 common chars!)
    char_freq = defaultdict(int)
    word_set = set()
    for (w, _), f in cn_merged.items():
        if len(w) == 1:
            char_freq[w] += f
        else:
            word_set.add(w)
            for ch in w:
                char_freq[ch] += max(1, f // 10)
    top_chars = [ch for ch, _ in sorted(char_freq.items(), key=lambda x: -x[1])[:3800]]
    char_rank_path = os.path.join(SCRATCH, "common_chars_3800.txt")
    with open(char_rank_path, "w", encoding="utf-8") as f:
        for idx, ch in enumerate(top_chars):
            # weight from 1000 down to 100
            wt = max(100, 1000 - int(idx * 900 / 3800))
            f.write(f"{ord(ch)}\t{wt}\n")

    word_list_path = os.path.join(SCRATCH, "common_words_all.txt")
    with open(word_list_path, "w", encoding="utf-8") as f:
        for (w, _), freq in cn_merged.items():
            if 1 <= len(w) <= 4:
                f.write(f"{w}\t{freq}\n")

    # Compile & run fast C++ utility-weighted N-gram & context-prediction extractor
    cpp_path = os.path.join(SCRATCH, "distill_gram_utility.cpp")
    exe_path = os.path.join(SCRATCH, "distill_gram_utility.exe")
    ngram_out = os.path.join(SCRATCH, "distilled_ngrams.tsv")
    pred_out = os.path.join(SCRATCH, "distilled_preds.tsv")

    cpp_code = r'''
#include <cstdio>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <vector>
#include <string>
#include <algorithm>
#include <unordered_map>
#include <unordered_set>

static const uint32_t* g_arr = nullptr;
static size_t g_arr_len = 0;
static uint16_t g_char_wt[65536] = {0};

struct GramRec {
    uint64_t utility;
    uint32_t raw_val;
    std::string utf8;
};

static void appendUtf8(std::string& out, uint32_t cp) {
    out.push_back((char)(0xE0 | (cp >> 12)));
    out.push_back((char)(0x80 | ((cp >> 6) & 0x3F)));
    out.push_back((char)(0x80 | (cp & 0x3F)));
}

static std::vector<GramRec> g_c2, g_c3, g_c4;
static uint32_t g_cps[8];

// Keep top continuations for common 1-char & 2-char prefixes directly from .gram!
struct ContItem { uint32_t score; std::string next; };
static std::unordered_map<std::string, std::vector<ContItem>> g_preds;
static std::unordered_set<std::string> g_valid_words;

static void dfs(size_t pos, uint32_t u, int chars) {
    uint32_t off = (u >> 10) << ((u & (1u << 9)) >> 6);
    if ((u & (1u << 8)) && chars >= 2 && chars <= 4) {
        size_t lp = pos ^ off;
        if (lp < g_arr_len) {
            uint32_t val = g_arr[lp] & 0x7FFFFFFFu;
            if (val >= 85000) {
                // Compute char-commonness geometric proxy (min char wt + avg char wt)
                uint32_t min_wt = 1000, sum_wt = 0;
                for (int i = 0; i < chars; ++i) {
                    uint32_t w = g_char_wt[g_cps[i]];
                    if (w < min_wt) min_wt = w;
                    sum_wt += w;
                }
                if (min_wt >= 110) {
                    std::string s; s.reserve(chars * 3);
                    for (int i = 0; i < chars; ++i) appendUtf8(s, g_cps[i]);
                    // Utility combines statistical collocation strength (val), everyday char commonness,
                    // AND a structural boost when a 3/4-char sequence is a real word+word collocation (`设置+完成`, `导出+日志`)!
                    uint64_t base_u = (uint64_t)val * (uint64_t)(min_wt + sum_wt / (uint32_t)chars);
                    if (chars == 2) {
                        g_c2.push_back({base_u, val, s});
                    } else if (chars == 3 && val >= 105000 && min_wt >= 130) {
                        bool is_word_pair = (g_valid_words.count(s.substr(0, 6)) && g_char_wt[g_cps[2]] >= 160)
                            || (g_valid_words.count(s.substr(3, 6)) && g_char_wt[g_cps[0]] >= 160)
                            || g_valid_words.count(s);
                        if (is_word_pair) base_u = base_u * 3;
                        g_c3.push_back({base_u, val, s});
                    } else if (chars == 4 && val >= 120000 && min_wt >= 130) {
                        bool is_2_2 = g_valid_words.count(s.substr(0, 6)) && g_valid_words.count(s.substr(6, 6));
                        if (is_2_2) {
                            base_u = base_u * 5;
                            g_c4.push_back({base_u, val, s});
                        } else if (min_wt >= 340 && val >= 150000) {
                            g_c4.push_back({base_u, val, s});
                        }
                    }

                    // Feed contextual prediction candidates using true score-based top-K replacement
                    // (NEVER cap by insertion order, because DFS visits CJK in Unicode U+4E00..U+9FFF order!)
                    auto pushPred = [](const std::string& ctx, uint32_t sc, const std::string& nxt, size_t cap) {
                        auto& v = g_preds[ctx];
                        for (auto& it : v) {
                            if (it.next == nxt) {
                                if (sc > it.score) it.score = sc;
                                return;
                            }
                        }
                        if (v.size() < cap) {
                            v.push_back({sc, nxt});
                        } else {
                            size_t min_i = 0;
                            for (size_t k = 1; k < v.size(); ++k) {
                                if (v[k].score < v[min_i].score) min_i = k;
                            }
                            if (sc > v[min_i].score) {
                                v[min_i] = {sc, nxt};
                            }
                        }
                    };
                    if (val >= 135000 && min_wt >= 300) {
                        if (chars == 2) {
                            std::string c1; appendUtf8(c1, g_cps[0]);
                            std::string n1; appendUtf8(n1, g_cps[1]);
                            pushPred(c1, val + min_wt * 20, n1, 24);
                        } else if (chars == 3) {
                            // 1-char ctx -> 2-char word, AND 2-char ctx -> 1-char next
                            std::string c1; appendUtf8(c1, g_cps[0]);
                            std::string n2; appendUtf8(n2, g_cps[1]); appendUtf8(n2, g_cps[2]);
                            if (g_valid_words.count(n2)) {
                                pushPred(c1, val + min_wt * 25, n2, 24);
                            }
                            std::string c2; appendUtf8(c2, g_cps[0]); appendUtf8(c2, g_cps[1]);
                            std::string n1; appendUtf8(n1, g_cps[2]);
                            if (g_valid_words.count(c2)) {
                                pushPred(c2, val + min_wt * 15, n1, 16);
                            }
                        } else if (chars == 4 && val >= 152000 && min_wt >= 400) {
                            std::string c2; appendUtf8(c2, g_cps[0]); appendUtf8(c2, g_cps[1]);
                            std::string n2; appendUtf8(n2, g_cps[2]); appendUtf8(n2, g_cps[3]);
                            if (g_valid_words.count(c2) && g_valid_words.count(n2)) {
                                pushPred(c2, val + min_wt * 30, n2, 16);
                            }
                        }
                    }
                }
            }
        }
    }
    if (chars >= 4) return;

    // Only descend into common CJK characters (massive speedup + zero noise!)
    for (uint32_t b0 = 0x8E; b0 <= 0xDF; ++b0) {
        size_t p1 = pos ^ off ^ b0;
        if (p1 >= g_arr_len) continue;
        uint32_t u1 = g_arr[p1];
        if ((u1 & 0x800000FFu) != b0) continue;
        uint32_t hi = (b0 - 0x40) << 8;
        uint32_t off1 = (u1 >> 10) << ((u1 & (1u << 9)) >> 6);
        for (uint32_t b1 = 1; b1 <= 255; ++b1) {
            uint32_t cp = hi | b1;
            if (g_char_wt[cp] == 0) continue;
            size_t p2 = p1 ^ off1 ^ b1;
            if (p2 >= g_arr_len) continue;
            uint32_t u2 = g_arr[p2];
            if ((u2 & 0x800000FFu) != b1) continue;
            g_cps[chars] = cp;
            dfs(p2, u2, chars + 1);
        }
    }
    // 0xE1 for xx00 (includes U+4E00 '一')
    {
        size_t p1 = pos ^ off ^ 0xE1u;
        if (p1 < g_arr_len) {
            uint32_t u1 = g_arr[p1];
            if ((u1 & 0x800000FFu) == 0xE1u) {
                uint32_t off1 = (u1 >> 10) << ((u1 & (1u << 9)) >> 6);
                for (uint32_t b1 = 0x8E; b1 <= 0xDF; ++b1) {
                    uint32_t cp = (b1 - 0x40) << 8;
                    if (g_char_wt[cp] == 0) continue;
                    size_t p2 = p1 ^ off1 ^ b1;
                    if (p2 >= g_arr_len) continue;
                    uint32_t u2 = g_arr[p2];
                    if ((u2 & 0x800000FFu) != b1) continue;
                    g_cps[chars] = cp;
                    dfs(p2, u2, chars + 1);
                }
            }
        }
    }
}

int main(int argc, char** argv) {
    // args: gram_path char_rank_path word_list_path ngram_out pred_out
    FILE* fc = fopen(argv[2], "r");
    uint32_t cp, wt;
    while (fscanf(fc, "%u\t%u", &cp, &wt) == 2) {
        if (cp < 65536) g_char_wt[cp] = (uint16_t)wt;
    }
    fclose(fc);

    FILE* fw = fopen(argv[3], "r");
    char line[256];
    while (fgets(line, sizeof(line), fw)) {
        char* tab = strchr(line, '\t');
        if (!tab) continue;
        *tab = 0;
        g_valid_words.insert(line);
    }
    fclose(fw);

    FILE* fg = fopen(argv[1], "rb");
    fseek(fg, 0, SEEK_END);
    long long sz = _ftelli64(fg);
    fseek(fg, 0, SEEK_SET);
    std::vector<uint8_t> raw((size_t)sz);
    fread(raw.data(), 1, (size_t)sz, fg);
    fclose(fg);
    g_arr = reinterpret_cast<const uint32_t*>(raw.data() + 44);
    g_arr_len = (size_t)(sz - 44) / 4;

    g_c2.reserve(100000);
    g_c3.reserve(600000);
    g_c4.reserve(600000);
    dfs(0, g_arr[0], 0);
    printf("Utility-filtered raw: c2=%zu c3=%zu c4=%zu pred_keys=%zu\n",
           g_c2.size(), g_c3.size(), g_c4.size(), g_preds.size());

    auto keepTop = [](std::vector<GramRec>& v, size_t k) {
        if (v.size() > k) {
            std::nth_element(v.begin(), v.begin() + k, v.end(), [](const GramRec& a, const GramRec& b){ return a.utility > b.utility; });
            v.resize(k);
        }
    };
    keepTop(g_c2, 150000);
    keepTop(g_c3, 450000);
    keepTop(g_c4, 550000);

    FILE* out1 = fopen(argv[4], "wb");
    for (auto* vec : {&g_c2, &g_c3, &g_c4}) {
        for (const auto& e : *vec) fprintf(out1, "%s\t%u\n", e.utf8.c_str(), e.raw_val);
    }
    fclose(out1);
    printf("Wrote %zu utility N-grams\n", g_c2.size() + g_c3.size() + g_c4.size());

    // Keep top 40,000 most informative context triggers with up to 8 deduplicated continuations each
    std::vector<std::pair<uint64_t, std::string>> ranked_ctx;
    ranked_ctx.reserve(g_preds.size());
    for (auto& kv : g_preds) {
        auto& v = kv.second;
        std::sort(v.begin(), v.end(), [](const ContItem& a, const ContItem& b){ return a.score > b.score; });
        uint64_t best = v.empty() ? 0 : (uint64_t)v[0].score + (uint64_t)v.size() * 1000;
        ranked_ctx.push_back({best, kv.first});
    }
    if (ranked_ctx.size() > 40000) {
        std::nth_element(ranked_ctx.begin(), ranked_ctx.begin() + 40000, ranked_ctx.end(),
                         [](const auto& a, const auto& b){ return a.first > b.first; });
        ranked_ctx.resize(40000);
    }
    FILE* out2 = fopen(argv[5], "wb");
    for (const auto& kv : ranked_ctx) {
        const auto& v = g_preds[kv.second];
        std::unordered_set<std::string> seen;
        std::string joined;
        int cnt = 0;
        for (const auto& it : v) {
            if (seen.insert(it.next).second) {
                if (cnt++) joined.push_back('\t');
                joined += it.next;
                if (cnt >= 8) break;
            }
        }
        if (cnt > 0) fprintf(out2, "%s|%s\n", kv.second.c_str(), joined.c_str());
    }
    fclose(out2);
    printf("Wrote %zu context prediction triggers\n", ranked_ctx.size());
    return 0;
}
'''
    with open(cpp_path, "w", encoding="utf-8") as f:
        f.write(cpp_code)

    import subprocess
    vcvars = r"C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat"
    bat_path = os.path.join(SCRATCH, "build_distill.bat")
    with open(bat_path, "w", encoding="ascii") as bf:
        bf.write(f'@call "{vcvars}" >nul 2>&1\r\n')
        bf.write(f'cl /nologo /EHsc /O2 /UTF-8 "{cpp_path}" /Fe:"{exe_path}" /Fo:"{cpp_path}.obj"\r\n')
    subprocess.run(["cmd", "/c", bat_path], check=True)
    gram_path = os.path.join(WANXIANG_DIR, "wanxiang-lts-zh-hans.gram")
    subprocess.run([exe_path, gram_path, char_rank_path, word_list_path, ngram_out, pred_out], check=True)

    # Load distilled N-grams (hash -> max score_q16)
    ngrams = {}
    with open(ngram_out, "r", encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\r\n")
            if "\t" not in line:
                continue
            s, val_s = line.split("\t", 1)
            val = int(val_s)
            # Quantize raw_val [0..262140] -> u16 by dividing by 4 (preserves 0.0004 log-prob precision!)
            q = max(1, min(65535, val // 4))
            h = fnv1a_64(s.encode("utf-8"))
            if h not in ngrams or q > ngrams[h]:
                ngrams[h] = q

    preds = {}
    with open(pred_out, "r", encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\r\n")
            if "|" not in line:
                continue
            ctx, vals = line.split("|", 1)
            preds[ctx] = vals
    print(f"Loaded {len(ngrams)} hashed N-grams and {len(preds)} context triggers")
    return ngrams, preds

def pack_xybin(cn_merged, en_list, emoji_hints, ngrams, preds):
    str_pool = bytearray()
    str_intern = {}

    def intern(s: str) -> tuple[int, int]:
        b = s.encode("utf-8")
        if len(b) > 255:
            # F19: Truncate strictly on a valid UTF-8 codepoint boundary (never mid-char!)
            cut = 255
            while cut > 0 and (b[cut] & 0xC0) == 0x80:
                cut -= 1
            b = b[:cut]
        res = str_intern.get(b)
        if res is not None:
            return res
        off = len(str_pool)
        str_pool.extend(b)
        res = (off, len(b))
        str_intern[b] = res
        return res

    # 1. Build cn_entries + py_index + init_index + tail_index
    cn_records = []  # (word_off, word_len, syl_cnt, freq_q16, py_hash, init_hash, tail_hash, raw_freq)
    for (word, full_py), freq in cn_merged.items():
        syls = full_py.split()
        syl_cnt = len(syls)
        if syl_cnt < 1 or syl_cnt > 16:
            continue
        woff, wlen = intern(word)
        fq = quantize_freq(freq)
        py_h = fnv1a_64(full_py.encode("ascii"))
        init_h = 0
        tail_h = 0
        if 2 <= syl_cnt <= 4:
            inits = "".join(syllable_initial(s) for s in syls)
            init_h = fnv1a_64(inits.encode("ascii"))
            tail = " ".join(syls[:-1]) + " " + syllable_initial(syls[-1])
            tail_h = fnv1a_64(tail.encode("ascii"))
        cn_records.append((woff, wlen, syl_cnt, fq, py_h, init_h, tail_h, freq))

    # Sort cn_records by descending freq so lower index = higher frequency
    cn_records.sort(key=lambda x: (-x[3], -x[7]))

    py_index = []
    init_index_cand = []
    tail_index_cand = []
    for idx, rec in enumerate(cn_records):
        _, _, syl_cnt, fq, py_h, init_h, tail_h, raw_f = rec
        py_index.append((py_h, fq, idx))
        if init_h != 0:
            init_index_cand.append((raw_f, init_h, fq, idx))
            tail_index_cand.append((raw_f, tail_h, fq, idx))

    # Keep top 85,000 high-frequency words for init_index & 100,000 for tail_index!
    init_index_cand.sort(key=lambda x: -x[0])
    init_index = [(h, fq, idx) for _, h, fq, idx in init_index_cand[:85000]]
    tail_index = [(h, fq, idx) for _, h, fq, idx in tail_index_cand[:100000]]

    py_index.sort(key=lambda x: (x[0], -x[1], x[2]))
    init_index.sort(key=lambda x: (x[0], -x[1], x[2]))
    tail_index.sort(key=lambda x: (x[0], -x[1], x[2]))

    # 2. Pack en_entries (already sorted by lower(word))
    en_packed = []
    for disp, freq, is_brand in en_list:
        woff, wlen = intern(disp)
        flags = 1 if is_brand else 0
        en_packed.append((woff, wlen, flags, quantize_freq(freq)))

    # 3. Pack emoji_index
    emoji_packed = []
    for kw, em in emoji_hints.items():
        woff, wlen = intern(em)
        assert woff < (1 << 24) and wlen < 256
        emoji_packed.append((fnv1a_64(kw.encode("utf-8")), (woff << 8) | wlen))
    emoji_packed.sort(key=lambda x: x[0])

    # 4. Pack pred_index
    pred_packed = []
    for ctx, vals in preds.items():
        woff, wlen = intern(vals)
        if woff < (1 << 24) and wlen < 256:
            pred_packed.append((fnv1a_64(ctx.encode("utf-8")), (woff << 8) | wlen))
    pred_packed.sort(key=lambda x: x[0])

    # 5. Pack ngram_table
    ngram_sorted = sorted(ngrams.items(), key=lambda x: x[0])

    # Serialize all sections with 4-byte alignment
    def pad4(buf: bytearray):
        while len(buf) % 4 != 0:
            buf.append(0)

    body = bytearray()
    descs = []

    # Sec 0: str_pool
    off0 = len(body)
    body.extend(str_pool)
    descs.append((off0, len(str_pool)))
    pad4(body)

    # Sec 1: cn_entries (8B)
    off1 = len(body)
    for woff, wlen, syl_cnt, fq, *_ in cn_records:
        body.extend(struct.pack("<IBBH", woff, wlen, syl_cnt, fq))
    descs.append((off1, len(cn_records)))

    # Sec 2: py_index (12B)
    off2 = len(body)
    for h, _, idx in py_index:
        body.extend(struct.pack("<QI", h, idx))
    descs.append((off2, len(py_index)))

    # Sec 3: init_index (12B)
    off3 = len(body)
    for h, _, idx in init_index:
        body.extend(struct.pack("<QI", h, idx))
    descs.append((off3, len(init_index)))

    # Sec 4: tail_index (12B)
    off4 = len(body)
    for h, _, idx in tail_index:
        body.extend(struct.pack("<QI", h, idx))
    descs.append((off4, len(tail_index)))

    # Sec 5: ngram_table (10B)
    off5 = len(body)
    for h, q in ngram_sorted:
        body.extend(struct.pack("<QH", h, q))
    descs.append((off5, len(ngram_sorted)))
    pad4(body)

    # Sec 6: en_entries (8B)
    off6 = len(body)
    for woff, wlen, flags, fq in en_packed:
        body.extend(struct.pack("<IBBH", woff, wlen, flags, fq))
    descs.append((off6, len(en_packed)))

    # Sec 7: emoji_index (12B)
    off7 = len(body)
    for h, packed in emoji_packed:
        body.extend(struct.pack("<QI", h, packed))
    descs.append((off7, len(emoji_packed)))

    # Sec 8: pred_index (12B)
    off8 = len(body)
    for h, packed in pred_packed:
        body.extend(struct.pack("<QI", h, packed))
    descs.append((off8, len(pred_packed)))

    # Sec 9: reserved
    descs.append((0, 0))

    header_size = 96
    hdr = bytearray(struct.pack("<4sIII", b"XYLM", 1, 0, 0))
    for off, cnt in descs:
        hdr.extend(struct.pack("<II", (off + header_size) if cnt > 0 else 0, cnt))
    assert len(hdr) == header_size

    os.makedirs(os.path.dirname(OUT_PATH), exist_ok=True)
    with open(OUT_PATH, "wb") as f:
        f.write(hdr)
        f.write(body)

    total_mb = (header_size + len(body)) / (1024 * 1024)
    print(f"\nWROTE {OUT_PATH}: {total_mb:.2f} MB ({header_size + len(body):,} bytes)")
    names = ["str_pool", "cn_entries", "py_index", "init_index", "tail_index", "ngram_table", "en_entries", "emoji_index", "pred_index", "reserved"]
    for i, (off, cnt) in enumerate(descs):
        print(f"  sec[{i}] {names[i]:<12s}: count={cnt:>8,d}  off={off + header_size if cnt else 0}")

def main():
    cn_merged = build_cn_lexicon()
    en_list = build_en_lexicon()
    emoji_hints = build_emoji_hints()
    ngrams, preds = extract_utility_ngrams_and_preds(cn_merged)
    pack_xybin(cn_merged, en_list, emoji_hints, ngrams, preds)

if __name__ == "__main__":
    main()
