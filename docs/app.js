/* XingYu IME Website Script — Redesigned from scratch
   Copyright (c) 2026 Wanyan Su · Apache-2.0 */

const REPO = 'swy2018/XingYuIME';
const RELEASES_API = `https://api.github.com/repos/${REPO}/releases/latest`;
const RELEASES_PAGE = `https://github.com/${REPO}/releases`;
const $ = (sel) => document.querySelector(sel);

const LANGS = ['zh', 'en', 'ja'];
const LANG_ATTR = { zh: 'zh-CN', en: 'en', ja: 'ja' };
const LANG_BTN = { zh: '中 / EN / 日', en: 'EN / 日 / 中', ja: '日 / 中 / EN' };

const THEMES = ['auto', 'light', 'dark'];
const THEME_LABEL = {
  auto: ['自动', 'Auto', '自動'],
  light: ['浅色', 'Light', 'ライト'],
  dark: ['深色', 'Dark', 'ダーク'],
};

const SEAM_SAMPLES = {
  mixed: {
    keys: ['M', 'a', 'c', 'h', 'e', 'i', 'P', 'a', 'd'],
    scheme: [
      '中英混排模式 · 自动保留品牌大小写，纯离线 INT8 神经重排首选直出。',
      'Mixed CN+EN · automatic brand casing with offline INT8 neural reranking.',
      '中英混在モード · ブランド大文字小文字を自動保持しオフライン変換。',
    ],
    prefix: ['本次评审采购了 ', 'Purchased for the review: ', 'レビュー用に調達したのは '],
    highlight: 'Mac和iPad',
    cands: ['Mac和iPad', 'Mac合iPad', 'Mac和', 'Mac', 'iPad'],
    foot: [
      '中英混排实测 Top-1 88.54% vs 某市占率最高输入法 63.95%（+24.59%）',
      'Mixed CN+EN Top-1: 88.54% vs 63.95% (+24.59%)',
      '中英混在 Top-1：88.54% vs 63.95%（+24.59%）',
    ],
  },
  trailing: {
    keys: ['w', 'o', 'm', 'k', 't'],
    scheme: [
      '小鹤双拼 · 末字仅打首字母也能直接补全整句，全拼与八套双拼通用。',
      'Xiaohe Shuangpin · trailing-initial completion works across Quanpin & 8 Shuangpin schemes.',
      '小鶴双拼 · 末尾子音のみでも文全体を補完（全拼・8種双拼共通）。',
    ],
    prefix: ['好的，', 'Sure, ', '了解、'],
    highlight: '我明天',
    cands: ['我明天', '我命题', '我名头', '我们', '我名'],
    foot: [
      '缩略/尾声母实测 Top-1 95.83% vs 某市占率最高输入法 86.33%（+9.50%）',
      'Trailing-initial Top-1: 95.83% vs 86.33% (+9.50%)',
      '末尾子音略語 Top-1：95.83% vs 86.33%（+9.50%）',
    ],
  },
  numeral: {
    keys: ['s', 'j', 'b', 'd', 'e', 'r', 'u', 'i'],
    scheme: [
      '小鹤双拼 · 中文数词与量词精准直出，无需逐字拼凑。',
      'Shuangpin · crisp Chinese numeral & quantifier decoding without word-by-word selection.',
      '双拼 · 漢数字や数量詞を一発で正確に変換。',
    ],
    prefix: ['本次共交付 ', 'Total items delivered: ', '今回の納品数は '],
    highlight: '三百二十',
    cands: ['三百二十', '三百二', '三百', '散百', '三'],
    foot: [
      '中文数词实测 Top-1 98.84% vs 某市占率最高输入法 65.28%（+33.56%）',
      'Chinese numerals Top-1: 98.84% vs 65.28% (+33.56%)',
      '漢数字 Top-1：98.84% vs 65.28%（+33.56%）',
    ],
  },
  japanese: {
    keys: ['h', 'o', 's', 'h', 'i', 'n', 'o', 'e', 'r', 'i', 'k', 'a'],
    scheme: [
      'Ctrl+Shift+J 专业日语 · 复合罗马音智能分词，支持 F6–F10 假名与全半角转换。',
      'Ctrl+Shift+J Pro Japanese · compound Romaji segmentation with F6–F10 kana/width switching.',
      'Ctrl+Shift+J 日本語モード · 複合ローマ字変換と F6〜F10 文字種切替に対応。',
    ],
    prefix: ['宛先：', 'Recipient: ', '宛先：'],
    highlight: '星野絵里香',
    cands: ['星野絵里香', 'ほしのえりか', 'ホシノエリカ', 'ﾎｼﾉｴﾘｶ', 'hoshinoerika'],
    foot: [
      '简 / 台繁 / 英文 / 专业日语 / 欧洲变音字母一套核心无缝切换',
      'CN Simplified / TW Traditional / EN / Pro JP / European diacritics in one core',
      '簡体・台湾正体・英語・日本語・欧州アクセント文字を単一コアで切替',
    ],
  },
};

/* Verified zero-3-gram-leakage paired dataset (paired_evo_v12x_zeroleak_r4.json, n=9,350) */
const BENCH_TABLE_ROWS = [
  { name: ['全部 9,350 条汇总', 'Overall (9,350 paired)', '全体 9,350 件合計'], n: '9,350', xy: '78.28%', base: '70.96%', delta: '+7.32%', pos: true, cacc: '90.32% vs 86.63%' },
  { name: ['网址直通 (URL)', 'URLs', 'URL 直通'], n: '149', xy: '100.00%', base: '77.18%', delta: '+22.82%', pos: true, cacc: '100.00% vs 93.25%' },
  { name: ['中文数词与量词', 'Chinese Numerals', '漢数字・数量詞'], n: '432', xy: '98.84%', base: '65.28%', delta: '+33.56%', pos: true, cacc: '99.28% vs 84.53%' },
  { name: ['邮箱识别', 'Email Addresses', 'メールアドレス'], n: '160', xy: '98.75%', base: '47.50%', delta: '+51.25%', pos: true, cacc: '99.32% vs 84.44%' },
  { name: ['缩略与尾声母', 'Trailing Initials', '略語・末尾子音'], n: '600', xy: '95.83%', base: '86.33%', delta: '+9.50%', pos: true, cacc: '96.25% vs 92.60%' },
  { name: ['高频常用词组', 'Common Lexicon', '高頻度一般語彙'], n: '3,348', xy: '94.59%', base: '87.28%', delta: '+7.31%', pos: true, cacc: '95.93% vs 90.29%' },
  { name: ['中英混排与品牌', 'Mixed CN + EN', '中英混在・ブランド'], n: '602', xy: '88.54%', base: '63.95%', delta: '+24.59%', pos: true, cacc: '97.72% vs 89.12%' },
  { name: ['标点与符号混输', 'Punctuation & Symbols', '句読点・記号'], n: '482', xy: '78.01%', base: '77.18%', delta: '+0.83%', pos: true, cacc: '95.98% vs 96.24%' },
  { name: ['技术字面量', 'Tech Literals', '技術リテラル'], n: '39', xy: '76.92%', base: '20.51%', delta: '+56.41%', pos: true, cacc: '90.13% vs 68.85%' },
  { name: ['日常口语短句', 'Casual Chat (Short)', '口語短文'], n: '1,679', xy: '65.40%', base: '66.23%', delta: '-0.83%', pos: false, cacc: '79.24% vs 79.52%' },
  { name: ['日常口语中句', 'Casual Chat (Medium)', '口語中文'], n: '805', xy: '51.55%', base: '51.80%', delta: '-0.25%', pos: false, cacc: '86.87% vs 87.24%' },
  { name: ['专名实体（基础离线包）', 'Proper Entities (Base)', '固有名詞（基礎辞書）'], n: '485', xy: '45.36%', base: '51.55%', delta: '-6.19%', pos: false, cacc: '63.98% vs 66.93%' },
  { name: ['日常口语长句', 'Casual Chat (Long)', '口語長文'], n: '569', xy: '30.05%', base: '31.28%', delta: '-1.23%', pos: false, cacc: '86.55% vs 86.58%' },
];

const TABLE_COL_LABELS = [
  ['样本数', '星语 Top-1', '基线 Top-1', '差值', '逐字准确率'],
  ['Samples', 'XingYu Top-1', 'Baseline Top-1', 'Delta', 'CharAcc'],
  ['件数', '星語 Top-1', '基準 Top-1', '差分', '文字精度'],
];

const SKINS = [
  { id: 'porcelain_slate_light', name: ['青瓷浅蓝', 'Porcelain Blue', '青磁ブルー'], tagline: ['品牌蓝白 · 竖条强调', 'Brand blue & white', 'ブランド青白'], bg: '#F8FBFF', border: '#C9D9F2', text: '#162235', label: '#5B6E8C', hBg: '#E6F0FF', hText: '#0F3D8A', accent: '#1C4ED8', radius: 10, dark: false },
  { id: 'cloud_mist_light', name: ['雾霭纯白', 'Cloud Mist', 'クラウドホワイト'], tagline: ['净白清爽 · 柔和胶囊', 'Crisp white pill', '純白ピル'], bg: '#FFFFFF', border: '#E2E8F0', text: '#111827', label: '#64748B', hBg: '#F1F5F9', hText: '#0F172A', accent: '#0369A1', radius: 11, dark: false },
  { id: 'minimal_line', name: ['极简素线', 'Minimal Line', 'ミニマルライン'], tagline: ['无重框 · 下划线高亮', 'Clean underline', '極簡下線'], bg: '#FCFCFD', border: '#E5E7EB', text: '#1F2937', label: '#6B7280', hBg: '#F3F4F6', hText: '#111827', accent: '#111827', radius: 6, dark: false },
  { id: 'classic_block', name: ['经典方正', 'Classic Block', 'クラシック'], tagline: ['传统精悍 · 反色方块', 'Solid inverse block', '反転ブロック'], bg: '#FFFFFF', border: '#B8C4D4', text: '#1E293B', label: '#475569', hBg: '#1D4ED8', hText: '#FFFFFF', accent: '#1D4ED8', radius: 4, dark: false },
  { id: 'matcha_forest', name: ['竹影森绿', 'Matcha Forest', '竹影グリーン'], tagline: ['暖白宣底 · 墨绿竖条', 'Warm paper & forest', '森林グリーン'], bg: '#F7FBF7', border: '#C5DEC7', text: '#1B3B2B', label: '#4F7560', hBg: '#DFF0E4', hText: '#11422A', accent: '#15803D', radius: 10, dark: false },
  { id: 'retro_ink_paper', name: ['宣纸朱印', 'Ink Paper', '和紙朱印'], tagline: ['温润古纸 · 朱红描边', 'Ivory & vermilion', '和紙・朱印'], bg: '#FAF5EA', border: '#D9C7A7', text: '#261F19', label: '#786652', hBg: '#F5E8D5', hText: '#8F2618', accent: '#B83B2A', radius: 6, dark: false },
  { id: 'sakura_blossom', name: ['樱落粉黛', 'Sakura Blossom', '桜ブロッサム'], tagline: ['樱粉柔光 · 实心胶囊', 'Soft sakura pill', '桜ピンク'], bg: '#FFF5F9', border: '#F5C6D8', text: '#3F1F2D', label: '#9B627A', hBg: '#BE185D', hText: '#FFFFFF', accent: '#BE185D', radius: 13, dark: false },
  { id: 'sunset_amber', name: ['落日琥珀', 'Sunset Amber', '夕陽アンバー'], tagline: ['暖杏底色 · 焦糖琥珀', 'Warm apricot amber', '暖杏アンバー'], bg: '#FFF8EE', border: '#F2CCA0', text: '#3B1F10', label: '#9A6140', hBg: '#C2410C', hText: '#FFFFFF', accent: '#C2410C', radius: 12, dark: false },
  { id: 'aurora_mist', name: ['极光流霞', 'Aurora Mist', 'オーロラミスト'], tagline: ['星海深靛 · 柔和胶囊', 'Indigo night pill', '星海インディゴ'], bg: '#181E3B', border: '#3E4A7A', text: '#E6ECFF', label: '#9BA9D4', hBg: '#4F46E5', hText: '#FFFFFF', accent: '#818CF8', radius: 13, dark: true },
  { id: 'porcelain_slate_dark', name: ['星夜深蓝', 'Starlight Dark', '星夜ネイビー'], tagline: ['深海藏青 · 低眩光', 'Low-glare deep navy', '深海ネイビー'], bg: '#161F31', border: '#2B3A55', text: '#E5ECF6', label: '#8CA0C0', hBg: '#213252', hText: '#FFFFFF', accent: '#60A5FA', radius: 10, dark: true },
  { id: 'obsidian_ink_dark', name: ['墨曜极黑', 'Obsidian Ink', '黒曜インク'], tagline: ['暗夜纯黑 · 琥珀金', 'Obsidian & amber', '純黒ゴールド'], bg: '#14161B', border: '#2A2E38', text: '#F3F4F6', label: '#9CA3AF', hBg: '#232833', hText: '#FACC15', accent: '#F59E0B', radius: 10, dark: true },
  { id: 'cyber_neon', name: ['赛博夜霓', 'Cyber Cyan', 'サイバーシアン'], tagline: ['深空暗底 · 霓虹青框', 'Deep space cyan', 'ディープシアン'], bg: '#0C111E', border: '#1E3A5F', text: '#E2E8F0', label: '#7DD3FC', hBg: '#10283D', hText: '#67E8F9', accent: '#22D3EE', radius: 8, dark: true },
  { id: 'high_contrast', name: ['高对比护眼', 'High Contrast', 'ハイコントラスト'], tagline: ['WCAG AAA 级反差', 'WCAG AAA contrast', 'WCAG AAA 準拠'], bg: '#000000', border: '#FFFFFF', text: '#FFFFFF', label: '#E2E8F0', hBg: '#FDE047', hText: '#000000', accent: '#FDE047', radius: 6, dark: true },
];

const SCENARIOS = {
  trailing: {
    editor: ['本周四架构评审，', 'Thursday architecture review, ', '木曜の設計レビュー、'],
    inline: 'womkt',
    preedit: "wo'mk't",
    fullpy: "[wo'ming't…]",
    cands: [{ text: '我明天', comment: '' }, { text: '我命题', comment: '' }, { text: '我名头', comment: '' }, { text: '我们', comment: '' }, { text: '我名', comment: '' }],
    hint: [
      '44 万+ 离线词库 + 11.17 MB 纯 Rust INT8 神经重排：全拼与八套双拼通用尾声母整句与同音辨析，亚毫秒直出。',
      '440k+ lexicon + 11.17 MB pure-Rust INT8 neural reranker deliver sub-millisecond trailing-initial sentences across Quanpin & 8 Shuangpin schemes.',
      '44万語辞書＋11.17 MB 純 Rust INT8 再順位で、全拼・8種双拼の末尾子音文変換を 1ms 未満で高精度処理。',
    ],
  },
  quanpin: {
    editor: ['今晚把设计稿发给你，', 'Sending the specification tonight, ', '今夜仕様書を送ります、'],
    inline: 'jintianws',
    preedit: 'jin tian w s',
    fullpy: '[超级简拼 · 尾声母]',
    cands: [{ text: '今天晚上', comment: '' }, { text: '今天我是', comment: '' }, { text: '今天我说', comment: '' }, { text: '今天', comment: '' }, { text: '进天', comment: '' }],
    hint: [
      '全拼默认开箱即用，支持超级简拼与末字首字母匹配，更少按键命中完整长短句。',
      'Out-of-the-box Quanpin supports multi-syllable shorthand and trailing-initial matching for fewer keystrokes.',
      '標準全拼は多音節略語と末尾子音補完に対応し、少ない打鍵で文変換を完結します。',
    ],
  },
  shuangpin: {
    editor: ['下周二飞往', 'Flying next Tuesday to ', '来週火曜日に出発：'],
    inline: 'bwjk',
    preedit: "bw'jk",
    fullpy: "[bei'jing]",
    cands: [{ text: '北京', comment: '[ 北 / ] 京' }, { text: '背景', comment: '' }, { text: '背井', comment: '' }, { text: '北境', comment: '' }, { text: '悲剧', comment: '' }],
    hint: [
      '内置小鹤、自然码、微软、智能 ABC、紫光、拼音加加、国标等全部 8 套主流双拼，桌面端支持 [ / ] 以词定字。',
      'All 8 major Shuangpin schemes built in, with desktop [ / ] partial-character selection and clean mobile single-row presentation.',
      '小鶴・自然碼・Microsoft など主要 8 種の双拼を標準内蔵。デスクトップでは [ / ] 語中単字確定に対応。',
    ],
  },
  special: {
    editor: ['联系人与生僻字：', 'Contacts & rare Hanzi: ', '人名と難読漢字：'],
    inline: 'Umumu',
    preedit: "Umu'mu",
    fullpy: '[Shift+U 拆字 / Ctrl+Shift+R 人名]',
    cands: [{ text: '林', comment: '木·木' }, { text: '森', comment: '木·木·木' }, { text: '棽', comment: '林·木' }, { text: '李伟', comment: '人名模式' }, { text: '李薇', comment: '人名模式' }],
    hint: [
      'Ctrl+Shift+R 切换中文人名专精模式；Shift+U 按偏旁部首直接反查生僻字，并支持通过本地自进化记住常用人名。',
      'Ctrl+Shift+R activates Chinese Name Mode; Shift+U looks up rare Hanzi by component parts with local self-evolution memory.',
      'Ctrl+Shift+R で人名特化モード、Shift+U で部首パーツから難読漢字を逆引きできます。',
    ],
  },
  ai: {
    editor: ['工作纪要：', 'Meeting note: ', '議事メモ：'],
    inline: 'ba zui xin de jia gou wen dang tong bu dao GitHub',
    preedit: 'ba zui xin de jia gou wen dang tong bu dao GitHub',
    fullpy: '[私有 AI 混输 · 离机前 PII 脱敏]',
    cands: [{ text: '把最新的架构文档同步到 GitHub', comment: 'AI 优选' }, { text: '把最新的架构文档同步到GitHub', comment: '' }],
    hint: [
      '默认完全关闭；显式按下 Tab 或移动端极简 AI 键连接自有推理网关、OpenAI 兼容接口或本地 Ollama，离机前自动脱敏密钥与个人隐私。',
      'Off by default; press Tab or the mobile AI key to call your own gateway, OpenAI-compatible API, or local Ollama with pre-dispatch PII scrubbing.',
      '初期オフ。Tab / AI キー押下時のみ自ホスト・OpenAI 互換・ローカル Ollama へ PII 除去付きで接続します。',
    ],
  },
  symbol: {
    editor: ['设备与链接：', 'Hardware & URLs: ', '機材とリンク：'],
    inline: 'macbookpro',
    preedit: 'macbookpro / https://...',
    fullpy: '[品牌大小写 & 网址不入库]',
    cands: [{ text: 'MacBook Pro', comment: '品牌保持' }, { text: 'https://github.com', comment: '不入词库' }, { text: 'α', comment: '希腊' }, { text: '✅', comment: '符号' }],
    hint: [
      '自动规范科技品牌大小写；输入网址、邮箱或含令牌链接时直通上屏，绝不写入本地词频、自进化记录或 E2EE 同步包。',
      'Preserves tech brand casing automatically; URLs, emails, and tokenized links commit cleanly and never enter local learning or E2EE vaults.',
      '技術ブランドの大小文字を自動補正。URL やメールアドレスはローカル学習・同期対象から完全除外されます。',
    ],
  },
  japanese: {
    editor: ['メッセージ：', 'Message: ', 'メッセージ：'],
    inline: 'hoshinoerika',
    preedit: 'hoshinoerika',
    fullpy: '[ほしのえりか · F6–F10]',
    cands: [{ text: '星野絵里香', comment: '複合変換' }, { text: 'ほしのえりか', comment: 'F6 ひら' }, { text: 'ホシノエリカ', comment: 'F7 カタ' }, { text: 'ﾎｼﾉｴﾘｶ', comment: 'F8 半ｶﾀ' }],
    hint: [
      'Ctrl+Shift+J 一键进入专业日语模式，支持复合罗马音分词、小假名与 F6–F10 全/半角假名英数转换；Ctrl+Shift+F 切台湾正体。',
      'Ctrl+Shift+J activates Pro Japanese with compound Romaji segmentation, small kana, and F6–F10 script conversion; Ctrl+Shift+F toggles Taiwan Traditional.',
      'Ctrl+Shift+J で複合語・小仮名・F6〜F10 文字種変換対応の日本語モードへ即時切替。',
    ],
  },
};

const WORKFLOWS = {
  common: {
    img: 'studio-common',
    chrome: ['星语设置中心 · 输入方案与双拼', 'XingYu Studio — Input Schemes', 'XingYu Studio — 入力方式'],
    title: ['全拼与八大双拼一键热切，全端自由改键', 'Quanpin & 8 Shuangpin schemes with custom hotkeys', '全拼・8種双拼の即時切替と自由なショートカット'],
    desc: [
      '默认全拼开箱即用，内置全部 8 套主流双拼与 11 组模糊音容错，桌面端支持自由定制全部常用快捷键，全屏应用与终端自动智能兼容。',
      'Out-of-the-box Quanpin plus 8 built-in Shuangpin layouts, 11 fuzzy Pinyin pairs, fully customizable desktop hotkeys, and smart fullscreen/terminal compatibility.',
      '標準全拼に加え 8 種の双拼配列と 11 組のあいまい音を内蔵。デスクトップではショートカットを自在にカスタマイズ可能。',
    ],
    spec1: ['全拼超级简拼 · 8 套双拼方案 · 末字首字母整句', 'Quanpin shorthand · 8 Shuangpin schemes · trailing-initial sentences', '全拼略語・8種双拼・末尾子音文変換'],
    spec2: ['Windows 永久 Shim 热更新，升级后旧窗口免重启生效', 'Windows hot-swap Shim upgrades running apps without restart', 'Windows 常駐 Shim により既存窓の再起動なしで更新反映'],
    spec3: ['科技品牌大小写规范、中文数词量词与网址邮箱直通', 'Tech brand casing, Chinese numerals & URL/email passthrough', '技術ブランド補正・漢数字・URL/メール直通'],
  },
  appearance: {
    img: 'studio-appearance',
    chrome: ['星语设置中心 · 外观与悬浮栏', 'XingYu Studio — Appearance & Floating Bar', 'XingYu Studio — 外観とテーマ'],
    title: ['13 套内置主题与 1:1 实时预览', '13 built-in themes with 1:1 live preview', '13 種の内蔵テーマと 1:1 リアルタイムプレビュー'],
    desc: [
      '覆盖浅色、暗夜、宣纸、森绿、极光与 WCAG AAA 高对比共 13 套主题，支持自由微调圆角、字重、间距并实时同步至 Direct2D / macOS 悬浮候选窗。',
      'Thirteen light, dark, paper, and WCAG AAA high-contrast skins with live tuning of radius, typography, and spacing synced 1:1 to native candidate windows.',
      'ライト・ダーク・和紙・WCAG AAA 高コントラストまで 13 種を内蔵。角丸・字重・余白の微調整がネイティブ候補窓へ即時反映。',
    ],
    spec1: ['跟随系统深浅色自动切换 · 支持保存个人自定义配色', 'Follows OS Light/Dark mode · Save custom skin presets', 'OS 外観連動・カスタム配色保存'],
    spec2: ['悬停候选词一键置顶、隐去或恢复默认排序', 'Hover any candidate to pin, hide, or reset ordering', '候補ホバーで固定・非表示・初期化'],
    spec3: ['全屏专注场景自动隐藏悬浮状态条，零打扰', 'Auto-hides floating status bar in fullscreen apps', '全画面アプリ時はフローティングバーを自動非表示'],
  },
  dict: {
    img: 'studio-dict',
    chrome: ['星语设置中心 · 23 套词库、E2EE 同步与自进化', 'XingYu Studio — 23 Dicts, E2EE & Self-Evolution', 'XingYu Studio — 23種辞書・E2EE・自己進化'],
    title: ['23 套开源专业词库、本地自进化与 E2EE 同步', '23 open-source specialty dicts, self-evolution & E2EE', '23 種の専門辞書・自己進化・E2EE 同期'],
    desc: [
      '提供 23 套商业合规开源专业词库（涵盖百科、人名地名实体与医学/法律/金融/IT 学科）按需装卸；可视化管理本地自进化词汇并支持单条精准遗忘、一键清空与跨端 E2EE 手动同步。',
      'Install 23 commercial-safe open-source specialty dicts (encyclopedia, entities, science, medicine, law, finance) on demand. Inspect self-evolution entries, forget individuals, clear all, or run zero-account E2EE sync.',
      '23 種の商用利用可能な専門辞書（百科・固有名詞・医学・法律・IT 等）を任意導入。ローカル自己進化の個別忘却や E2EE 手動同期も一画面で完結。',
    ],
    spec1: ['23 套合规开源词库（CC-BY-4.0 / Unlicense / MIT）+ 五端本地导入', '23 open-source dicts + local .dict.yaml / .txt / .tsv import on all 5 platforms', '23 種の専門辞書＋全 5 端末でのローカル辞書インポート'],
    spec2: ['本地自我进化纯中文脱敏清洗，随时单条遗忘或一键清空', 'On-device self-evolution with pure-CJK PII filter, forgettable & clearable', 'ローカル自己進化は機密除外済・個別忘却＆全消去に対応'],
    spec3: ['零账号端到端加密同步（文件夹 / WebDAV / 局域网）默认关闭、手动触发', 'Opt-in zero-account E2EE sync (Folder / WebDAV / LAN), manual trigger', 'アカウント不要 E2EE 同期（フォルダ / WebDAV / LAN）は初期オフ・手動実行'],
  },
  ai: {
    img: 'studio-ai',
    chrome: ['星语设置中心 · 按需私有 AI 混输', 'XingYu Studio — Opt-in Private AI', 'XingYu Studio — プライベート AI'],
    title: ['按需私有 AI 混输，离机前自动脱敏', 'Opt-in private AI with pre-dispatch PII scrubbing', 'オンデマンド AI と送信前ローカル PII 除去'],
    desc: [
      '默认完全关闭、日常打字零联网；仅在主动按下 Tab 或移动端极简 AI 键时，将当前输入串发往自建推理网关、OpenAI 兼容接口或本地 Ollama，离机前自动剔除敏感凭证。',
      'Disabled by default with zero background traffic. Triggered strictly via Tab or the mobile AI key to call your own gateway, OpenAI-compatible API, or local Ollama with automatic PII scrubbing.',
      '初期オフで常時オフライン動作。Tab / AI キー押下時のみ自ホスト・OpenAI 互換・Ollama へ送信前 PII 除去付きで接続します。',
    ],
    spec1: ['兼容 OpenAI 协议、本地 Ollama 与自托管推理服务', 'Supports OpenAI-compatible APIs, local Ollama, and custom gateways', 'OpenAI 互換・ローカル Ollama・自ホスト API に対応'],
    spec2: ['AI API 密钥严格仅留本机，永不写入同步密文或备份文件', 'AI API keys stay strictly on-device and are stripped from sync & backups', 'AI キーは端末内限定・同期やバックアップから自動除外'],
    spec3: ['内置本地缓存与亚毫秒离线引擎兜底，断网依旧从容', 'Local LRU cache + sub-ms offline fallback keep typing instant offline', 'ローカルキャッシュ＋オフラインエンジンで断線時も快適'],
  },
};

let lang = 'zh';
let themeMode = 'auto';
let activeSeam = 'mixed';
let activeScenario = 'trailing';
let activeDeviceView = 'desktop';
let activeSkinId = 'porcelain_slate_light';
let activeFeature = 'common';
let hydratedTag = 'v1.2.5';
let hydratedSizes = { win: '', android: '', mac: '' };
let androidReleaseState = 'unknown';

try {
  const savedLang = localStorage.getItem('xingyu-site-lang');
  if (savedLang && LANGS.includes(savedLang)) lang = savedLang;
  const savedTheme = localStorage.getItem('xingyu-site-theme');
  if (savedTheme && THEMES.includes(savedTheme)) themeMode = savedTheme;
} catch { /* ignore */ }

function langIdx() { return LANGS.indexOf(lang); }

function safeGitHubReleaseUrl(raw) {
  if (typeof raw !== 'string') return null;
  try {
    const u = new URL(raw);
    if (u.protocol !== 'https:' || u.origin !== 'https://github.com') return null;
    if (!u.pathname.startsWith(`/${REPO}/releases/`)) return null;
    return u.href;
  } catch {
    return null;
  }
}

function applyTheme() {
  const root = document.documentElement;
  if (themeMode === 'auto') root.removeAttribute('data-theme');
  else root.setAttribute('data-theme', themeMode);
  const btn = $('#theme-toggle');
  if (btn) btn.textContent = THEME_LABEL[themeMode][langIdx()];
}

function renderSeam() {
  const idx = langIdx();
  const s = SEAM_SAMPLES[activeSeam] || SEAM_SAMPLES.mixed;
  const keysEl = $('#seam-keys');
  if (keysEl) {
    keysEl.innerHTML = s.keys.map((k) => `<kbd class="keycap">${k}</kbd>`).join('');
  }
  $('#seam-scheme-desc').textContent = s.scheme[idx];
  $('#seam-sentence').innerHTML = `${s.prefix[idx]}<span class="hl">${s.highlight}</span>`;
  $('#seam-cands').innerHTML = s.cands
    .map((c, i) => `<span class="seam-cand${i === 0 ? ' top1' : ''}"><span class="idx mono">${i + 1}</span>${c}</span>`)
    .join('');
  $('#seam-foot-note').textContent = s.foot[idx];

  document.querySelectorAll('#seam-samples .seam-pill').forEach((b) => {
    b.setAttribute('aria-pressed', String(b.dataset.seam === activeSeam));
  });
}

function renderBenchTable() {
  const idx = langIdx();
  const labels = TABLE_COL_LABELS[idx];
  const tbody = $('#bench-tbody');
  if (!tbody) return;
  tbody.innerHTML = BENCH_TABLE_ROWS.map((r) => `
    <tr>
      <th scope="row">${r.name[idx]}</th>
      <td class="num-col" data-label="${labels[0]}">${r.n}</td>
      <td class="num-col xy-val" data-label="${labels[1]}">${r.xy}</td>
      <td class="num-col" data-label="${labels[2]}">${r.base}</td>
      <td class="delta-col${r.pos ? '' : ' neutral'}" data-label="${labels[3]}">${r.delta}</td>
      <td class="num-col" data-label="${labels[4]}">${r.cacc}</td>
    </tr>
  `).join('');
}

function renderSkins() {
  const idx = langIdx();
  const grid = $('#skin-grid');
  if (!grid) return;
  grid.innerHTML = SKINS.map((s) => `
    <button type="button" class="skin-btn" data-skin="${s.id}" aria-pressed="${s.id === activeSkinId}">
      <span class="skin-swatch" style="background:${s.bg};border-color:${s.border};"><i style="background:${s.accent};"></i></span>
      <span class="skin-name">${s.name[idx]}</span>
    </button>
  `).join('');
  grid.querySelectorAll('.skin-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      activeSkinId = btn.dataset.skin;
      renderSkins();
      renderPlayground();
    });
  });
  const cur = SKINS.find((x) => x.id === activeSkinId) || SKINS[0];
  $('#active-skin-tagline').textContent = cur.tagline[idx];
}

function renderPlayground() {
  const idx = langIdx();
  const sc = SCENARIOS[activeScenario] || SCENARIOS.trailing;
  const sk = SKINS.find((x) => x.id === activeSkinId) || SKINS[0];

  $('#pg-editor-prefix').textContent = sc.editor[idx];
  $('#pg-editor-inline').textContent = sc.inline;
  $('#pg-hint').textContent = sc.hint[idx];

  const deskWrap = $('#pg-desktop-wrap');
  const mobWrap = $('#pg-mobile-wrap');
  const isMob = activeDeviceView === 'mobile';
  deskWrap.hidden = isMob;
  mobWrap.hidden = !isMob;

  if (!isMob) {
    deskWrap.innerHTML = `
      <div class="desktop-cand-preview" style="background:${sk.bg};border:1.5px solid ${sk.border};border-radius:${sk.radius}px;padding:12px 16px;color:${sk.text};">
        <div class="dcp-top" style="border-bottom:1px solid ${sk.border};padding-bottom:8px;">
          <span class="mono">${sc.preedit}</span>
          <span style="font-size:0.78rem;color:${sk.label};">${sc.fullpy}</span>
        </div>
        <div class="dcp-list">
          ${sc.cands.map((c, i) => `
            <span class="dcp-item" style="${i === 0
              ? `background:${sk.hBg};color:${sk.hText};border-radius:${Math.max(4, sk.radius - 3)}px;font-weight:700;border-left:3px solid ${sk.accent};`
              : `color:${sk.text};`}">
              <span class="mono" style="font-size:0.78rem;color:${i === 0 ? sk.accent : sk.label};">${i + 1}</span>
              <span>${c.text}</span>
              ${c.comment ? `<span class="dcp-comment">${c.comment}</span>` : ''}
            </span>
          `).join('')}
        </div>
      </div>
    `;
  } else {
    const keyBg = sk.dark ? '#252C3D' : '#FFFFFF';
    const kbBg = sk.dark ? '#111622' : '#E5E9F0';
    const keyText = sk.dark ? '#EEF2F8' : '#11151D';
    const rows = [
      ['q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p'],
      ['a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l'],
      ['⇧', 'z', 'x', 'c', 'v', 'b', 'n', 'm', '⌫'],
    ];
    mobWrap.innerHTML = `
      <div class="mobile-bar-preview" style="border-color:${sk.border};background:${kbBg};">
        <div class="mbp-strip" style="background:${sk.bg};border-bottom:1px solid ${sk.border};color:${sk.text};">
          <div class="mbp-cands">
            ${sc.cands.map((c, i) => `<span style="${i === 0 ? `background:${sk.hBg};color:${sk.hText};padding:3px 9px;border-radius:6px;font-weight:700;` : ''}">${c.text}</span>`).join('')}
          </div>
          <span style="color:${sk.label};font-weight:700;">⌄</span>
        </div>
        <div class="mbp-keys">
          ${rows.map((row) => `<div class="mbp-row">${row.map((k) => `<span class="mbp-key" style="background:${keyBg};color:${keyText};">${k}</span>`).join('')}</div>`).join('')}
          <div class="mbp-row">
            <span class="mbp-key" style="max-inline-size:56px;background:${sk.border};color:${keyText};font-size:0.78rem;">123</span>
            <span class="mbp-key" style="max-inline-size:150px;background:${keyBg};color:${sk.label};font-size:0.8rem;">空格</span>
            <span class="mbp-key" style="max-inline-size:50px;background:${sk.text};color:${sk.bg};font-size:0.78rem;font-weight:700;">AI</span>
            <span class="mbp-key" style="max-inline-size:66px;background:${sk.accent};color:#FFFFFF;font-size:0.8rem;font-weight:700;">确认</span>
          </div>
        </div>
      </div>
    `;
  }

  document.querySelectorAll('#scenario-tabs [role="tab"]').forEach((t) => {
    const sel = t.dataset.scenario === activeScenario;
    t.setAttribute('aria-selected', String(sel));
    t.tabIndex = sel ? 0 : -1;
  });
  document.querySelectorAll('.device-btn').forEach((b) => {
    b.setAttribute('aria-pressed', String(b.dataset.view === activeDeviceView));
  });
}

function renderWorkflow() {
  const idx = langIdx();
  const wf = WORKFLOWS[activeFeature] || WORKFLOWS.common;
  $('#workflow-title').textContent = wf.title[idx];
  $('#workflow-description').textContent = wf.desc[idx];
  $('#workflow-spec1').textContent = wf.spec1[idx];
  $('#workflow-spec2').textContent = wf.spec2[idx];
  $('#workflow-spec3').textContent = wf.spec3[idx];
  $('#workflow-chrome-title').textContent = wf.chrome[idx];

  const src = `assets/${wf.img}.webp`;
  $('#workflow-source-webp').srcset = `assets/${wf.img}-800w.webp 800w, ${src} 1440w`;
  $('#workflow-image').src = src;
  $('#workflow-image').alt = wf.title[idx];
  $('#workflow-image-link').href = src;
  $('#workflow-panel').setAttribute('aria-labelledby', `tab-${activeFeature}`);

  document.querySelectorAll('.workflow-tabs [role="tab"]').forEach((t) => {
    const sel = t.dataset.feature === activeFeature;
    t.setAttribute('aria-selected', String(sel));
    t.tabIndex = sel ? 0 : -1;
  });
}

function renderReleaseLine() {
  const idx = langIdx();
  const tag = hydratedTag;
  const line = $('#release-line');
  if (line) {
    line.textContent = idx === 1
      ? `${tag} · Apache-2.0 / App Store`
      : idx === 2
        ? `${tag} · Apache-2.0 / App Store`
        : `${tag} · 校验自更新 / App Store`;
  }
  const winVer = $('#win-version');
  if (winVer) {
    winVer.textContent = `${tag} · x64 + x86 WoW64${hydratedSizes.win ? ` · ${hydratedSizes.win}` : ''}`;
  }
  const macVer = $('#mac-version');
  if (macVer) {
    macVer.textContent = `${tag} · Universal2 (Apple Silicon & Intel)${hydratedSizes.mac ? ` · ${hydratedSizes.mac}` : ''}`;
  }
  const andVer = $('#android-version');
  if (andVer) {
    andVer.textContent = androidReleaseState === 'missing'
      ? `${tag} · arm64-v8a`
      : `${tag} · arm64-v8a (16KB)${hydratedSizes.android ? ` · ${hydratedSizes.android}` : ''}`;
  }
}

function applyLanguage() {
  document.documentElement.lang = LANG_ATTR[lang];
  $('#language').textContent = LANG_BTN[lang];
  document.querySelectorAll('[data-zh]').forEach((el) => {
    const val = el.getAttribute(`data-${lang}`);
    if (!val) return;
    if (el.tagName === 'H1' || el.tagName === 'H2') el.innerHTML = val;
    else el.textContent = val;
  });
  applyTheme();
  renderSeam();
  renderBenchTable();
  renderSkins();
  renderPlayground();
  renderWorkflow();
  renderReleaseLine();
}

function wireTablist(selector, onPick) {
  const tabs = Array.from(document.querySelectorAll(selector));
  tabs.forEach((tab, i) => {
    tab.addEventListener('click', () => onPick(tab));
    tab.addEventListener('keydown', (e) => {
      let next = -1;
      if (e.key === 'ArrowRight') next = (i + 1) % tabs.length;
      else if (e.key === 'ArrowLeft') next = (i - 1 + tabs.length) % tabs.length;
      else if (e.key === 'Home') next = 0;
      else if (e.key === 'End') next = tabs.length - 1;
      if (next >= 0) {
        e.preventDefault();
        tabs[next].focus();
        onPick(tabs[next]);
      }
    });
  });
}

async function hydrateLatestRelease() {
  try {
    const res = await fetch(RELEASES_API, { headers: { Accept: 'application/vnd.github+json' } });
    if (!res.ok) return;
    const rel = await res.json();
    const tag = typeof rel.tag_name === 'string' && /^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$/.test(rel.tag_name)
      ? rel.tag_name
      : 'v1.2.5';
    hydratedTag = tag;
    const ver = tag.replace(/^v/, '');
    const assets = Array.isArray(rel.assets) ? rel.assets : [];

    const headerVer = $('#header-version');
    if (headerVer) headerVer.textContent = `v${ver}`;

    const findExact = (name) => assets.find((a) => typeof a?.name === 'string' && a.name === name);
    const findAsset = (re) => assets.find((a) => typeof a?.name === 'string' && re.test(a.name));

    const winSetup = findExact(`XingYuIME-${ver}-Setup-x64.exe`);
    const winSha = findExact(`XingYuIME-${ver}-Setup-x64.exe.sha256`);
    const winZip = findExact(`XingYuIME-${ver}-Windows-Portable-x64-x86.zip`);
    const macDmg = findAsset(/^XingYuIME-.*macOS-Universal2-signed-notarized\.dmg$/i)
      || findAsset(/^XingYuIME-.*macOS-Universal2-.*\.dmg$/i);
    const macZip = findAsset(/^XingYuIME-.*macOS-Universal2-signed-notarized\.zip$/i)
      || findAsset(/^XingYuIME-.*macOS-Universal2-.*\.zip$/i);
    const androidApk = findExact(`XingYuIME-${ver}-Android-arm64.apk`);
    const androidSha = findExact(`XingYuIME-${ver}-Android-arm64.apk.sha256`);
    const checksums = findExact('SHA256SUMS.txt');

    const winSetupUrl = safeGitHubReleaseUrl(winSetup?.browser_download_url);
    if (winSetup && winSetupUrl) {
      hydratedSizes.win = `${(winSetup.size / (1024 * 1024)).toFixed(1)} MB`;
      $('#dl-win-setup').href = winSetupUrl;
    }
    const winZipUrl = safeGitHubReleaseUrl(winZip?.browser_download_url);
    if (winZipUrl) $('#dl-win-portable').href = winZipUrl;
    const winShaUrl = safeGitHubReleaseUrl(winSha?.browser_download_url);
    if (winShaUrl) $('#dl-win-sha').href = winShaUrl;

    const androidUrl = safeGitHubReleaseUrl(androidApk?.browser_download_url);
    const androidBtn = $('#dl-android');
    const androidShaEl = $('#dl-android-sha');
    if (androidApk && androidUrl) {
      androidReleaseState = 'official';
      hydratedSizes.android = `${(androidApk.size / (1024 * 1024)).toFixed(1)} MB`;
      if (androidBtn) {
        androidBtn.href = androidUrl;
        androidBtn.removeAttribute('aria-disabled');
      }
      const androidShaUrl = safeGitHubReleaseUrl(androidSha?.browser_download_url);
      if (androidShaEl) {
        androidShaEl.hidden = !androidShaUrl;
        if (androidShaUrl) androidShaEl.href = androidShaUrl;
      }
    } else {
      androidReleaseState = 'missing';
      if (androidBtn) {
        androidBtn.removeAttribute('href');
        androidBtn.setAttribute('aria-disabled', 'true');
      }
      if (androidShaEl) androidShaEl.hidden = true;
    }

    const macPrimary = macDmg || macZip;
    const macUrl = safeGitHubReleaseUrl(macPrimary?.browser_download_url);
    if (macPrimary && macUrl) {
      hydratedSizes.mac = `${(macPrimary.size / (1024 * 1024)).toFixed(1)} MB`;
      $('#dl-mac').href = macUrl;
    }
    const macZipUrl = safeGitHubReleaseUrl(macZip?.browser_download_url);
    if (macZipUrl) $('#dl-mac-zip').href = macZipUrl;

    const checksumsUrl = safeGitHubReleaseUrl(checksums?.browser_download_url);
    const relPageUrl = safeGitHubReleaseUrl(rel.html_url);
    $('#dl-checksums').href = checksumsUrl || relPageUrl || RELEASES_PAGE;
    renderReleaseLine();
  } catch {
    $('#dl-checksums').href = RELEASES_PAGE;
  }
}

$('#language')?.addEventListener('click', () => {
  lang = LANGS[(LANGS.indexOf(lang) + 1) % LANGS.length];
  try { localStorage.setItem('xingyu-site-lang', lang); } catch { /* ignore */ }
  applyLanguage();
});

$('#theme-toggle')?.addEventListener('click', () => {
  themeMode = THEMES[(THEMES.indexOf(themeMode) + 1) % THEMES.length];
  try { localStorage.setItem('xingyu-site-theme', themeMode); } catch { /* ignore */ }
  applyTheme();
});

document.querySelectorAll('#seam-samples .seam-pill').forEach((btn) => {
  btn.addEventListener('click', () => {
    activeSeam = btn.dataset.seam;
    renderSeam();
  });
});

wireTablist('#scenario-tabs [role="tab"]', (tab) => {
  activeScenario = tab.dataset.scenario;
  renderPlayground();
});

document.querySelectorAll('.device-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    activeDeviceView = btn.dataset.view || 'desktop';
    renderPlayground();
  });
});

wireTablist('.workflow-tabs [role="tab"]', (tab) => {
  activeFeature = tab.dataset.feature;
  renderWorkflow();
});

document.querySelectorAll('#site-menu a').forEach((a) => {
  a.addEventListener('click', () => {
    const menu = $('#site-menu');
    if (menu && typeof menu.hidePopover === 'function' && menu.matches(':popover-open')) {
      menu.hidePopover();
    }
  });
});

applyLanguage();
hydrateLatestRelease();
