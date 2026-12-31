use crate::builtin_engine::{convert_s2tw, decode_shuangpin, segment_quanpin, BuiltinEngine};
use crate::prefs::{CandidateItem, PrefRecord};
use crate::settings::{CustomPhraseEntry, InputSettings, XingYuSettings};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

pub const PERSONAL_BACKUP_VERSION: u32 = 1;
pub const MAX_PERSONAL_BACKUP_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalBackupV1 {
    pub backup_version: u32,
    pub exported_at_ms: i64,
    pub app_version: String,
    pub platform: String,
    pub settings: XingYuSettings,
    #[serde(default)]
    pub candidate_prefs: Vec<PrefRecord>,
    #[serde(default)]
    pub builtin_user_freq: BTreeMap<String, u32>,
    #[serde(default)]
    pub builtin_user_bigrams: BTreeMap<String, u32>,
    #[serde(default)]
    pub builtin_user_evolution: crate::evolution::UserEvolutionData,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalBackupImportReport {
    pub ok: bool,
    pub prefs_applied: usize,
    pub prefs_ignored: usize,
    pub freq_entries: usize,
    pub bigram_entries: usize,
    pub phrases_total: usize,
    pub settings_applied: bool,
    pub missing_extra_dicts: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SpecialOverlayMode {
    #[default]
    None,
    /// Commercial-grade Chinese Name Mode (`Ctrl+Shift+R` or `toggle_mode(6)`)
    Name {
        raw: String,
        page_no: usize,
        highlighted: usize,
    },
    /// `Shift+U` Radical & 5-Stroke Reverse Lookup Mode (`Shift+U` when idle or `toggle_mode(7)`)
    Radical {
        raw: String,
        page_no: usize,
        highlighted: usize,
        /// Uppercase ASCII letter when entered via a plain `Shift+<Letter>` hotkey (for anti-acronym
        /// passthrough like `UI`/`USB`/`U2`); `None` when entered via Ctrl/Alt/Fn or menu toggle.
        trigger_char: Option<char>,
    },
    /// Desktop `v`-mode: financial RMB uppercase numerals, safe math evaluator, date/time, Roman numerals
    VMagic {
        raw: String,
        page_no: usize,
        highlighted: usize,
    },
    /// Built-in Kaomoji picker (`Ctrl+Shift+E` / `toggle_mode(8)`)
    Kaomoji {
        raw: String,
        page_no: usize,
        highlighted: usize,
    },
}

impl SpecialOverlayMode {
    pub fn is_active(&self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn is_name(&self) -> bool {
        matches!(self, Self::Name { .. })
    }

    pub fn is_radical(&self) -> bool {
        matches!(self, Self::Radical { .. })
    }

    pub fn is_vmagic(&self) -> bool {
        matches!(self, Self::VMagic { .. })
    }

    pub fn is_kaomoji(&self) -> bool {
        matches!(self, Self::Kaomoji { .. })
    }

    pub fn raw(&self) -> &str {
        match self {
            Self::None => "",
            Self::Name { raw, .. }
            | Self::Radical { raw, .. }
            | Self::VMagic { raw, .. }
            | Self::Kaomoji { raw, .. } => raw.as_str(),
        }
    }
}

// =============================================================================
// 1. Shift+U Radical & 5-Stroke Lookup (backed by compact 8,500-char TSV)
// =============================================================================

const RADICAL_LOOKUP_TSV: &str = include_str!("../../../shared/dicts/xingyu_radical_lookup.tsv");

struct RadicalEntry {
    ch: &'static str,
    pinyin: &'static str,
    stroke: &'static str,
    radicals: Vec<&'static str>,
}

struct RadicalIndex {
    entries: Vec<RadicalEntry>,
    by_radical: HashMap<&'static str, Vec<usize>>,
    by_stroke: HashMap<&'static str, Vec<usize>>,
}

static RADICAL_INDEX: OnceLock<RadicalIndex> = OnceLock::new();

fn radical_index() -> &'static RadicalIndex {
    RADICAL_INDEX.get_or_init(|| {
        let mut entries = Vec::with_capacity(8600);
        let mut by_radical: HashMap<&'static str, Vec<usize>> = HashMap::with_capacity(18000);
        let mut by_stroke: HashMap<&'static str, Vec<usize>> = HashMap::with_capacity(7500);
        for line in RADICAL_LOOKUP_TSV.lines() {
            let mut parts = line.split('\t');
            let Some(ch) = parts.next().filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(pinyin) = parts.next() else {
                continue;
            };
            let stroke = parts.next().unwrap_or("");
            let rad_str = parts.next().unwrap_or("");
            let radicals: Vec<&'static str> =
                rad_str.split(',').filter(|s| !s.is_empty()).collect();
            let idx = entries.len();
            for &r in &radicals {
                by_radical.entry(r).or_default().push(idx);
            }
            if !stroke.is_empty() {
                by_stroke.entry(stroke).or_default().push(idx);
            }
            entries.push(RadicalEntry {
                ch,
                pinyin,
                stroke,
                radicals,
            });
        }
        RadicalIndex {
            entries,
            by_radical,
            by_stroke,
        }
    })
}

pub fn lookup_radical_candidates(
    raw_query: &str,
    is_traditional: bool,
    limit: usize,
) -> Vec<CandidateItem> {
    let q = raw_query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return vec![CandidateItem {
            text: "U".into(),
            comment: "英文直出".into(),
            kind: "radical".into(),
            is_pinned: false,
        }];
    }
    let idx = radical_index();
    let mut out: Vec<CandidateItem> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let push_entry = |entry_idx: usize, is_stroke: bool, out: &mut Vec<CandidateItem>, seen: &mut HashSet<String>| {
        if out.len() >= limit {
            return;
        }
        let e = &idx.entries[entry_idx];
        let text = if is_traditional {
            convert_s2tw(e.ch)
        } else {
            e.ch.to_string()
        };
        if seen.insert(text.clone()) {
            let comment = if is_stroke {
                format!("{}·笔画", e.pinyin)
            } else {
                e.pinyin.to_string()
            };
            out.push(CandidateItem {
                text,
                comment,
                kind: "radical".into(),
                is_pinned: false,
            });
        }
    };

    // Normalize optional 'd' (点) -> 'n' (捺/点) for 5-stroke lookup
    let is_stroke_query = q.bytes().all(|b| matches!(b, b'h' | b's' | b'p' | b'z' | b'n' | b'd'));
    let stroke_q: String = if is_stroke_query {
        q.bytes()
            .map(|b| if b == b'd' { 'n' } else { b as char })
            .collect()
    } else {
        String::new()
    };

    // 1. Exact radical match
    if let Some(list) = idx.by_radical.get(q.as_str()) {
        for &ei in list {
            push_entry(ei, false, &mut out, &mut seen);
        }
    }
    // 2. Exact 5-stroke match
    if is_stroke_query {
        if let Some(list) = idx.by_stroke.get(stroke_q.as_str()) {
            for &ei in list {
                push_entry(ei, true, &mut out, &mut seen);
            }
        }
    }
    // 3. Prefix radical matches (short decompositions first, then corpus frequency rank)
    if out.len() < limit && q.len() >= 2 {
        let mut prefix_hits: Vec<(usize, usize)> = Vec::new();
        for (ei, e) in idx.entries.iter().enumerate() {
            if let Some(min_len) = e
                .radicals
                .iter()
                .filter(|r| r.starts_with(q.as_str()) && **r != q.as_str())
                .map(|r| r.len())
                .min()
            {
                prefix_hits.push((min_len, ei));
            }
        }
        prefix_hits.sort_unstable();
        for (_, ei) in prefix_hits {
            push_entry(ei, false, &mut out, &mut seen);
            if out.len() >= limit {
                break;
            }
        }
    }
    // 4. Prefix 5-stroke matches
    if out.len() < limit && is_stroke_query && stroke_q.len() >= 2 {
        let mut stroke_hits: Vec<(usize, usize)> = Vec::new();
        for (ei, e) in idx.entries.iter().enumerate() {
            if !e.stroke.is_empty() && e.stroke.starts_with(&stroke_q) && e.stroke != stroke_q {
                stroke_hits.push((e.stroke.len(), ei));
            }
        }
        stroke_hits.sort_unstable();
        for (_, ei) in stroke_hits {
            push_entry(ei, true, &mut out, &mut seen);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

// =============================================================================
// 2. Class Sogou Chinese Name Mode (百家姓 + 复姓 + 高频人名用字, 全拼/双拼通用)
// =============================================================================

const COMPOUND_SURNAMES: &[(&str, &str, &str)] = &[
    ("ou", "yang", "欧阳"),
    ("si", "ma", "司马"),
    ("shang", "guan", "上官"),
    ("zhu", "ge", "诸葛"),
    ("duan", "mu", "端木"),
    ("xuan", "yuan", "轩辕"),
    ("mu", "rong", "慕容"),
    ("huang", "fu", "皇甫"),
    ("ling", "hu", "令狐"),
    ("gong", "sun", "公孙"),
    ("dong", "fang", "东方"),
    ("nan", "gong", "南宫"),
    ("xi", "men", "西门"),
    ("xia", "hou", "夏侯"),
    ("du", "gu", "独孤"),
    ("yu", "chi", "尉迟"),
    ("zhang", "sun", "长孙"),
    ("yu", "wen", "宇文"),
    ("tuo", "ba", "拓跋"),
    ("shen", "tu", "申屠"),
    ("bai", "li", "百里"),
    ("si", "tu", "司徒"),
    ("si", "kong", "司空"),
    ("tai", "shi", "太史"),
    ("hu", "yan", "呼延"),
    ("zhong", "li", "钟离"),
    ("zhong", "sun", "仲孙"),
    ("chun", "yu", "淳于"),
    ("chan", "yu", "单于"),
    ("he", "lian", "赫连"),
    ("tan", "tai", "澹台"),
    ("zong", "zheng", "宗政"),
    ("pu", "yang", "濮阳"),
    ("gong", "ye", "公冶"),
    ("tai", "shu", "太叔"),
    ("gong", "yang", "公羊"),
    ("wen", "ren", "闻人"),
    ("le", "zheng", "乐正"),
    ("qi", "diao", "漆雕"),
    ("wu", "ma", "巫马"),
    ("gong", "xi", "公西"),
    ("wei", "sheng", "微生"),
    ("na", "lan", "纳兰"),
    ("ai", "xin", "爱新"),
];

/// Single Chinese surnames ordered by real surname frequency (including multi-reading surnames like 单/解/查/曾/区/仇/任/繁/冼/宁/盖/朴/乐/缪).
const SINGLE_SURNAMES: &[(&str, &str)] = &[
    ("ai", "艾"), ("an", "安敖"), ("ao", "敖"),
    ("ba", "巴"), ("bai", "白柏"), ("ban", "班"), ("bao", "包鲍"), ("bei", "贝"), ("bi", "毕"),
    ("bian", "边卞"), ("bo", "薄柏"), ("bu", "卜布"),
    ("cai", "蔡"), ("cao", "曹"), ("cen", "岑"), ("cha", "查"), ("chai", "柴"), ("chang", "常昌"),
    ("chao", "晁巢"), ("che", "车"), ("chen", "陈"), ("cheng", "程成"), ("chi", "池迟"), ("chong", "种"),
    ("chu", "褚楚储"), ("cui", "崔"), ("cong", "丛"),
    ("dai", "戴"), ("dan", "单"), ("dang", "党"), ("deng", "邓"), ("di", "狄邸"), ("diao", "刁"),
    ("ding", "丁"), ("dong", "董"), ("dou", "窦"), ("du", "杜都"), ("duan", "段"),
    ("fan", "范樊方"), ("fang", "方房"), ("fei", "费"), ("feng", "冯封"), ("fu", "傅付符伏"),
    ("gai", "盖"), ("gan", "甘"), ("gao", "高"), ("ge", "葛盖戈"), ("geng", "耿"), ("gong", "龚宫巩公"),
    ("gou", "苟"), ("gu", "顾古谷"), ("guan", "关管官"), ("gui", "桂归"), ("guo", "郭"),
    ("han", "韩"), ("hao", "郝"), ("he", "何贺赫和"), ("hong", "洪"), ("hou", "侯"), ("hu", "胡"),
    ("hua", "华花"), ("huan", "桓"), ("huang", "黄"), ("huo", "霍"),
    ("ji", "季纪姬冀吉计嵇"), ("jia", "贾"), ("jian", "简"), ("jiang", "姜江蒋"), ("jiao", "焦"),
    ("jin", "金靳"), ("jing", "景井荆"), ("ju", "鞠居"),
    ("kan", "阚"), ("kang", "康"), ("ke", "柯"), ("kong", "孔"), ("kou", "寇"), ("kuang", "邝匡"),
    ("lai", "赖"), ("lan", "蓝兰"), ("lang", "郎"), ("lao", "劳"), ("le", "乐"), ("lei", "雷"),
    ("leng", "冷"), ("li", "李黎厉利栗郦"), ("lian", "连廉"), ("liang", "梁"), ("liao", "廖"),
    ("lin", "林蔺"), ("ling", "凌"), ("liu", "刘柳"), ("long", "龙"), ("lou", "娄楼"), ("lu", "卢陆鲁路吕"),
    ("luan", "栾"), ("luo", "罗骆"), ("lv", "吕"),
    ("ma", "马"), ("mai", "麦"), ("man", "满"), ("mao", "毛茅"), ("mei", "梅"), ("meng", "孟蒙"),
    ("mi", "米宓"), ("miao", "苗缪"), ("min", "闵"), ("ming", "明"), ("mo", "莫墨"), ("mou", "牟"), ("mu", "穆"),
    ("na", "那"), ("ni", "倪"), ("nie", "聂"), ("ning", "宁"), ("niu", "牛"), ("nong", "农"),
    ("ou", "欧区"),
    ("pan", "潘"), ("pang", "庞逄"), ("pei", "裴"), ("peng", "彭"), ("pi", "皮"), ("piao", "朴"),
    ("ping", "平"), ("po", "繁"), ("pu", "蒲浦朴"),
    ("qi", "齐戚祁"), ("qian", "钱"), ("qiang", "强"), ("qiao", "乔"), ("qin", "秦"), ("qiu", "邱仇裘丘"),
    ("qu", "屈曲瞿"), ("quan", "全权"), ("que", "阙"),
    ("ran", "冉"), ("rao", "饶"), ("ren", "任"), ("rong", "荣容戎"), ("ru", "茹"), ("ruan", "阮"), ("rui", "芮"),
    ("sang", "桑"), ("sha", "沙"), ("shan", "单山"), ("shang", "商尚"), ("shao", "邵"), ("she", "折佘"),
    ("shen", "沈申"), ("sheng", "盛"), ("shi", "石史施时师"), ("shu", "舒束"), ("shuai", "帅"),
    ("si", "司"), ("song", "宋"), ("su", "苏宿粟"), ("sui", "隋"), ("sun", "孙"), ("suo", "索"),
    ("tan", "谭谈覃"), ("tang", "唐汤"), ("tao", "陶"), ("teng", "滕"), ("tian", "田"), ("tong", "童佟"),
    ("tu", "涂屠"),
    ("wan", "万"), ("wang", "王汪"), ("wei", "魏韦卫危"), ("wen", "温文闻"), ("weng", "翁"),
    ("wu", "吴武伍巫邬"),
    ("xi", "席奚习"), ("xia", "夏"), ("xian", "冼鲜"), ("xiang", "向项"), ("xiao", "肖萧"),
    ("xie", "谢解"), ("xin", "辛"), ("xing", "邢"), ("xiong", "熊"), ("xu", "徐许"), ("xuan", "宣"),
    ("xue", "薛"), ("xun", "荀"),
    ("yan", "严颜闫燕阎晏"), ("yang", "杨"), ("yao", "姚幺"), ("ye", "叶"), ("yi", "易伊"),
    ("yin", "尹殷印"), ("ying", "应"), ("you", "游尤"), ("yu", "于余俞虞郁喻尉禹"), ("yuan", "袁元原"),
    ("yue", "岳乐"), ("yun", "云"),
    ("zang", "臧"), ("zeng", "曾"), ("zha", "查"), ("zhai", "翟"), ("zhan", "詹湛"), ("zhang", "张章"),
    ("zhao", "赵"), ("zhen", "甄"), ("zheng", "郑"), ("zhi", "支"), ("zhong", "钟仲"), ("zhou", "周"),
    ("zhu", "朱祝竺"), ("zhuang", "庄"), ("zhuo", "卓"), ("zong", "宗"), ("zou", "邹"), ("zu", "祖"), ("zuo", "左"),
];

/// High-frequency Chinese given-name characters per syllable (ordered by real naming frequency, excluding grammatical particles).
const GIVEN_NAME_CHARS: &[(&str, &str)] = &[
    ("a", "阿"), ("ai", "爱艾霭"), ("an", "安岸庵"), ("ang", "昂"), ("ao", "傲奥翱"),
    ("bai", "白柏百"), ("ban", "班"), ("bang", "邦"), ("bao", "宝保抱"), ("bei", "贝北蓓倍"),
    ("ben", "本"), ("bi", "碧璧必"), ("bian", "边"), ("biao", "彪标"), ("bin", "斌彬宾滨"),
    ("bing", "冰兵秉炳"), ("bo", "博波柏勃泊"), ("bu", "步"),
    ("cai", "才彩采"), ("can", "灿粲"), ("cang", "苍"), ("ce", "策"), ("cen", "岑"),
    ("chan", "婵禅"), ("chang", "昌畅长常"), ("chao", "超朝潮"), ("chen", "晨辰宸琛臣尘"),
    ("cheng", "成诚城程承澄"), ("chi", "驰池炽"), ("chong", "崇冲"), ("chu", "楚初储"),
    ("chuan", "川传"), ("chun", "春纯淳"), ("ci", "慈辞"), ("cong", "聪丛淙"), ("cui", "翠萃"), ("cun", "存"),
    ("da", "达大"), ("dai", "黛代"), ("dan", "丹淡"), ("dao", "道"), ("de", "德"),
    ("deng", "登"), ("di", "迪笛蒂"), ("dian", "典点"), ("ding", "鼎定丁"), ("dong", "东冬栋"),
    ("du", "度都"), ("duan", "端"), ("duo", "朵多"),
    ("en", "恩"), ("er", "尔儿"),
    ("fa", "发法"), ("fan", "凡帆繁范樊"), ("fang", "芳方访"), ("fei", "飞菲霏斐"),
    ("fen", "芬"), ("feng", "峰风枫丰凤锋"), ("fu", "福富复孚"),
    ("gang", "刚钢"), ("gao", "高"), ("ge", "歌格戈"), ("geng", "庚耕"), ("gong", "功恭"),
    ("gu", "谷古固"), ("guan", "冠观"), ("guang", "光广"), ("gui", "桂贵归"), ("guo", "国果"),
    ("hai", "海"), ("han", "涵翰函寒晗汉"), ("hang", "航"), ("hao", "浩豪昊皓灏好"),
    ("he", "和赫贺荷禾河"), ("heng", "恒衡亨"), ("hong", "鸿宏红弘洪虹"), ("hou", "厚"),
    ("hu", "虎琥"), ("hua", "华花桦"), ("huai", "怀淮"), ("huan", "欢焕环寰"), ("huang", "煌"),
    ("hui", "慧辉惠卉晖"), ("hun", "魂"), ("huo", "火豁"),
    ("ji", "吉继纪济基季霁"), ("jia", "佳嘉家加珈"), ("jian", "建健剑坚简鉴"), ("jiang", "江疆"),
    ("jiao", "娇姣"), ("jie", "杰洁捷婕界"), ("jin", "金锦津瑾进劲"), ("jing", "静晶景京婧敬精"),
    ("jiu", "久九"), ("ju", "菊举"), ("juan", "娟隽"), ("jue", "觉珏爵"), ("jun", "俊军君峻钧骏"),
    ("kai", "凯楷开恺"), ("kan", "侃"), ("kang", "康"), ("ke", "可科珂克柯"), ("kong", "空"),
    ("kuan", "宽"), ("kui", "魁奎"), ("kun", "坤昆琨"),
    ("lai", "来莱"), ("lan", "兰岚蓝澜"), ("lang", "朗浪"), ("le", "乐"), ("lei", "磊蕾雷"),
    ("li", "丽力立莉理黎励礼"), ("lian", "莲连"), ("liang", "亮良梁"), ("liao", "辽"),
    ("lin", "林琳霖临"), ("ling", "玲灵凌菱聆"), ("liu", "柳流"), ("long", "龙隆"),
    ("lu", "露璐路陆卢"), ("luan", "鸾"), ("lun", "伦"), ("luo", "洛罗"), ("lv", "律绿"),
    ("man", "曼漫满"), ("mao", "茂"), ("mei", "美梅玫媚"), ("meng", "梦萌孟蒙"),
    ("mi", "密觅"), ("mian", "绵"), ("miao", "妙淼苗"), ("min", "敏民旻"), ("ming", "明铭茗鸣"),
    ("mo", "墨默沫"), ("mu", "木沐慕牧"),
    ("na", "娜纳"), ("nan", "南楠男"), ("ni", "妮霓"), ("nian", "念年"), ("ning", "宁凝"),
    ("nuan", "暖"), ("nuo", "诺"),
    ("ou", "欧"),
    ("pan", "盼攀"), ("pei", "佩培沛"), ("peng", "鹏朋"), ("ping", "平萍评"), ("pu", "朴"),
    ("qi", "琪奇琦启祺齐麒棋"), ("qian", "倩谦千茜乾"), ("qiang", "强"), ("qiao", "乔巧翘"),
    ("qin", "琴钦勤沁"), ("qing", "青清晴庆卿倾"), ("qiong", "琼"), ("qiu", "秋丘"),
    ("qu", "曲"), ("quan", "全泉权"), ("qun", "群"),
    ("ran", "然冉燃"), ("ren", "仁"), ("rong", "荣蓉容融"), ("rou", "柔"), ("ru", "如茹儒"),
    ("rui", "瑞睿锐蕊"), ("run", "润"), ("ruo", "若"),
    ("sai", "赛"), ("san", "三"), ("sen", "森"), ("sha", "莎"), ("shan", "珊山善姗"),
    ("shang", "尚商"), ("shao", "少绍"), ("shen", "深申慎"), ("sheng", "胜生升盛圣"),
    ("shi", "诗时世实石硕"), ("shou", "守寿"), ("shu", "书舒淑树姝"), ("shuai", "帅"),
    ("shuang", "双爽"), ("shui", "水"), ("shun", "顺"), ("shuo", "硕烁"),
    ("si", "思斯丝"), ("song", "松颂"), ("su", "素苏"), ("sui", "穗"), ("sun", "孙"),
    ("tai", "泰太"), ("tan", "坦"), ("tang", "堂棠"), ("tao", "涛韬滔"), ("teng", "腾"),
    ("tian", "天甜添恬"), ("ting", "婷廷庭霆"), ("tong", "彤童桐同通"), ("tu", "图"), ("tuan", "团"),
    ("wan", "婉晚万琬"), ("wang", "望旺"), ("wei", "伟威薇维唯玮"), ("wen", "文雯闻温"),
    ("wu", "武吴舞"),
    ("xi", "希曦熙溪西茜夕"), ("xia", "霞夏"), ("xian", "贤仙宪"), ("xiang", "翔祥香湘"),
    ("xiao", "晓小潇笑"), ("xin", "欣心鑫馨新信"), ("xing", "星兴行"), ("xiong", "雄"),
    ("xiu", "秀修"), ("xu", "旭叙煦"), ("xuan", "轩萱璇玄宣"), ("xue", "雪学"), ("xun", "勋迅"),
    ("ya", "雅亚娅"), ("yan", "彦燕艳岩妍言炎"), ("yang", "阳洋扬杨"), ("yao", "瑶耀尧遥"),
    ("ye", "叶烨业"), ("yi", "一亦伊艺怡依逸奕义"), ("yin", "银音吟"), ("ying", "英颖莹盈影"),
    ("yong", "勇永咏"), ("you", "友优悠"), ("yu", "宇雨语羽玉钰煜瑜"), ("yuan", "远元源圆媛渊"),
    ("yue", "悦月越岳玥"), ("yun", "云韵芸允"),
    ("ze", "泽"), ("zeng", "增"), ("zhan", "展湛"), ("zhang", "章彰"), ("zhao", "昭照兆"),
    ("zhe", "哲喆"), ("zhen", "珍真振臻"), ("zheng", "正政征"), ("zhi", "志智致知治"),
    ("zhong", "忠中钟"), ("zhou", "舟洲"), ("zhu", "竹珠"), ("zhuan", "专"), ("zhuang", "壮"),
    ("zhuo", "卓灼"), ("zi", "子梓紫姿"), ("zong", "宗"), ("zu", "祖"), ("zun", "尊"), ("zuo", "佐"),
];

struct NameTables {
    surnames: HashMap<&'static str, Vec<&'static str>>,
    given: HashMap<&'static str, Vec<&'static str>>,
}

static NAME_TABLES: OnceLock<NameTables> = OnceLock::new();

fn name_tables() -> &'static NameTables {
    NAME_TABLES.get_or_init(|| {
        let mut surnames: HashMap<&'static str, Vec<&'static str>> = HashMap::with_capacity(260);
        for &(py, chars) in SINGLE_SURNAMES {
            let v = surnames.entry(py).or_default();
            for ch in chars.split_inclusive(|_| true) {
                if !ch.is_empty() && !v.contains(&ch) {
                    v.push(ch);
                }
            }
        }
        let mut given: HashMap<&'static str, Vec<&'static str>> = HashMap::with_capacity(320);
        for &(py, chars) in GIVEN_NAME_CHARS {
            let v = given.entry(py).or_default();
            for ch in chars.split_inclusive(|_| true) {
                if !ch.is_empty() && !v.contains(&ch) {
                    v.push(ch);
                }
            }
        }
        NameTables { surnames, given }
    })
}

fn given_chars_for_syllable(
    syl: &str,
    builtin: &BuiltinEngine,
    allow_initial_prefix: bool,
    max_chars: usize,
) -> Vec<String> {
    let tables = name_tables();
    let mut out: Vec<String> = Vec::new();
    if let Some(list) = tables.given.get(syl) {
        for &c in list.iter().take(max_chars) {
            out.push(c.to_string());
        }
    }
    if out.len() < max_chars {
        for c in builtin.top_single_chars_for_syllable(syl, max_chars * 2) {
            if !matches!(c.as_str(), "的" | "了" | "是" | "在" | "不" | "和" | "个" | "就" | "都" | "也")
                && !out.contains(&c)
            {
                out.push(c);
                if out.len() >= max_chars {
                    break;
                }
            }
        }
    }
    // Support trailing initial (e.g. Xiaohe `whhcy` -> `wang hao y` -> 宇/阳/洋/一)
    if out.is_empty() && allow_initial_prefix && (syl.len() == 1 || matches!(syl, "zh" | "ch" | "sh")) {
        for &(py, chars) in GIVEN_NAME_CHARS {
            if py.starts_with(syl) {
                if let Some(first) = chars.chars().next() {
                    let s = first.to_string();
                    if !out.contains(&s) {
                        out.push(s);
                        if out.len() >= max_chars {
                            break;
                        }
                    }
                }
            }
        }
    }
    out
}

/// Decodes `raw` in Chinese Name Mode (`Ctrl+Shift+R`) using either Quanpin or the active Shuangpin scheme.
pub fn decode_name_mode(
    raw: &str,
    inp: &InputSettings,
    builtin: &BuiltinEngine,
    is_traditional: bool,
    limit: usize,
) -> (String, Vec<CandidateItem>) {
    let lower = raw.to_ascii_lowercase();
    if lower.is_empty() {
        return ("〔人名模式〕 输入姓氏+名字".into(), Vec::new());
    }
    let is_shuangpin = inp.input_mode == "shuangpin";
    let (syllables, preedit) = if is_shuangpin {
        let (full, raw_pairs, _) =
            decode_shuangpin(&inp.shuangpin_scheme, &lower, inp.last_initial_enabled);
        let pre = if inp.full_pinyin_preedit && !full.is_empty() {
            format!("〔人名〕 {}  [{}]", raw_pairs.join("'"), full.join("'"))
        } else {
            format!("〔人名〕 {}", raw_pairs.join("'"))
        };
        (full, pre)
    } else {
        let syls = segment_quanpin(&lower);
        let pre = format!("〔人名〕 {}", syls.join(" "));
        (syls, pre)
    };

    let names = generate_ranked_names(&syllables, builtin, is_traditional, limit);
    let items = names
        .into_iter()
        .map(|text| CandidateItem {
            text,
            comment: String::new(),
            kind: "name_mode".into(),
            is_pinned: false,
        })
        .collect();
    (preedit, items)
}

pub fn generate_ranked_names(
    syllables: &[String],
    builtin: &BuiltinEngine,
    is_traditional: bool,
    limit: usize,
) -> Vec<String> {
    if syllables.is_empty() {
        return Vec::new();
    }
    let tables = name_tables();
    let mut scored: Vec<(u64, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_name = |raw_name: String, score: u64| {
        let name = if is_traditional {
            convert_s2tw(&raw_name)
        } else {
            raw_name
        };
        let freq_boost = builtin.user_freq_for(&name) as u64 * 50_000;
        if seen.insert(name.clone()) {
            scored.push((score.saturating_add(freq_boost), name));
        }
    };

    let n = syllables.len();
    // 1. Compound surname matches (2, 3, or 4 syllables)
    if n >= 2 {
        let s0 = syllables[0].as_str();
        let s1 = syllables[1].as_str();
        for (ci, &(p0, p1, sur)) in COMPOUND_SURNAMES.iter().enumerate() {
            if p0 == s0 && p1 == s1 {
                let sur_score = 900_000u64.saturating_sub(ci as u64 * 2_000);
                if n == 2 {
                    push_name(sur.to_string(), sur_score);
                } else if n == 3 {
                    let g1 = given_chars_for_syllable(&syllables[2], builtin, true, 6);
                    for (i1, c1) in g1.iter().enumerate() {
                        push_name(format!("{sur}{c1}"), sur_score.saturating_sub(i1 as u64 * 3_000));
                    }
                } else if n == 4 {
                    let g1 = given_chars_for_syllable(&syllables[2], builtin, false, 4);
                    let g2 = given_chars_for_syllable(&syllables[3], builtin, true, 4);
                    for (i1, c1) in g1.iter().enumerate() {
                        for (i2, c2) in g2.iter().enumerate() {
                            push_name(
                                format!("{sur}{c1}{c2}"),
                                sur_score.saturating_sub((i1 * 4 + i2) as u64 * 2_000),
                            );
                        }
                    }
                }
            }
        }
    }

    // 2. Single surname matches (1, 2, or 3 syllables)
    let sur_list: Vec<String> = if let Some(surs) = tables.surnames.get(syllables[0].as_str()) {
        surs.iter().take(4).map(|s| (*s).to_string()).collect()
    } else if n == 1 && (syllables[0].len() == 1 || matches!(syllables[0].as_str(), "zh" | "ch" | "sh")) {
        // Single-initial prefix surnames
        SINGLE_SURNAMES
            .iter()
            .filter(|(py, _)| py.starts_with(syllables[0].as_str()))
            .filter_map(|(_, chs)| chs.chars().next().map(|c| c.to_string()))
            .take(6)
            .collect()
    } else {
        given_chars_for_syllable(&syllables[0], builtin, false, 2)
    };

    match n {
        1 => {
            for (si, sur) in sur_list.iter().enumerate() {
                push_name(sur.clone(), 800_000u64.saturating_sub(si as u64 * 10_000));
            }
        }
        2 => {
            let g1 = given_chars_for_syllable(&syllables[1], builtin, true, 8);
            for (si, sur) in sur_list.iter().take(3).enumerate() {
                for (i1, c1) in g1.iter().enumerate() {
                    let score = 850_000u64
                        .saturating_sub(si as u64 * 45_000)
                        .saturating_sub(i1 as u64 * 8_000);
                    push_name(format!("{sur}{c1}"), score);
                }
            }
        }
        3 => {
            let g1 = given_chars_for_syllable(&syllables[1], builtin, false, 5);
            let g2 = given_chars_for_syllable(&syllables[2], builtin, true, 5);
            for (si, sur) in sur_list.iter().take(3).enumerate() {
                for (i1, c1) in g1.iter().enumerate() {
                    for (i2, c2) in g2.iter().enumerate() {
                        let score = 860_000u64
                            .saturating_sub(si as u64 * 50_000)
                            .saturating_sub(i1 as u64 * 12_000)
                            .saturating_sub(i2 as u64 * 6_000);
                        push_name(format!("{sur}{c1}{c2}"), score);
                    }
                }
            }
        }
        _ => {}
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(limit).map(|(_, s)| s).collect()
}

pub fn is_common_surname_syllable(syl: &str) -> bool {
    name_tables().surnames.contains_key(syl)
}

pub fn is_compound_surname_pair(s0: &str, s1: &str) -> bool {
    COMPOUND_SURNAMES
        .iter()
        .any(|&(p0, p1, _)| p0 == s0 && p1 == s1)
}

/// Helper: Merge custom phrase lists deduplicating by canonical trimmed phrase key while preserving order.
pub fn merge_custom_phrases(
    existing: &mut Vec<CustomPhraseEntry>,
    incoming: &[CustomPhraseEntry],
) {
    let mut seen: HashSet<String> = existing
        .iter()
        .map(crate::e2ee_sync::phrase_tombstone_key)
        .collect();
    for p in incoming {
        if !p.abbr.trim().is_empty()
            && !p.text.trim().is_empty()
            && seen.insert(crate::e2ee_sync::phrase_tombstone_key(p))
        {
            existing.push(p.clone());
        }
    }
}

// =============================================================================
// 3. Desktop v-Mode (Financial RMB Uppercase, Math Calculator, Date/Time, Roman)
// =============================================================================

fn num_to_cn_group(mut n: u64, upper: bool) -> String {
    let digs: &[char] = if upper {
        &['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖']
    } else {
        &['零', '一', '二', '三', '四', '五', '六', '七', '八', '九']
    };
    let units: &[char] = if upper {
        &['\0', '拾', '佰', '仟']
    } else {
        &['\0', '十', '百', '千']
    };
    let mut parts = [0u64; 4];
    for p in parts.iter_mut().rev() {
        *p = n % 10;
        n /= 10;
    }
    let mut out = String::new();
    let mut need_zero = false;
    for (idx, &d) in parts.iter().enumerate() {
        let u = units[3 - idx];
        if d == 0 {
            if !out.is_empty() {
                need_zero = true;
            }
        } else {
            if need_zero {
                out.push(digs[0]);
                need_zero = false;
            }
            if !upper && d == 1 && u == '十' && out.is_empty() {
                out.push('十');
            } else {
                out.push(digs[d as usize]);
                if u != '\0' {
                    out.push(u);
                }
            }
        }
    }
    out
}

pub fn integer_to_chinese(n: u64, upper: bool) -> String {
    if n == 0 {
        return "零".to_string();
    }
    let sections = [
        (1_0000_0000_0000u64, "兆"),
        (1_0000_0000u64, "亿"),
        (1_0000u64, "万"),
        (1u64, ""),
    ];
    let mut rem = n;
    let mut out = String::new();
    let mut need_zero = false;
    for &(div, label) in &sections {
        let g = rem / div;
        rem %= div;
        if g == 0 {
            if !out.is_empty() {
                need_zero = true;
            }
            continue;
        }
        if !out.is_empty() && (need_zero || g < 1000) {
            out.push('零');
        }
        out.push_str(&num_to_cn_group(g, upper));
        out.push_str(label);
        need_zero = false;
    }
    out
}

pub fn format_rmb_uppercase(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let (int_s, frac_s) = match s.split_once('.') {
        Some((a, b)) => {
            if b.contains('.') || b.len() > 2 {
                return None;
            }
            (a, b)
        }
        None => (s, ""),
    };
    if int_s.is_empty() || int_s.len() > 14 {
        return None;
    }
    let int_val: u64 = int_s.parse().ok()?;
    let digs = ['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖'];
    let mut out = format!("{}元", integer_to_chinese(int_val, true));
    let jiao = frac_s.as_bytes().first().map(|&b| (b - b'0') as usize).unwrap_or(0);
    let fen = frac_s.as_bytes().get(1).map(|&b| (b - b'0') as usize).unwrap_or(0);
    if jiao == 0 && fen == 0 {
        out.push('整');
    } else {
        if jiao > 0 {
            out.push(digs[jiao]);
            out.push('角');
        } else if int_val > 0 {
            out.push('零');
        }
        if fen > 0 {
            out.push(digs[fen]);
            out.push('分');
        }
    }
    Some(out)
}

fn eval_simple_math(expr: &str) -> Option<f64> {
    // Safe zero-dependency recursive-descent arithmetic evaluator (+ - * / % ^ parentheses)
    let bytes: Vec<u8> = expr.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() || bytes.len() > 64 {
        return None;
    }
    if !bytes
        .iter()
        .any(|b| matches!(b, b'+' | b'-' | b'*' | b'/' | b'%' | b'^'))
    {
        return None;
    }
    struct Parser<'a> {
        b: &'a [u8],
        pos: usize,
        depth: usize,
    }
    impl<'a> Parser<'a> {
        fn parse_expr(&mut self) -> Option<f64> {
            let mut v = self.parse_term()?;
            while self.pos < self.b.len() {
                match self.b[self.pos] {
                    b'+' => {
                        self.pos += 1;
                        v += self.parse_term()?;
                    }
                    b'-' => {
                        self.pos += 1;
                        v -= self.parse_term()?;
                    }
                    _ => break,
                }
            }
            Some(v)
        }
        fn parse_term(&mut self) -> Option<f64> {
            let mut v = self.parse_power()?;
            while self.pos < self.b.len() {
                match self.b[self.pos] {
                    b'*' => {
                        self.pos += 1;
                        v *= self.parse_power()?;
                    }
                    b'/' => {
                        self.pos += 1;
                        let r = self.parse_power()?;
                        if r.abs() < 1e-12 {
                            return None;
                        }
                        v /= r;
                    }
                    b'%' => {
                        self.pos += 1;
                        let r = self.parse_power()?;
                        if r.abs() < 1e-12 {
                            return None;
                        }
                        v %= r;
                    }
                    _ => break,
                }
            }
            Some(v)
        }
        fn parse_power(&mut self) -> Option<f64> {
            let base = self.parse_unary()?;
            if self.pos < self.b.len() && self.b[self.pos] == b'^' {
                self.pos += 1;
                let exp = self.parse_power()?;
                if exp.abs() > 100.0 {
                    return None;
                }
                return Some(base.powf(exp));
            }
            Some(base)
        }
        fn parse_unary(&mut self) -> Option<f64> {
            if self.depth > 16 || self.pos >= self.b.len() {
                return None;
            }
            if self.b[self.pos] == b'-' {
                self.pos += 1;
                return Some(-self.parse_unary()?);
            }
            if self.b[self.pos] == b'+' {
                self.pos += 1;
                return self.parse_unary();
            }
            if self.b[self.pos] == b'(' {
                self.pos += 1;
                self.depth += 1;
                let v = self.parse_expr()?;
                self.depth -= 1;
                if self.pos >= self.b.len() || self.b[self.pos] != b')' {
                    return None;
                }
                self.pos += 1;
                return Some(v);
            }
            let start = self.pos;
            let mut dots = 0usize;
            while self.pos < self.b.len()
                && (self.b[self.pos].is_ascii_digit() || self.b[self.pos] == b'.')
            {
                if self.b[self.pos] == b'.' {
                    dots += 1;
                }
                self.pos += 1;
            }
            if self.pos == start || dots > 1 {
                return None;
            }
            std::str::from_utf8(&self.b[start..self.pos]).ok()?.parse::<f64>().ok()
        }
    }
    let mut p = Parser { b: &bytes, pos: 0, depth: 0 };
    let val = p.parse_expr()?;
    if p.pos != bytes.len() || !val.is_finite() {
        return None;
    }
    Some(val)
}

fn to_roman(mut n: u64) -> Option<String> {
    if n == 0 || n > 3999 {
        return None;
    }
    let tbl = [
        (1000, "M"), (900, "CM"), (500, "D"), (400, "CD"),
        (100, "C"), (90, "XC"), (50, "L"), (40, "XL"),
        (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I"),
    ];
    let mut out = String::new();
    for &(v, sym) in &tbl {
        while n >= v {
            out.push_str(sym);
            n -= v;
        }
    }
    Some(out)
}

pub fn generate_vmagic_candidates(raw: &str) -> Vec<CandidateItem> {
    let mut out: Vec<CandidateItem> = Vec::new();
    let mut push = |text: String, comment: &str| {
        if !text.is_empty() && !out.iter().any(|c| c.text == text) {
            out.push(CandidateItem {
                text,
                comment: comment.to_string(),
                kind: "vmagic".to_string(),
                is_pinned: false,
            });
        }
    };
    let s = raw.trim();
    let now = chrono::Local::now();
    if s.is_empty() || matches!(s.to_ascii_lowercase().as_str(), "d" | "date" | "rq" | "sj" | "t" | "time") {
        push(now.format("%Y年%m月%d日").to_string(), "日期");
        push(now.format("%Y-%m-%d").to_string(), "ISO");
        push(now.format("%H:%M:%S").to_string(), "时间");
        push(now.format("%Y-%m-%d %H:%M").to_string(), "日期时间");
        push(now.format("%Y/%m/%d").to_string(), "斜杠");
        push(now.timestamp().to_string(), "时间戳");
        return out;
    }
    // Arithmetic expression (e.g. `123*45`, `(100+25)/5`)
    if let Some(val) = eval_simple_math(s) {
        let formatted = if (val - val.round()).abs() < 1e-9 && val.abs() < 1e15 {
            format!("{}", val.round() as i64)
        } else {
            let tmp = format!("{:.6}", val);
            tmp.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        push(formatted.clone(), "计算结果");
        push(format!("{s}={formatted}"), "完整算式");
    }
    // Financial RMB uppercase & standard Chinese numerals (e.g. `320`, `1234.56`)
    if let Some(rmb) = format_rmb_uppercase(s) {
        push(rmb, "人民币大写");
    }
    if let Ok(iv) = s.parse::<u64>() {
        if iv <= 9_999_999_999_999 {
            push(integer_to_chinese(iv, false), "中文小写");
            push(integer_to_chinese(iv, true), "中文大写");
        }
        if let Some(rom) = to_roman(iv) {
            push(rom, "罗马数字");
        }
    }
    // Date format `2026.12.30`
    let dot_parts: Vec<&str> = s.split('.').collect();
    if dot_parts.len() == 3
        && dot_parts[0].len() == 4
        && dot_parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        if let (Ok(y), Ok(m), Ok(d)) = (
            dot_parts[0].parse::<u32>(),
            dot_parts[1].parse::<u32>(),
            dot_parts[2].parse::<u32>(),
        ) {
            if (1..=12).contains(&m) && (1..=31).contains(&d) {
                push(format!("{y}年{m}月{d}日"), "中文日期");
                push(format!("{y:04}-{m:02}-{d:02}"), "ISO日期");
                push(format!("{y:04}/{m:02}/{d:02}"), "斜杠日期");
            }
        }
    }
    drop(push);
    if out.is_empty() {
        out.push(CandidateItem {
            text: format!("v{s}"),
            comment: "原码".to_string(),
            kind: "vmagic".to_string(),
            is_pinned: false,
        });
    }
    out
}

// =============================================================================
// 4. Built-in Kaomoji Picker (`Ctrl+Shift+E` works on both Desktop & BuiltinEngine)
// =============================================================================

const BUILTIN_KAOMOJI: &[(&str, &str, &str)] = &[
    ("(・ω・)", "卖萌", "maimeng meng cute cat"),
    ("(｡•̀ᴗ-)✧", "wink", "wink zhayang"),
    ("(◍•ᴗ•◍)", "开心", "kaixin happy joy smile"),
    ("(≧▽≦)", "大笑", "daxiao laugh haha lol"),
    ("(ノへ￣、)", "委屈", "weiqu sad aggrieved"),
    ("(╯°□°）╯︵ ┻━┻", "掀桌", "xianzhuo table flip angry"),
    ("┬─┬ノ( º _ ºノ)", "放好", "fanghao table calm"),
    ("¯\\_(ツ)_/¯", "摊手", "tanshou shrug dunno"),
    ("(๑•̀ㅂ•́)و✧", "加油", "jiayou fight go ok"),
    ("(つд⊂)", "捂眼", "wuyan shy hide"),
    ("(￣▽￣)ノ", "打招呼", "dazhaohu hi hello bye"),
    ("(⊙_⊙)?", "疑惑", "yihuo what huh question"),
    ("(´・ω・`)", "无辜", "wugu innocent"),
    ("(*^▽^*)", "微笑", "weixiao smile happy"),
    ("(T_T)", "流泪", "liulei cry ku tears"),
    ("(>_<)", "捂脸", "wulian sorry oops"),
    ("(￣^￣)ゞ", "敬礼", "jingli salute yes sir"),
    ("(づ｡◕‿‿◕｡)づ", "抱抱", "baobao hug love"),
    ("(｀・ω・´)", "认真", "renzhen serious"),
    ("(´∀｀*)", "害羞", "haixiu shy blush"),
    ("o(*￣︶￣*)o", "得意", "deyi proud smug"),
    ("ヽ(✿ﾟ▽ﾟ)ノ", "撒花", "sahua yay celebrate"),
    ("Σ( ° △ °|||)", "震惊", "zhenjing shock omg"),
    ("(¬_¬)", "无语", "wuyu speechless meh"),
    ("(๑´ڡ`๑)", "馋", "chan yummy eat food"),
    ("(｡･ω･｡)ﾉ♡", "比心", "bixin love heart"),
    ("(￣o￣) . z Z", "睡觉", "shuijiao sleep zzz tired"),
];

pub fn generate_kaomoji_candidates(raw: &str) -> Vec<CandidateItem> {
    let q = raw.trim().to_ascii_lowercase();
    BUILTIN_KAOMOJI
        .iter()
        .filter(|(_, tag, aliases)| q.is_empty() || tag.contains(q.as_str()) || aliases.contains(q.as_str()))
        .map(|&(k, tag, _)| CandidateItem {
            text: k.to_string(),
            comment: tag.to_string(),
            kind: "kaomoji".to_string(),
            is_pinned: false,
        })
        .collect()
}
