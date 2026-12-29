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
    /// Class Sogou Chinese Name Mode (`Ctrl+Shift+R` or `toggle_mode(6)`)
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

    pub fn raw(&self) -> &str {
        match self {
            Self::None => "",
            Self::Name { raw, .. } | Self::Radical { raw, .. } => raw.as_str(),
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

/// Helper: Merge custom phrase lists deduplicating by `(abbr, text)` while preserving order.
pub fn merge_custom_phrases(
    existing: &mut Vec<CustomPhraseEntry>,
    incoming: &[CustomPhraseEntry],
) {
    let mut seen: HashSet<(String, String)> = existing
        .iter()
        .map(|p| (p.abbr.clone(), p.text.clone()))
        .collect();
    for p in incoming {
        if !p.abbr.trim().is_empty()
            && !p.text.trim().is_empty()
            && seen.insert((p.abbr.clone(), p.text.clone()))
        {
            existing.push(p.clone());
        }
    }
}
