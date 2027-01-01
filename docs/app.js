/* 星语输入法 · XingYu IME — Next-Gen Pure-Rust Multilingual AI Interactive Script
   Copyright (c) 2026 Wanyan Su · Apache-2.0 */

const REPO = 'swy2018/XingYuIME';
const RELEASES_API = `https://api.github.com/repos/${REPO}/releases/latest`;
const RELEASES_PAGE = `https://github.com/${REPO}/releases`;
const $ = (sel) => document.querySelector(sel);

const LANGS = ['zh', 'en', 'ja'];
const LANG_ATTR = { zh: 'zh-CN', en: 'en', ja: 'ja' };
const LANG_BTN = { zh: '中 / EN / 日', en: 'EN / 日 / 中', ja: '日 / 中 / EN' };

const THEMES = ['light', 'dark', 'auto'];
const THEME_LABEL = {
  light: ['浅色', 'Light', 'ライト'],
  dark: ['深色', 'Dark', 'ダーク'],
  auto: ['自动', 'Auto', '自動'],
};

/* Verified Zero-Leakage Paired Benchmarks across CN, JP, EN, & Local Self-Evolution (100% Offline) */
const BENCH_DATASETS = {
  desktop: {
    kpis: [
      {
        lbl: ['整句首选 Top-1（纯离线）', 'Sentence Top-1 (Offline)', '文変換 Top-1（完全オフライン）'],
        val: '78.28%',
        sub: ['基线 70.96% · <strong>+7.32%</strong>（Top-9 83.52%）', 'Baseline 70.96% · <strong>+7.32%</strong> (Top-9 83.52%)', '基準 70.96% · <strong>+7.32%</strong>（Top-9 83.52%）'],
      },
      {
        lbl: ['逐字准确率 CharAcc', 'Character Accuracy', '文字単位精度'],
        val: '90.32%',
        sub: ['基线 86.63% · <strong>+3.69%</strong>', 'Baseline 86.63% · <strong>+3.69%</strong>', '基準 86.63% · <strong>+3.69%</strong>'],
      },
      {
        lbl: ['单方独胜比（Only-Wins）', 'Head-to-Head Wins', '単独勝利比'],
        val: '2.56×',
        sub: ['星语独胜 <strong>1,123</strong> vs 基线 439', 'XingYu <strong>1,123</strong> vs Baseline 439', '星語 <strong>1,123</strong> vs 基準 439'],
      },
    ],
    expandable: true,
    rows: [
      { name: ['网址直通 (URL)', 'URLs', 'URL 直通'], n: 'n = 149', xy: 100.0, base: 77.18, delta: '+22.82%', pos: true, cacc: '100.0% vs 93.3%' },
      { name: ['中文数词与量词', 'Chinese Numerals', '漢数字・数量詞'], n: 'n = 432', xy: 98.84, base: 65.28, delta: '+33.56%', pos: true, cacc: '99.3% vs 84.5%' },
      { name: ['邮箱自动识别', 'Email Addresses', 'メールアドレス'], n: 'n = 160', xy: 98.75, base: 47.5, delta: '+51.25%', pos: true, cacc: '99.3% vs 84.4%' },
      { name: ['缩略与尾声母整句', 'Trailing Initials', '略語・末尾子音'], n: 'n = 600', xy: 95.83, base: 86.33, delta: '+9.50%', pos: true, cacc: '96.3% vs 92.6%' },
      { name: ['高频常用词组', 'Common Lexicon', '高頻度一般語彙'], n: 'n = 3,348', xy: 94.59, base: 87.28, delta: '+7.31%', pos: true, cacc: '95.9% vs 90.3%' },
      { name: ['中英混排与品牌词', 'Mixed CN + EN', '中英混在・ブランド'], n: 'n = 602', xy: 88.54, base: 63.95, delta: '+24.59%', pos: true, cacc: '97.7% vs 89.1%' },
      { name: ['标点与符号混输', 'Punctuation & Symbols', '句読点・記号'], n: 'n = 482', xy: 78.01, base: 77.18, delta: '+0.83%', pos: true, cacc: '96.0% vs 96.2%' },
      { name: ['技术字面量与术语', 'Tech Literals', '技術リテラル'], n: 'n = 39', xy: 76.92, base: 20.51, delta: '+56.41%', pos: true, cacc: '90.1% vs 68.9%' },
      { name: ['日常口语短句（纯离线）', 'Casual Chat · Short', '口語短文'], n: 'n = 1,679', xy: 65.4, base: 66.23, delta: '-0.83%', pos: false, cacc: '79.2% vs 79.5%' },
      { name: ['日常口语中句（纯离线）', 'Casual Chat · Medium', '口語中文'], n: 'n = 805', xy: 51.55, base: 51.8, delta: '-0.25%', pos: false, cacc: '86.9% vs 87.2%' },
      { name: ['专名实体（基础离线包）', 'Proper Entities (Base)', '固有名詞（基礎辞書）'], n: 'n = 485', xy: 45.36, base: 51.55, delta: '-6.19%', pos: false, cacc: '64.0% vs 66.9%' },
      { name: ['日常口语长句（纯离线）', 'Casual Chat · Long', '口語長文'], n: 'n = 569', xy: 30.05, base: 31.28, delta: '-1.23%', pos: false, cacc: '86.6% vs 86.6%' },
    ],
  },
  mobile: {
    kpis: [
      {
        lbl: ['整句首选 Top-1（移动同源）', 'Sentence Top-1 (Mobile)', '文変換 Top-1（モバイル）'],
        val: '64.53%',
        sub: ['系统原生 36.98% · <strong>+27.55%</strong>（Top-9 71.70%）', 'Native 36.98% · <strong>+27.55%</strong> (Top-9 71.70%)', '標準 36.98% · <strong>+27.55%</strong>（Top-9 71.70%）'],
      },
      {
        lbl: ['逐字准确率 CharAcc', 'Character Accuracy', '文字単位精度'],
        val: '78.51%',
        sub: ['系统原生 56.43% · <strong>+22.08%</strong>', 'Native 56.43% · <strong>+22.08%</strong>', '標準 56.43% · <strong>+22.08%</strong>'],
      },
      {
        lbl: ['单方独胜比（Only-Wins）', 'Head-to-Head Wins', '単独勝利比'],
        val: '7.08×',
        sub: ['星语独胜 <strong>85</strong> vs 原生 12', 'XingYu <strong>85</strong> vs Native 12', '星語 <strong>85</strong> vs 標準 12'],
      },
    ],
    expandable: false,
    rows: [
      { name: ['移动同源整句 Top-1', 'Mobile Paired Top-1', 'モバイル同源 Top-1'], n: 'n = 265', xy: 64.53, base: 36.98, delta: '+27.55%', pos: true, cacc: 'Top-9: 71.70%' },
      { name: ['移动同源逐字准确率', 'Mobile Character Accuracy', 'モバイル文字精度'], n: 'n = 265', xy: 78.51, base: 56.43, delta: '+22.08%', pos: true, cacc: '100% 纯离线内核' },
      { name: ['双端独胜胜率占比', 'Head-to-Head Win Share', '単独勝利シェア'], n: '85 : 12', xy: 87.63, base: 12.37, delta: '7.08×', pos: true, cacc: '动态 26 键热区' },
    ],
  },
  ja: {
    kpis: [
      {
        lbl: ['金标整句 Top-1（VS 系统原生）', 'Gold Sentence Top-1 (VS Native)', '評価集文変換 Top-1（VS 標準）'],
        val: '75.3%',
        sub: ['系统原生 66.9% · <strong>+8.4%</strong>（Top-3 87.4%）', 'Native 66.9% · <strong>+8.4%</strong> (Top-3 87.4%)', '標準 66.9% · <strong>+8.4%</strong>（Top-3 87.4%）'],
      },
      {
        lbl: ['日常 / 敬语 / 地名 Top-1', 'Everyday &amp; Keigo Top-1', '日常・敬語・地名 Top-1'],
        val: '87.5%',
        sub: ['系统原生 75.0% · <strong>+12.5%</strong>（Top-5 96.6%）', 'Native 75.0% · <strong>+12.5%</strong> (Top-5 96.6%)', '標準 75.0% · <strong>+12.5%</strong>（Top-5 96.6%）'],
      },
      {
        lbl: ['整句解码延迟 p50', 'Median Conversion Latency', '変換レイテンシ p50'],
        val: '0.11 ms',
        sub: ['系统原生 3.03 ms · <strong>27.5× 提速</strong>', 'Native 3.03 ms · <strong>27.5× Faster</strong>', '標準 3.03 ms · <strong>27.5× 高速</strong>'],
      },
    ],
    expandable: false,
    rows: [
      { name: ['标准形态学金标全句 Top-1', 'Morphological Gold Top-1', '標準評価集 全文 Top-1'], n: 'n = 523', xy: 75.3, base: 66.9, delta: '+8.4%', pos: true, cacc: 'Top-3: 87.4%' },
      { name: ['日常 / 敬语 / 片假名 / 车站 Top-1', 'Everyday / Keigo / Katakana', '日常・敬語・駅名 Top-1'], n: 'n = 88', xy: 87.5, base: 75.0, delta: '+12.5%', pos: true, cacc: 'Top-5: 96.6%' },
      { name: ['72.8 万词零拷贝速度优势', 'Sub-ms Conversion Speedup', '72.8万語 ゼロコピー応答'], n: 'p50 / p95', xy: 96.4, base: 3.6, delta: '27.5×', pos: true, cacc: '0.11 ms vs 3.03 ms' },
    ],
  },
  en: {
    kpis: [
      {
        lbl: ['真实触屏错拼纠错（VS 系统原生）', 'Real Mobile Typo Fix (VS Native)', 'モバイル誤打補正（VS 標準）'],
        val: '99.2%',
        sub: ['系统原生 96.1% · <strong>+3.1%</strong>（127 / 128）', 'Native 96.1% · <strong>+3.1%</strong> (127 / 128)', '標準 96.1% · <strong>+3.1%</strong>（127 / 128）'],
      },
      {
        lbl: ['缩略词与规范大小写', 'Contractions &amp; Casing', '短縮形・大文字補正'],
        val: '100.0%',
        sub: ['系统原生 87.2% · <strong>+12.8%</strong>（39 / 39）', 'Native 87.2% · <strong>+12.8%</strong> (39 / 39)', '標準 87.2% · <strong>+12.8%</strong>（39 / 39）'],
      },
      {
        lbl: ['纠错延迟 p50 &amp; 零误改率', 'Median Latency &amp; Zero FP', '補正遅延＆誤補正ゼロ率'],
        val: '0.30 ms',
        sub: ['比原生快 <strong>6.8×</strong> · 122 有效词 <strong>100% 零误改</strong>', '<strong>6.8×</strong> faster · <strong>100%</strong> zero false positives', '<strong>6.8×</strong> 高速 · 122語 <strong>誤補正 0%</strong>'],
      },
    ],
    expandable: false,
    rows: [
      { name: ['真实手滑 / 漏字 / 邻键错拼纠错', 'Real Mobile Typo Autocorrect', '実打鍵タイプミス補正'], n: 'n = 128', xy: 99.2, base: 96.1, delta: '+3.1%', pos: true, cacc: '127/128 vs 123/128' },
      { name: ['缩略词自动补全与大小写 (dont→don\'t)', 'Contractions & Proper Casing', '短縮形・大文字自動補正'], n: 'n = 39', xy: 100.0, base: 87.2, delta: '+12.8%', pos: true, cacc: '39/39 vs 34/39' },
      { name: ['有效常用词与技术品牌零误改', 'Zero False-Positive Valid Words', '有効語・技術ブランド保護'], n: 'n = 122', xy: 100.0, base: 97.5, delta: '0 误改', pos: true, cacc: '语境次词 Top-3: 100%' },
    ],
  },
  evo: {
    kpis: [
      {
        lbl: ['OOV 新词连续习惯记忆', 'OOV Phrase Recall', 'OOV 新語学習率'],
        val: '100.0%',
        sub: ['冷启动 70.0% → <strong>100.0%</strong>（20 / 20）', 'Cold 70.0% → <strong>100.0%</strong> (20 / 20)', '初期 70.0% → <strong>100.0%</strong>（20 / 20）'],
      },
      {
        lbl: ['退格重打自动纠错', 'Backspace Retype Fix', 'バックスペース修正'],
        val: '80.0%',
        sub: ['纠错前 0.0% → <strong>80.0%</strong>（8 / 10）', 'Before 0.0% → <strong>80.0%</strong> (8 / 10)', '修正前 0.0% → <strong>80.0%</strong>（8 / 10）'],
      },
      {
        lbl: ['离线核心基础内存占用', 'Offline Core Base RSS', 'オフライン基本メモリ'],
        val: '4.91 MB',
        sub: ['密码 / OTP / API Key <strong>0 泄露</strong>', 'Secrets / OTP / Keys <strong>0 Leaks</strong>', '機密・OTP・キー <strong>漏洩 0 件</strong>'],
      },
    ],
    expandable: false,
    rows: [
      { name: ['OOV 新短语学习后 Top-1', 'OOV Recall (After vs Before)', 'OOV 新語記憶（学習前後）'], n: '20 / 20', xy: 100.0, base: 70.0, delta: '+30.0%', pos: true, cacc: '100% 本地闭环' },
      { name: ['退格重打纠错命中率', 'Retype Correction Hit Rate', '修正再変換ヒット率'], n: '8 / 10', xy: 80.0, base: 0.0, delta: '+80.0%', pos: true, cacc: '支持单条遗忘' },
      { name: ['敏感凭据、OTP 与 PII 拦截率', 'PII, OTP & Credential Block Rate', '機密文字列ブロック率'], n: '0 Leaks', xy: 100.0, base: 0.0, delta: '0 泄露', pos: true, cacc: '只读上下文不学习' },
    ],
  },
};

const SKINS = [
  { id: 'porcelain_slate_light', name: ['青瓷浅蓝', 'Porcelain Blue', '青磁ブルー'], tagline: ['品牌蓝白 · 侧边强调条', 'Brand blue & white · accent bar', 'ブランド青白・縦バー'], bg: '#F8FBFF', border: '#C9D9F2', text: '#162235', label: '#5B6E8C', hBg: '#E6F0FF', hText: '#0F3D8A', accent: '#1A56DB', radius: 10, style: 'bar', dark: false },
  { id: 'cloud_mist_light', name: ['雾霭纯白', 'Cloud Mist', 'クラウドホワイト'], tagline: ['净白清爽 · 柔和胶囊', 'Crisp white pill', '純白ピル'], bg: '#FFFFFF', border: '#E2E8F0', text: '#111827', label: '#64748B', hBg: '#EFF6FF', hText: '#0F172A', accent: '#0369A1', radius: 11, style: 'pill', dark: false },
  { id: 'minimal_line', name: ['极简素线', 'Minimal Line', 'ミニマルライン'], tagline: ['无重框 · 下划线高亮', 'Clean underline highlight', '極簡下線'], bg: '#FCFCFD', border: '#E5E7EB', text: '#1F2937', label: '#6B7280', hBg: 'transparent', hText: '#111827', accent: '#1A56DB', radius: 6, style: 'underline', dark: false },
  { id: 'classic_block', name: ['经典方正', 'Classic Block', 'クラシック'], tagline: ['传统精悍 · 反色方块', 'Solid inverse block', '反転ブロック'], bg: '#FFFFFF', border: '#B8C4D4', text: '#1E293B', label: '#475569', hBg: '#1A56DB', hText: '#FFFFFF', accent: '#1A56DB', radius: 4, style: 'pill', dark: false },
  { id: 'matcha_forest', name: ['竹影森绿', 'Matcha Forest', '竹影グリーン'], tagline: ['温润青绿 · 墨绿竖条', 'Calm botanical green', '森林グリーン'], bg: '#F7FBF7', border: '#C5DEC7', text: '#1B3B2B', label: '#4F7560', hBg: '#DFF0E4', hText: '#11422A', accent: '#15803D', radius: 10, style: 'bar', dark: false },
  { id: 'retro_ink_paper', name: ['宣纸朱印', 'Ink Paper', '和紙朱印'], tagline: ['温润古纸 · 朱红描边', 'Ivory & vermilion', '和紙・朱印'], bg: '#FAF5EA', border: '#D9C7A7', text: '#261F19', label: '#786652', hBg: '#F5E8D5', hText: '#8F2618', accent: '#B83B2A', radius: 6, style: 'bar', dark: false },
  { id: 'sakura_blossom', name: ['樱落粉黛', 'Sakura Blossom', '桜ブロッサム'], tagline: ['樱粉柔光 · 实心胶囊', 'Soft sakura pill', '桜ピンク'], bg: '#FFF5F9', border: '#F5C6D8', text: '#3F1F2D', label: '#9B627A', hBg: '#BE185D', hText: '#FFFFFF', accent: '#BE185D', radius: 13, style: 'pill', dark: false },
  { id: 'sunset_amber', name: ['落日琥珀', 'Sunset Amber', '夕陽アンバー'], tagline: ['暖杏底色 · 焦糖琥珀', 'Warm apricot amber', '暖杏アンバー'], bg: '#FFF8EE', border: '#F2CCA0', text: '#3B1F10', label: '#9A6140', hBg: '#C2410C', hText: '#FFFFFF', accent: '#C2410C', radius: 12, style: 'pill', dark: false },
  { id: 'aurora_mist', name: ['极光流霞', 'Aurora Mist', 'オーロラミスト'], tagline: ['星海深靛 · 柔和胶囊', 'Indigo night pill', '星海インディゴ'], bg: '#181E3B', border: '#3E4A7A', text: '#E6ECFF', label: '#9BA9D4', hBg: '#4F46E5', hText: '#FFFFFF', accent: '#818CF8', radius: 13, style: 'pill', dark: true },
  { id: 'porcelain_slate_dark', name: ['星夜深蓝', 'Starlight Dark', '星夜ネイビー'], tagline: ['深海藏青 · 低眩光', 'Low-glare deep navy', '深海ネイビー'], bg: '#142035', border: '#2A3D5E', text: '#E5ECF6', label: '#8CA0C0', hBg: '#1F3559', hText: '#FFFFFF', accent: '#60A5FA', radius: 10, style: 'bar', dark: true },
  { id: 'obsidian_ink_dark', name: ['墨曜极黑', 'Obsidian Ink', '黒曜インク'], tagline: ['暗夜纯黑 · 琥珀金', 'Obsidian & amber', '純黒ゴールド'], bg: '#14161B', border: '#2A2E38', text: '#F3F4F6', label: '#9CA3AF', hBg: '#232833', hText: '#FACC15', accent: '#F59E0B', radius: 10, style: 'bar', dark: true },
  { id: 'cyber_neon', name: ['赛博夜霓', 'Cyber Cyan', 'サイバーシアン'], tagline: ['深空暗底 · 霓虹青框', 'Deep space cyan', 'ディープシアン'], bg: '#0C111E', border: '#1E3A5F', text: '#E2E8F0', label: '#7DD3FC', hBg: '#10283D', hText: '#67E8F9', accent: '#22D3EE', radius: 8, style: 'pill', dark: true },
  { id: 'high_contrast', name: ['高对比护眼', 'High Contrast', 'ハイコントラスト'], tagline: ['WCAG AAA 级反差', 'WCAG AAA contrast', 'WCAG AAA 準拠'], bg: '#000000', border: '#FFFFFF', text: '#FFFFFF', label: '#E2E8F0', hBg: '#FDE047', hText: '#000000', accent: '#FDE047', radius: 6, style: 'pill', dark: true },
];

/* 100% Universal Everyday Multilingual Scenarios */
const SCENARIOS = {
  quanpin: {
    mode: '全',
    editor: ['下班以后，', 'After work today, ', '仕事が終わったら、'],
    inline: 'jintianxwuqukandianying',
    preedit: "jin'tian'x'wu'qu'kan'dian'ying",
    fullpy: '[全拼整句 · INT8 神经重排]',
    cands: [{ text: '今天下午去看电影', comment: '' }, { text: '今天下午去看', comment: '' }, { text: '今天下午', comment: '' }, { text: '今天', comment: '' }, { text: '今', comment: '' }],
    hint: [
      '全拼默认开箱即用，44 万+ 词库叠加 11.17 MB 纯 Rust INT8 双向神经重排，长短句首选直出。',
      'Out-of-the-box Quanpin unites 440k+ entries with our 11.17 MB pure-Rust INT8 bidirectional neural reranker.',
      '標準全拼は 44 万語辞書と 11.17 MB 純 Rust INT8 神経再順位を統合し、長文も先頭候補から一発変換します。',
    ],
  },
  japanese: {
    mode: '日',
    kind: 'ja_bunsetsu',
    editor: ['朝の挨拶：', 'Morning note: ', '朝のメモ：'],
    inline: 'kyouhaiitenkidesune',
    clauses: ['今日は', 'いい天気ですね'],
    activeClause: 0,
    preedit: '今日は | いい天気ですね',
    fullpy: '[文節 1/2 · Shift+←/→ 伸縮 · F6–F10]',
    cands: [{ text: '今日は', comment: '文節 1' }, { text: 'きょうは', comment: 'F6 ひら' }, { text: 'キョウハ', comment: 'F7 カタ' }, { text: 'kyouha', comment: 'F10 半英' }],
    mobCands: [{ text: '今日はいい天気ですね' }, { text: '今日はいい天気' }, { text: 'きょうはいい天気' }],
    hint: [
      '72.8 万词形态学 + 2672×2672 品词矩阵：桌面端按空格进入文节切分（Shift+←/→ 伸缩、F6–F10 转假名/罗马字）；移动端切换到「移动键盘」即可预览原生 12 键フリック！',
      '728k morphological entries + 2672×2672 POS matrix: Space enters Desktop Bunsetsu resizing (Shift+Left/Right, F6–F10); toggle Mobile Keyboard above to preview authentic 12-Key Kana Flick!',
      '72.8 万語形態素＋品詞連接行列。PC では文節変換・Shift+←/→ 伸縮・F6〜F10、上部の「モバイル」切替で本格 12キー・フリック入力をプレビューできます。',
    ],
  },
  english: {
    mode: 'EN',
    kind: 'en_3slot',
    editor: ['Project update: ', 'Project update: ', 'プロジェクト連絡：'],
    inline: 'tommorow',
    preedit: 'tommorow',
    fullpy: '[移动端 12 万词三栏纠错 · 99.2% · 桌面保持直通]',
    cands: [{ text: '"tommorow"', comment: '原文' }, { text: 'tomorrow', comment: '智能纠错' }, { text: "tomorrow's", comment: '补全' }],
    hint: [
      '专为 Android / iOS 打造的 12 万词三栏英语引擎（桌面英文维持纯直通）：QWERTY 物理距离加权纠错 99.2%、缩略词 100%、空格纠错后按退格立刻还原原文。',
      '120k Mobile English engine on Android & iOS (desktop stays pure passthrough): 99.2% QWERTY-proximity autocorrect, 100% contractions, instant Backspace undo, and idle context prediction.',
      'Android / iOS 専用の 12 万語英語 3 枠エンジン（PC 英数は完全スルー）：QWERTY 近接補正 99.2%、短縮形 100%、スペース確定直後のバックスペース即戻しに対応。',
    ],
  },
  shuangpin: {
    mode: '双',
    editor: ['早上出门发现，', 'Stepped outside and noticed ', '朝外へ出ると、'],
    inline: 'jktktqhh',
    preedit: "jk'tk'tq'h'h",
    fullpy: "[jin'tian'tian'qi'hen'hao]",
    cands: [{ text: '今天天气很好', comment: '' }, { text: '今天天气', comment: '' }, { text: '今天', comment: '' }, { text: '惊叹', comment: '' }, { text: '金坛', comment: '' }],
    hint: [
      '内置小鹤、自然码、微软、智能 ABC、紫光、拼音加加、国标等全部 8 套主流双拼，末字仅打首字母也能直接补全整句。',
      'All 8 major Shuangpin layouts built in, with trailing-initial sentence completion across every scheme.',
      '小鶴・自然碼・Microsoft など主要 8 種の双拼を標準内蔵し、末尾子音補完も共通対応。',
    ],
  },
  mixed: {
    mode: '中',
    editor: ['技术文档与联络：', 'Docs & contact: ', '資料と連絡先：'],
    inline: 'alex2026',
    preedit: 'alex2026',
    fullpy: '[小键盘数字与网址邮箱模式]',
    cands: [{ text: 'alex2026', comment: '' }, { text: 'alex2026@example.com', comment: '邮箱补全' }, { text: 'alex2026@gmail.com', comment: '邮箱补全' }, { text: 'https://example.org', comment: '网址不入库' }],
    hint: [
      '主键盘与右侧小键盘数字标点均可无缝进入输入框触发网址与邮箱补全，且自动屏蔽入库，绝不写入本地学习词频。',
      'Both main keyboard and numpad digits enter URL/email completion seamlessly while staying strictly excluded from local learning.',
      'メインキーとテンキーの数字・記号がそのままメール/URL 補完へ連動し、学習辞書へは一切保存されません。',
    ],
  },
  special: {
    mode: '特',
    editor: ['正体与拆字示例：', 'Traditional & radicals: ', '台湾正体・部首逆引き：'],
    inline: 'Uhuohuo',
    preedit: "Uhuo'huo",
    fullpy: '[Ctrl+Shift+F 台湾正体 / Shift+U 拆字]',
    cands: [{ text: '炎', comment: '火·火' }, { text: '焱', comment: '火·火·火' }, { text: '軟體工程', comment: '台湾正体' }, { text: '张伟', comment: '人名模式' }, { text: '一百二十五', comment: '中文数词' }],
    hint: [
      'Ctrl+Shift+F 一键切换台湾正体，Shift+U 偏旁拆字反查生僻字，Ctrl+Shift+R 开启人名模式，并完整支持中文数词与量词精准直出。',
      'Ctrl+Shift+F switches to Taiwan Traditional, Shift+U looks up Hanzi by components, Ctrl+Shift+R enters Name Mode, plus crisp numeral decoding.',
      'Ctrl+Shift+F の台湾正体、Shift+U の部首逆引き、Ctrl+Shift+R の人名モード、正確な漢数字変換を標準搭載。',
    ],
  },
  ai: {
    mode: 'AI',
    editor: ['三语混输：', 'Trilingual AI: ', '日中英混在：'],
    inline: 'jintian de demo yijing fa gei tokyo team le otsukaresamadeshita',
    preedit: 'jintian de demo yijing fa gei tokyo team le otsukaresamadeshita',
    fullpy: '[按需私有 AI · 中/英/日三语混输 · 离机前 PII 脱敏]',
    cands: [
      { text: '今天的 Demo 已经发给 Tokyo team 了，お疲れ様でした', comment: 'AI 三语优选' },
      { text: '今天的 demo 已经发给 Tokyo team 了，お疲れ様', comment: '' },
    ],
    hint: [
      '支持在设置中心一键下载并部署 7 款 0.8B–9B 开源本机离线 AI（免装 Ollama/Python，按硬件自动推荐并支持 GPU 加速），也可手动接入自托管或 OpenAI 兼容网关；默认关闭，按 Tab 显式触发。',
      '1-click download & deploy 7 open-weight local AI models (0.8B–9B, zero Ollama/Python, GPU-accelerated) right inside Settings, or plug in any OpenAI-compatible gateway; off by default until you press Tab.',
      '設定画面から 7 種のローカル AI（0.8B〜9B・Ollama不要・GPU加速）をワンクリック導入、または自ホスト API 接続が可能。初期オフ・Tab 押下時のみ動作します。',
    ],
  },
};

const EXTRA_DICTS = [
  ['化学词库', 'huaxue', 'CC-BY-4.0'],
  ['医学词库', 'yixue', 'CC-BY-4.0'],
  ['药品词库', 'yaopin', 'CC-BY-4.0'],
  ['动植物物种词库', 'wuzhong', 'CC-BY-4.0'],
  ['诗词大全词库', 'shici', 'CC-BY-4.0'],
  ['国内方言词库', 'fangyan', 'CC-BY-4.0'],
  ['台风命名词库', 'taifeng', 'CC-BY-4.0'],
  ['中外名人与人物全库', 'mingren', 'CC-BY-4.0'],
  ['文娱演艺与流行人物热词', 'yiren', 'CC-BY-4.0'],
  ['全量地名与行政区划词库', 'diming', 'CC-BY-4.0'],
  ['维基百科专有名词', 'zhwiki', 'Unlicense'],
  ['维基词典中文词库', 'zhwiktionary', 'Unlicense'],
  ['中文网络流行语', 'web_slang', 'Unlicense'],
  ['清华 IT / 计算机词库', 'thuocl_it', 'MIT'],
  ['清华财经金融词库', 'thuocl_caijing', 'MIT'],
  ['清华法律词库', 'thuocl_law', 'MIT'],
  ['清华成语俗语词库', 'thuocl_chengyu', 'MIT'],
  ['清华历史名人词库', 'thuocl_lishi', 'MIT'],
  ['清华中国地名词库', 'thuocl_diming', 'MIT'],
  ['清华饮食美食词库', 'thuocl_food', 'MIT'],
  ['清华汽车交通词库', 'thuocl_car', 'MIT'],
  ['清华动物博物词库', 'thuocl_animal', 'MIT'],
  ['清华医学健康词库', 'thuocl_medical', 'MIT'],
];

const WORKFLOWS = {
  common: {
    chrome: ['星语设置中心 · 多语言方案与快捷键', 'XingYu Studio — Multilingual & Hotkeys', 'XingYu Studio — 多言語・ショートカット'],
    title: ['中/繁/英/日全功能一键热切，全端自由改键', 'Full CN/TW/EN/JP switching with custom hotkeys', '中・繁・英・日の即時切替と自由なショートカット'],
    desc: [
      '一套纯 Rust 核心原生统一全拼、8 套主流双拼、台湾正体与 72.8 万词形态学日语（桌面文节切分 + 移动 12 键フリック）；Windows 与 macOS 均支持自由定制快捷键，升级后免重启生效。',
      'One pure-Rust core unifies Quanpin, 8 Shuangpin schemes, Taiwan Traditional, and 728k morphological Japanese (Desktop Bunsetsu + Mobile 12-key Flick) with customizable hotkeys and hot-swap upgrades.',
      '純 Rust コアで全拼・8種双拼・台湾正体・72.8万語日本語（PC 文節＋モバイル 12キーフリック）を統一。カスタムショートカットと再起動不要ホット更新に対応。',
    ],
    spec1: ['全拼 / 8 套双拼 · 72.8 万词日语（文节 & 12 键フリック）· 12 万词移动英语三栏', 'Quanpin / 8 SP · 728k JP (Bunsetsu & Flick) · 120k Mobile EN', '全拼・8種双拼・72.8万語日本語・12万語モバイル英語'],
    spec2: ['Windows 永久 Shim 免重启热更新 · macOS Universal2 双态模板图标', 'Windows hot-swap Shim · macOS Universal2 dual-state icons', 'Windows 再起動不要更新・macOS 公証 Universal2'],
    spec3: ['桌面英文纯直通兼容终端与 IDE，移动端智能三栏纠错与退格撤回', 'Pure passthrough EN on desktop for coding; 3-slot autocorrect on mobile', 'PC 英数はコーディング向け完全スルー・モバイルは 3 枠補正'],
  },
  appearance: {
    chrome: ['星语设置中心 · 外观与悬浮栏', 'XingYu Studio — Appearance & Floating Bar', 'XingYu Studio — 外観とテーマ'],
    title: ['13 套内置主题与 1:1 实时预览', '13 built-in themes with 1:1 live preview', '13 種の内蔵テーマと 1:1 リアルタイムプレビュー'],
    desc: [
      '覆盖青瓷浅蓝、雾霭纯白、宣纸朱印、星夜深蓝与 WCAG AAA 高对比共 13 套主题，支持微调圆角、字重、间距并 1:1 实时同步至原生候选窗与文节高亮样式。',
      'Thirteen light, dark, paper, and WCAG AAA high-contrast skins with live tuning of radius, typography, and spacing synced 1:1 to native candidate windows and Bunsetsu underlines.',
      '青磁ブルー・純白・和紙・星夜ダーク・WCAG AAA 高コントラストまで 13 種を内蔵。微調整が即座に候補窓と文節ハイライトへ反映されます。',
    ],
    spec1: ['跟随系统深浅色自动切换 · 保存个人自定义配色方案', 'Follows OS Light/Dark appearance · Save custom skin presets', 'OS 外観連動・カスタム配色保存'],
    spec2: ['悬停候选词一键置顶、隐去或恢复默认排序', 'Hover any candidate to pin, hide, or reset ordering', '候補ホバーで固定・非表示・初期化'],
    spec3: ['全屏专注与游戏场景自动隐藏悬浮状态条，零打扰', 'Auto-hides floating status bar in fullscreen apps', '全画面アプリ時はフローティングバーを自動非表示'],
  },
  dict: {
    chrome: ['星语设置中心 · 词库、自进化与 E2EE 同步', 'XingYu Studio — Dicts, Evolution & E2EE', 'XingYu Studio — 辞書・自己進化・E2EE'],
    title: ['23 套开源专业词库、本地自进化与 E2EE 同步', '23 open-source dicts, self-evolution & E2EE sync', '23 種の専門辞書・自己進化・E2EE 同期'],
    desc: [
      '按需装卸 23 套商业合规开源专业词库，支持四端本地导入自定义词表；随时查看本地自我进化词条、单条精准遗忘或手动触发零账号四端 E2EE 同步。',
      'Install 23 commercial-safe open-source specialty dicts on demand or import local wordlists across all 4 platforms. Inspect self-evolution stats, forget single entries, or trigger zero-account E2EE sync.',
      '23 種の専門辞書を任意導入でき、全 4 端末でローカル辞書取込に対応。自己進化の個別忘却や登録不要 E2EE 同期も一画面で完結。',
    ],
    spec1: ['23 套开源词库（CC-BY-4.0 / Unlicense / MIT）+ .dict.yaml / .txt / .tsv 导入', '23 open-source dicts + local .dict.yaml / .txt / .tsv import', '23 種の専門辞書＋ローカル辞書インポート'],
    spec2: ['本地自我进化隔离只读上下文与敏感词，随时单条遗忘或一键清空', 'Local self-evolution isolates read-only context & secrets, forgettable anytime', 'ローカル自己進化は機密＆読取文脈除外済・個別忘却対応'],
    spec3: ['零账号四端 E2EE 同步（文件夹 / WebDAV / 局域网），默认关闭', 'Opt-in zero-account E2EE sync (Folder / WebDAV / LAN)', '登録不要 4 端末 E2EE 同期（初期オフ・手動実行）'],
  },
  ai: {
    chrome: ['星语设置中心 · 一键本机 AI 与双轨离线语音', 'XingYu Studio — Local AI & Dual-Track Voice', 'XingYu Studio — 本機 AI・二系統オフライン音声'],
    title: ['一键部署本机 AI × 双轨离线语音听写，安装包零膨胀', '1-click Local AI & zero-bloat Dual-Track Offline Voice', 'ワンクリック本機 AI ＆ ゼロ肥大の二系統オフライン音声'],
    desc: [
      '免装 Ollama / Python，按硬件一键部署 7 款 0.8B–9B 离线本机 AI；同步内置三端双轨离线语音听写——基础单语极速（中 95 MB / 英 29 MB / 日 46 MB）与 AI 三语 22 方言（含大陆普通话/台湾国语三层自适应与手机 0 MB 局域网中继）独立开关，全程 SHA-256 校验。',
      'Zero Ollama or Python required: 1-click deploy 7 offline local AI models (0.8B–9B), paired with Dual-Track Offline Voice across Windows, macOS & Android — tiny monolingual models (29–95 MB) plus a separate AI Mixed & 22-dialect track with Mainland/Taiwan auto-routing and 0 MB phone-to-PC LAN Relay.',
      'Ollama・Python 不要の 7 種オフライン本機 AI ワンクリック導入に加え、3 端末共通の二系統オフライン音声入力を搭載。単言語軽量モデル（29〜95 MB）と独立 AI 混在・22 方言・大陸/台湾華語自動判定（スマホ 0 MB LAN 中継対応）を SHA-256 検証付きで安全管理。',
    ],
    spec1: ['7 款文本 AI（0.8B–9B）+ 双轨语音（单语 29–95 MB / AI 三语 22 方言 158 MB–2.35 GB）', '7 text AI models (0.8B–9B) + Dual-Track Voice (29–95 MB Base / 158 MB–2.35 GB AI)', 'テキスト AI 7 種＋二系統音声（単言語 29〜95 MB／AI 混在 158 MB〜2.35 GB）'],
    spec2: ['国内加速镜像 + 断点续传 + SHA-256 强校验 · Vulkan / Metal GPU 加速与首帧预热', 'Mirror fallback · Resumable SHA-256 downloads · Vulkan / Metal GPU & warmup', '高速ミラー切替・レジューム＆SHA-256 検証・Vulkan/Metal GPU 加速'],
    spec3: ['127.0.0.1 隔离 + 随机 Bearer 令牌 · 手机 0 MB 局域网中继 · 一键停服删模型', '127.0.0.1 isolation + random Bearer auth · 0 MB LAN Relay · 1-click cleanup', '127.0.0.1 隔離＋ランダムトークン・0 MB LAN 中継・ワンクリック完全削除'],
  },
};

const WORKFLOW_PANELS = {
  common: {
    nav: 0,
    head: ['多语言方案与快捷键', 'Multilingual & Hotkeys', '多言語・ショートカット'],
    badge: ['纯 Rust 自研内核', 'Pure-Rust Core', '純 Rust コア'],
    rows: [
      { t: ['中文方案（简中 / 台湾正体）', 'Chinese (SC / Taiwan Trad)', '中国語（簡体・台湾正体）'], s: ['全拼默认开箱即用，内置 8 套主流双拼与 11 组模糊音', 'Quanpin + 8 built-in Shuangpin schemes + 11 fuzzy pairs', '全拼＋8種の双拼＋11組あいまい音を内蔵'], chip: ['全拼 / 8 双拼', 'Quanpin / 8 SP', '全拼 / 8双拼'] },
      { t: ['全功能日语（72.8 万词形态学）', 'Full Japanese (728k Morph)', 'フル日本語（72.8万語）'], s: ['桌面文节切分 & Shift+←/→ 伸缩 · 移动原生 12 键フリック', 'Desktop Bunsetsu & F6–F10 · Mobile 12-Key Kana Flick', 'PC 文節伸縮＆F6〜F10・モバイル 12キーフリック'], on: true },
      { t: ['移动端全功能英语（12 万词三栏）', 'Mobile English (120k 3-Slot)', 'モバイル英語（12万語3枠）'], s: ['99.2% 错拼纠错 · 空格纠错退格秒撤 · 桌面保持纯直通', '99.2% autocorrect · Backspace undo · Pure passthrough on PC', '99.2% 自動補正・即戻し・PC 英数は完全スルー'], on: true },
      { t: ['全端自定义快捷键 & 热更新核心', 'Custom Hotkeys & Hot-Swap Core', 'カスタムキー＆ホット更新'], s: ['Shift 切中英 · 独立 Caps Lock · Windows 旧窗口免重启生效', 'Shift CN/EN · Independent Caps · No-restart Windows upgrades', 'Shift 切替・独立 Caps Lock・再起動不要アップデート'], chip: ['Shift · Caps', 'Shift · Caps', 'Shift · Caps'] },
    ],
  },
  appearance: {
    nav: 1,
    head: ['外观、主题与悬浮栏', 'Appearance & Floating Bar', '外観・テーマ・ステータスバー'],
    badge: ['13 套内置主题', '13 Built-in Skins', '13 種内蔵テーマ'],
    rows: [
      { t: ['默认主题风格', 'Active Theme', '適用テーマ'], s: ['青瓷浅蓝（品牌蓝白），支持跟随系统深浅色自动切换', 'Porcelain Blue default; auto-follows OS light/dark mode', '青磁ブルー標準・OS 外観自動連動'], chip: ['青瓷浅蓝', 'Porcelain Blue', '青磁ブルー'] },
      { t: ['候选窗 1:1 实时预览', '1:1 Live Candidate Preview', '1:1 リアルタイムプレビュー'], s: ['字号、圆角、文节高亮与边框样式修改后毫秒同步', 'Typography, radius & Bunsetsu highlights sync instantaneously', 'サイズ・角丸・文節ハイライトを即時反映'], on: true },
      { t: ['候选项悬停快捷操作', 'Hover Pin & Hide Controls', 'ホバー固定・非表示'], s: ['一键置顶常用词、隐去误选词或恢复默认排序', 'Pin favorites, hide unwanted candidates, or reset anytime', '固定・非表示・初期化をワンクリックで'], on: true },
      { t: ['全屏专注自动隐藏悬浮条', 'Auto-Hide in Fullscreen Apps', '全画面時の自動非表示'], s: ['全屏观影、演示或游戏场景零打扰', 'Zero distraction in fullscreen presentations & games', '全画面表示やゲーム時に自動で非表示'], on: true },
    ],
  },
  dict: {
    nav: 2,
    head: ['词库、本地自进化与 E2EE 同步', 'Dictionaries, Evolution & E2EE', '辞書・自己進化・E2EE 同期'],
    badge: ['100% 离线零遥测', '100% Offline', '完全オフライン'],
    rows: [
      { t: ['零拷贝四合一语言包与 INT8 神经重排', 'Zero-Copy Packs & INT8 Rerank', 'ゼロコピー辞書＆INT8 再順位'], s: ['XYLM 中文 + XYJA 日语 + XYEN 英语 + 11.17 MB INT8，零脏堆内存', 'XYLM + XYJA + XYEN + 11.17 MB INT8 · Zero dirty heap bloat', '日中英ゼロコピー辞書＋11.17 MB INT8・常駐 4.91 MB'], on: true },
      { t: ['本地自我进化管理', 'On-Device Self-Evolution', 'ローカル自己進化管理'], s: ['严格隔离密码/OTP/只读上下文 · 支持单条遗忘与一键清空', 'Isolates secrets/OTP/read-only context · Forget or clear anytime', '機密・OTP・読取文脈除外・個別忘却＆全消去'], chip: ['单条遗忘 / 清空', 'Forget / Clear', '個別忘却 / 初期化'] },
      { t: ['23 套开源专业词库 + 本地导入', '23 Open-Source Dicts + Import', '23 種専門辞書＋ローカル取込'], s: ['支持 .dict.yaml / .txt / .tsv，纯词表自动注音', 'Install on demand or import .dict.yaml / .txt / .tsv', '任意追加＆標準形式インポート対応'], chip: ['23 套可选', '23 Available', '23 種対応'] },
      { t: ['零账号四端 E2EE 双向同步', 'Zero-Account 4-Platform E2EE', '登録不要 4 端末 E2EE 同期'], s: ['Argon2id + AES-256-GCM · 文件夹 / WebDAV / 局域网', 'Argon2id + AES-256-GCM · Folder / WebDAV / LAN', 'Argon2id + AES-256-GCM・手動実行'], on: false },
    ],
  },
  ai: {
    nav: 3,
    head: ['一键本机 AI 与双轨离线语音（100% 离线）', 'Local AI & Dual-Track Voice (100% Offline)', '本機 AI・二系統オフライン音声（完全オフライン）'],
    badge: ['按需校验 · 安装包零膨胀', 'On-Demand · Zero Bloat', 'オンデマンド・肥大ゼロ'],
    rows: [
      { t: ['一键本机 AI（7 款 0.8B–9B 开源模型）', '1-Click Local AI (7 Open Models)', 'ワンクリック本機 AI（7 種）'], s: ['自动检测内存/显存推荐档位，免装 Ollama，Vulkan / Metal 加速', 'Auto RAM/VRAM fit recommendation · Vulkan / Metal GPU acceleration', 'メモリ/VRAM 自動判定・Ollama 不要・Vulkan/Metal 加速'], chip: ['推荐 4B (2.66 GB)', 'Rec: 4B (2.66 GB)', '推奨 4B (2.66 GB)'] },
      { t: ['轨道 A · 基础单语极速听写（独立开关）', 'Track A · Base Monolingual Voice', 'トラック A・単言語超軽量音声'], s: ['按中/英/日模式自动切换极小带标点模型（95 / 29 / 46 MB），零独显', 'Auto-follows CN/EN/JA mode with tiny punctuated models (95/29/46 MB)', '日中英モードに自動追従（中 95 / 英 29 / 日 46 MB・句読点付）'], on: true },
      { t: ['轨道 B · AI 三语混输 + 22 方言 + 两岸自适应', 'Track B · AI Mixed + 22 Dialects + CN/TW', 'トラック B・AI 混在＋22 方言＋華語自動判定'], s: ['Qwen3-ASR GPU 122–622 ms 实测 · 自动区分大陆简体与台湾正体（s2twp）', 'Qwen3-ASR GPU 122–622 ms live · 3-layer Mainland/Taiwan auto-routing', 'Qwen3-ASR GPU 実測 122〜622 ms・大陸簡体/台湾正体 3 層自動判定'], chip: ['158 MB – 2.35 GB', '158 MB – 2.35 GB', '158 MB – 2.35 GB'] },
      { t: ['手机 0 MB 局域网中继 & 实时进度条自更新', '0 MB LAN Voice Relay & Progress Updater', 'スマホ 0 MB LAN 中継＆進捗付自動更新'], s: ['Android 手机零占用直连自家电脑 1.7B 旗舰引擎 · 三端自更新实时进度条', 'Phone taps desktop 1.7B engine via Bearer LAN relay · Live progress updater', 'スマホから PC の 1.7B へ 0 MB 直結・3 端末リアルタイム更新進捗'], on: true },
    ],
  },
};

let lang = 'zh';
let themeMode = 'light';
let heroDeskMode = 'mixed';
let heroMobMode = 'cn';
let activeBench = 'desktop';
let benchExpanded = false;
let activeScenario = 'ai';
let activeDeviceView = 'desktop';
let activeSkinId = 'porcelain_slate_light';
let activeFeature = 'common';
let hydratedTag = 'v1.4.0';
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

function renderHeroShowcase() {
  const idx = langIdx();
  const deskBody = $('#hero-desktop-body');
  const badge = $('#hd-ime-badge');
  if (deskBody) {
    if (heroDeskMode === 'ja') {
      if (badge) badge.textContent = 'あ';
      deskBody.innerHTML = `
        <p class="hd-doc-muted">${['72.8 万词形态学全功能日语 · 桌面文节切分（0.11 ms）', '728k-entry morphological Japanese · Desktop Bunsetsu (0.11 ms)', '72.8万語形態素フル日本語 · デスクトップ文節変換（0.11 ms）'][idx]}</p>
        <p class="hd-doc-line">
          <span>${['出張メモ：', 'Travel note: ', '出張メモ：'][idx]}</span><span class="hd-clause active">今日は</span><span class="hd-clause">いい天気ですね</span><span class="hd-caret" aria-hidden="true"></span>
        </p>
        <div class="hd-cand-window">
          <div class="hd-cand-top">
            <span class="hd-cand-py"><span class="hd-cl-pill">今日は</span><span class="hd-cl-rest">いい天気ですね</span></span>
            <span class="hd-cand-tags">
              <span>${['Shift+←/→ 伸缩文节 · F6–F10', 'Shift+←/→ Resize · F6–F10', 'Shift+←/→ 伸縮 · F6–F10'][idx]}</span>
              <span class="hd-cand-mode">${['文節 1/2', 'Clause 1/2', '文節 1/2'][idx]}</span>
            </span>
          </div>
          <div class="hd-cand-row">
            <span class="hd-cand active"><em>1</em>今日は</span>
            <span class="hd-cand"><em>2</em>きょうは</span>
            <span class="hd-cand"><em>3</em>キョウハ</span>
            <span class="hd-cand"><em>4</em>kyouha</span>
          </div>
        </div>
        <div class="hd-spec-strip">
          <div>
            <strong>${['超越系统原生日语', 'Beats Native JP IME', '標準 IME を上回る精度'][idx]}</strong>
            <span>${['金标 +8.4% · 日常 +12.5% · 27.5× 提速', 'Gold +8.4% · Everyday +12.5% · 27.5× faster', '評価集 +8.4% · 日常 +12.5% · 27.5× 高速'][idx]}</span>
          </div>
          <div>
            <strong>${['四端零拷贝形态学引擎', '4-Platform Zero-Copy', '4 端末ゼロコピー'][idx]}</strong>
            <span>${['728,656 词条 · 2672×2672 品词矩阵', '728,656 entries · 2672×2672 POS matrix', '728,656 語 · 2672×2672 品詞行列'][idx]}</span>
          </div>
        </div>`;
    } else {
      if (badge) badge.textContent = '星';
      deskBody.innerHTML = `
        <p class="hd-doc-muted">${['纯 Rust 从零自研 · 多语言混输 · 11.17 MB INT8 端侧重排', 'Pure Rust from scratch · Multilingual · 11.17 MB INT8 rerank', '純 Rust 独自開発 · 多言語混在 · 11.17 MB INT8 再順位'][idx]}</p>
        <p class="hd-doc-line">
          <span>${['今天上午已经把 ', 'This morning we shipped ', '今朝のうちに '][idx]}</span><span class="hd-inline-comp">RustheSwiftdejiekou</span><span class="hd-caret" aria-hidden="true"></span>
        </p>
        <div class="hd-cand-window">
          <div class="hd-cand-top">
            <span class="hd-cand-py">Rust'he'Swift'de'jie'kou</span>
            <span class="hd-cand-tags">
              <span>${['INT8 神经重排 · < 1 ms', 'INT8 Rerank · < 1 ms', 'INT8 再順位 · < 1 ms'][idx]}</span>
              <span class="hd-cand-mode">${['全拼 / 混输', 'CN+EN', '中英混在'][idx]}</span>
            </span>
          </div>
          <div class="hd-cand-row">
            <span class="hd-cand active"><em>1</em>Rust和Swift的接口</span>
            <span class="hd-cand"><em>2</em>Rust和Swift的</span>
            <span class="hd-cand"><em>3</em>Rust和Swift</span>
            <span class="hd-cand"><em>4</em>Rust</span>
          </div>
        </div>
        <div class="hd-spec-strip">
          <div>
            <strong>${['纯 Rust 独立自研路线', 'Pure-Rust From Scratch', '純 Rust 独自開発路線'][idx]}</strong>
            <span>${['非第三方框架换壳 · 贯通 Win / Mac / Android / iOS', 'Not a wrapper · Win / Mac / Android / iOS', 'ラッパー不要 · Win / Mac / Android / iOS'][idx]}</span>
          </div>
          <div>
            <strong>${['零账号四端 E2EE 同步', 'Zero-Account E2EE', '登録不要 E2EE 同期'][idx]}</strong>
            <span>${['Argon2id + AES-256-GCM · 零广告零遥测', 'Argon2id + AES-256-GCM · Zero telemetry', 'Argon2id + AES-256-GCM · 広告計測ゼロ'][idx]}</span>
          </div>
        </div>`;
    }
  }

  const mobPhone = $('#hero-mobile-phone');
  const mobCap = $('#hero-mobile-caption');
  if (mobPhone) {
    const statusHtml = `<div class="hm-status" aria-hidden="true"><span>09:41</span><span class="hm-island"></span><span>5G</span></div>`;
    if (heroMobMode === 'ja') {
      mobPhone.innerHTML = `
        ${statusHtml}
        <div class="hm-chat">
          <div class="hm-bubble incoming">週末の京都旅行、新幹線の予約できた？</div>
          <div class="hm-bubble outgoing">はい、午前中の便を押さえました！</div>
          <div class="hm-input-bar">きょうはいい<span class="hm-preedit">てんきですね</span><span class="hm-caret" aria-hidden="true"></span></div>
        </div>
        <div class="hm-keyboard" aria-hidden="true">
          <div class="hm-cand-strip">
            <span class="hm-c active">今日はいい天気ですね</span>
            <span class="hm-c">今日はいい天気</span>
            <span class="hm-chev">⌄</span>
          </div>
          <div class="hm-flick">
            <span class="hf fn">戻す</span><span class="hf">あ</span><span class="hf hot">か<em>きくけこ</em></span><span class="hf">さ</span><span class="hf fn">⌫</span>
            <span class="hf fn">←</span><span class="hf">た</span><span class="hf">な</span><span class="hf">は</span><span class="hf fn">空白</span>
            <span class="hf fn">→</span><span class="hf">ま</span><span class="hf">や</span><span class="hf">ら</span><span class="hf fn">英字</span>
            <span class="hf fn">123</span><span class="hf fn">゛゜小</span><span class="hf">わ</span><span class="hf">、。</span><span class="hf ret">確定</span>
          </div>
        </div>`;
      if (mobCap) mobCap.textContent = [
        '原生 12 キー・フリック入力（五瓣十字滑行 + ゛゜小 循环）· 72.8 万词',
        'Authentic 12-Key Japanese Kana Flick (5-petal preview + dakuten cycling)',
        '本格 12キー・フリック入力（5方向プレビュー＋濁点/小文字切替）',
      ][idx];
    } else if (heroMobMode === 'en') {
      mobPhone.innerHTML = `
        ${statusHtml}
        <div class="hm-chat">
          <div class="hm-bubble incoming">Can we finalize the release notes today?</div>
          <div class="hm-bubble outgoing">Sure, I don't see any blockers at all.</div>
          <div class="hm-input-bar">Let's ship it <span class="hm-preedit">tommorow</span><span class="hm-caret" aria-hidden="true"></span></div>
        </div>
        <div class="hm-keyboard" aria-hidden="true">
          <div class="hm-en-bar">
            <span class="hm-es lit">"tommorow"</span>
            <span class="hm-es mid">tomorrow</span>
            <span class="hm-es">tomorrow's</span>
          </div>
          <div class="hm-keys">
            <div class="hm-row"><span>q</span><span>w</span><span>e</span><span>r</span><span>t</span><span>y</span><span>u</span><span>i</span><span>o</span><span>p</span></div>
            <div class="hm-row r2"><span>a</span><span>s</span><span>d</span><span>f</span><span>g</span><span>h</span><span>j</span><span>k</span><span>l</span></div>
            <div class="hm-row"><span class="fn">⇧</span><span>z</span><span>x</span><span>c</span><span>v</span><span>b</span><span>n</span><span>m</span><span class="fn">⌫</span></div>
            <div class="hm-row"><span class="fn w1">123</span><span class="sp">space</span><span class="ai-key">AI</span><span class="ret">return</span></div>
          </div>
        </div>`;
      if (mobCap) mobCap.textContent = [
        '系统级三栏英语建议条 · 99.2% 纠错 · 空格纠错支持退格即时撤回',
        'Native 3-slot English bar · 99.2% autocorrect · Instant Backspace undo',
        '純正 3 枠英語サジェストバー · 99.2% 自動補正 · バックスペース即戻し',
      ][idx];
    } else {
      mobPhone.innerHTML = `
        ${statusHtml}
        <div class="hm-chat">
          <div class="hm-bubble incoming">${['周末天气不错，下午去公园散步吗？', 'Weather looks great—walk in the park?', '週末は晴れそうですね、公園へ行きませんか？'][idx]}</div>
          <div class="hm-bubble outgoing">${['好呀，正好顺路买杯咖啡', 'Sounds good, coffee on the way!', 'いいですね、コーヒーも買いましょう'][idx]}</div>
          <div class="hm-input-bar"><span>${['我们两点在', 'Meet at two ', '2時に'][idx]}</span><span class="hm-preedit">nmenk</span><span class="hm-caret" aria-hidden="true"></span></div>
        </div>
        <div class="hm-keyboard" aria-hidden="true">
          <div class="hm-cand-strip">
            <span class="hm-c active">南门口</span>
            <span class="hm-c">南门</span>
            <span class="hm-c">难</span>
            <span class="hm-c">男</span>
            <span class="hm-chev">⌄</span>
          </div>
          <div class="hm-keys">
            <div class="hm-row"><span>q</span><span>w</span><span>e</span><span>r</span><span>t</span><span>y</span><span class="hot">u</span><span class="hot">i</span><span class="hot">o</span><span>p</span></div>
            <div class="hm-row r2"><span>a</span><span>s</span><span>d</span><span>f</span><span>g</span><span>h</span><span>j</span><span>k</span><span>l</span></div>
            <div class="hm-row"><span class="fn">⇧</span><span>z</span><span>x</span><span>c</span><span>v</span><span>b</span><span>n</span><span>m</span><span class="fn">⌫</span></div>
            <div class="hm-row"><span class="fn w1">123</span><span class="sp">${['空格', 'space', '空白'][idx]}</span><span class="ai-key">AI</span><span class="ret">${['发送', 'Send', '送信'][idx]}</span></div>
          </div>
        </div>`;
      if (mobCap) mobCap.textContent = [
        '系统级单行顶栏 + < 0.05 ms 动态 26 键隐形触控热区 · 领先原生 +27.55%',
        'System-grade single-row bar + < 0.05 ms adaptive 26-key hitboxes (+27.55%)',
        'システム級単行バー ＋ 0.05ms 未満の動的 26 キー熱区（標準比 +27.55%）',
      ][idx];
    }
  }

  document.querySelectorAll('[data-hero-desk]').forEach((b) => {
    b.setAttribute('aria-pressed', String(b.dataset.heroDesk === heroDeskMode));
  });
  document.querySelectorAll('[data-hero-mob]').forEach((b) => {
    b.setAttribute('aria-pressed', String(b.dataset.heroMob === heroMobMode));
  });
}

function renderBenchmarks() {
  const idx = langIdx();
  const ds = BENCH_DATASETS[activeBench] || BENCH_DATASETS.desktop;

  const kpisEl = $('#bench-kpis');
  if (kpisEl) {
    kpisEl.innerHTML = ds.kpis.map((k) => `
      <div class="bk-item">
        <span class="bk-lbl">${k.lbl[idx]}</span>
        <span class="bk-val">${k.val}</span>
        <span class="bk-sub">${k.sub[idx]}</span>
      </div>
    `).join('');
  }

  const rows = (ds.expandable && !benchExpanded) ? ds.rows.slice(0, 6) : ds.rows;
  const barsEl = $('#bench-bars');
  if (barsEl) {
    barsEl.innerHTML = rows.map((r) => `
      <div class="bbar-row">
        <div class="bbar-name">${r.name[idx]}<span class="bbar-n">${r.n}</span></div>
        <div class="bbar-tracks">
          <div class="bbar-track-line">
            <div class="bbar-bg"><div class="bbar-fill xy" style="inline-size:${Math.max(2, r.xy)}%"></div></div>
            <span class="bbar-pct">${r.xy.toFixed(r.xy % 1 === 0 ? 1 : 2)}%</span>
          </div>
          <div class="bbar-track-line">
            <div class="bbar-bg"><div class="bbar-fill base" style="inline-size:${Math.max(2, r.base)}%"></div></div>
            <span class="bbar-pct muted">${r.base.toFixed(r.base % 1 === 0 ? 1 : 2)}%</span>
          </div>
        </div>
        <div class="bbar-delta-wrap">
          <span class="bbar-delta${r.pos ? '' : ' neutral'}">${r.delta}</span>
          <span class="bbar-cacc">${r.cacc}</span>
        </div>
      </div>
    `).join('');
  }

  const expBtn = $('#bench-expand-btn');
  if (expBtn) {
    expBtn.hidden = !ds.expandable;
    if (ds.expandable) {
      expBtn.textContent = benchExpanded
        ? ['收起至核心 6 类场景', 'Show top 6 categories', '主要 6 分類のみ表示'][idx]
        : ['展开全部 12 类细分（含日常口语与专名实况）', 'Show all 12 categories (incl. casual chat & entities)', '全 12 分類をすべて表示（口語・固有名詞含む）'][idx];
    }
  }

  document.querySelectorAll('#bench-tabs [role="tab"]').forEach((t) => {
    const sel = t.dataset.bench === activeBench;
    t.setAttribute('aria-selected', String(sel));
    t.tabIndex = sel ? 0 : -1;
  });
}

function renderDicts() {
  const grid = $('#dict-grid');
  if (!grid) return;
  grid.innerHTML = EXTRA_DICTS.map(([name, id, lic]) => `
    <div class="dict-pill-card">
      <div class="dict-pill-head">
        <strong>${name}</strong>
        <span class="dict-pill-lic">${lic}</span>
      </div>
      <span class="dict-pill-id">${id}</span>
    </div>
  `).join('');
}

function renderSkins() {
  const idx = langIdx();
  const grid = $('#skin-grid');
  if (!grid) return;
  grid.innerHTML = SKINS.map((s) => `
    <button type="button" class="skin-chip" data-skin="${s.id}" aria-pressed="${s.id === activeSkinId}">
      <span class="skin-swatch" style="background:${s.bg};--sw-accent:${s.accent};"></span>
      <span>${s.name[idx]}</span>
    </button>
  `).join('');
  grid.querySelectorAll('.skin-chip').forEach((btn) => {
    btn.addEventListener('click', () => {
      activeSkinId = btn.dataset.skin;
      renderSkins();
      renderPlayground();
    });
  });
  const cur = SKINS.find((x) => x.id === activeSkinId) || SKINS[0];
  const meta = $('#skin-current-meta');
  if (meta) meta.textContent = `${cur.name[idx]} · ${cur.tagline[idx]}`;
}

function renderPlayground() {
  const idx = langIdx();
  const sc = SCENARIOS[activeScenario] || SCENARIOS.quanpin;
  const sk = SKINS.find((x) => x.id === activeSkinId) || SKINS[0];

  $('#mock-editor-text').textContent = sc.editor[idx];
  const inlineEl = $('#mock-inline-preedit');
  if (sc.kind === 'ja_bunsetsu' && activeDeviceView === 'desktop') {
    inlineEl.innerHTML = `<span class="hd-clause active">${sc.clauses[0]}</span><span class="hd-clause">${sc.clauses[1]}</span>`;
  } else {
    inlineEl.textContent = sc.inline;
  }
  $('#stage-hint').textContent = sc.hint[idx];

  const imeWin = $('#ime-preview');
  const mobSim = $('#mobile-preview');
  const isMob = activeDeviceView === 'mobile';
  imeWin.hidden = isMob;
  mobSim.hidden = !isMob;

  if (!isMob) {
    imeWin.style.background = sk.bg;
    imeWin.style.border = `1.5px solid ${sk.border}`;
    imeWin.style.borderRadius = `${sk.radius}px`;
    imeWin.style.padding = '14px 18px';
    imeWin.style.color = sk.text;
    imeWin.style.boxShadow = sk.dark
      ? '0 22px 44px -18px rgb(0 0 0 / 0.52)'
      : '0 18px 38px -20px rgb(12 23 43 / 0.22)';

    const preEl = $('#ime-preedit');
    if (sc.kind === 'ja_bunsetsu') {
      preEl.innerHTML = `<span style="background:${sk.hBg};color:${sk.hText};padding:2px 7px;border-radius:6px;border-bottom:2.5px solid ${sk.accent};margin-inline-end:4px;">${sc.clauses[0]}</span><span style="border-bottom:1.5px solid ${sk.label};padding-bottom:1px;">${sc.clauses[1]}</span>`;
    } else {
      preEl.textContent = sc.preedit;
    }
    $('#ime-fullpy').textContent = sc.fullpy;
    $('#ime-fullpy').style.color = sk.label;
    $('#ime-mode-badge').textContent = sc.mode;
    $('#ime-mode-badge').style.color = sk.accent;
    $('#ime-divider').style.background = sk.border;

    const styleClass = sk.style === 'bar' ? 'style-bar' : sk.style === 'underline' ? 'style-underline' : '';
    const activeIdx = sc.kind === 'en_3slot' ? 1 : 0;
    $('#ime-cands').innerHTML = sc.cands.map((c, i) => `
      <span class="ime-cand${i === activeIdx ? ` is-active ${styleClass}` : ''}"
        style="${i === activeIdx
          ? `background:${sk.hBg};color:${sk.hText};border-radius:${Math.max(4, sk.radius - 3)}px;font-weight:700;--cand-accent:${sk.accent};`
          : `color:${sk.text};`}">
        <span class="ime-cand-idx" style="color:${i === activeIdx ? (sk.hText === '#FFFFFF' ? '#FFFFFF' : sk.accent) : sk.label};">${i + 1}</span>
        <span>${c.text}</span>
        ${c.comment ? `<span class="ime-cand-comment">${c.comment}</span>` : ''}
      </span>
    `).join('');
  } else {
    const keyBg = sk.dark ? '#232d42' : '#ffffff';
    const fnBg = sk.dark ? '#182133' : '#dbe3f0';
    const kbBg = sk.dark ? '#0f1626' : '#e6ecf6';
    const keyText = sk.dark ? '#eef4ff' : '#0c172b';

    mobSim.style.background = kbBg;
    mobSim.style.borderColor = sk.border;
    const topEl = $('#mobile-sim-top');
    topEl.style.background = sk.bg;
    topEl.style.borderBottomColor = sk.border;
    topEl.style.color = sk.text;
    const chev = $('#mobile-sim-chevron');
    chev.style.color = sk.label;

    if (sc.kind === 'en_3slot') {
      chev.hidden = true;
      $('#mobile-sim-cands').innerHTML = `
        <div class="ms-en-3slot">
          <span class="ms-es" style="color:${sk.label};">${sc.cands[0].text}</span>
          <span class="ms-es mid" style="background:${sk.accent};color:#FFFFFF;">${sc.cands[1].text}</span>
          <span class="ms-es" style="color:${sk.text};">${sc.cands[2].text}</span>
        </div>`;
    } else {
      chev.hidden = false;
      const list = sc.mobCands || sc.cands;
      $('#mobile-sim-cands').innerHTML = list.map((c, i) => `
        <span class="mobile-sim-cand${i === 0 ? ' is-active' : ''}"
          style="${i === 0 ? `background:${sk.hBg};color:${sk.hText};` : `color:${sk.text};`}">${c.text}</span>
      `).join('');
    }

    if (sc.kind === 'ja_bunsetsu') {
      const fkeys = [
        ['戻す', 'fn'], ['あ', 'k'], ['か', 'hot'], ['さ', 'k'], ['⌫', 'fn'],
        ['←', 'fn'], ['た', 'k'], ['な', 'k'], ['は', 'k'], ['空白', 'fn'],
        ['→', 'fn'], ['ま', 'k'], ['や', 'k'], ['ら', 'k'], ['ローマ字', 'fn'],
        ['123', 'fn'], ['゛゜小', 'fn'], ['わ', 'k'], ['、。', 'k'], ['確定', 'ret'],
      ];
      $('#mobile-sim-keys').innerHTML = `
        <div class="ms-flick-grid">
          ${fkeys.map(([lbl, t]) => {
            const bg = t === 'ret' ? sk.accent : t === 'hot' ? sk.hBg : t === 'fn' ? fnBg : keyBg;
            const fg = t === 'ret' ? '#FFFFFF' : t === 'hot' ? sk.hText : keyText;
            const bd = t === 'hot' ? `outline:2px solid ${sk.accent};` : '';
            return `<span class="ms-fkey" style="background:${bg};color:${fg};${bd}">${lbl}</span>`;
          }).join('')}
        </div>`;
    } else {
      const rows = [
        ['q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p'],
        ['a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l'],
        ['⇧', 'z', 'x', 'c', 'v', 'b', 'n', 'm', '⌫'],
      ];
      $('#mobile-sim-keys').innerHTML = `
        ${rows.map((row, ri) => `
          <div class="mobile-sim-row${ri === 1 ? ' r2' : ''}">
            ${row.map((k) => {
              const isFn = k === '⇧' || k === '⌫';
              return `<span class="ms-key${isFn ? ' sp w-wide' : ''}" style="background:${isFn ? fnBg : keyBg};color:${keyText};">${k}</span>`;
            }).join('')}
          </div>
        `).join('')}
        <div class="mobile-sim-row">
          <span class="ms-key sp w-wide" style="background:${fnBg};color:${keyText};">123</span>
          <span class="ms-key w-space" style="background:${keyBg};color:${sk.label};">${sc.kind === 'en_3slot' ? 'space' : ['空格', 'space', '空白'][idx]}</span>
          <span class="ms-key w-ai" style="background:${sk.text};color:${sk.bg};">AI</span>
          <span class="ms-key w-ret" style="background:${sk.accent};color:#FFFFFF;">${sc.kind === 'en_3slot' ? 'return' : ['发送', 'Send', '送信'][idx]}</span>
        </div>`;
    }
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
  const wp = WORKFLOW_PANELS[activeFeature] || WORKFLOW_PANELS.common;
  $('#workflow-title').textContent = wf.title[idx];
  $('#workflow-description').textContent = wf.desc[idx];
  $('#workflow-spec1').textContent = wf.spec1[idx];
  $('#workflow-spec2').textContent = wf.spec2[idx];
  $('#workflow-spec3').textContent = wf.spec3[idx];
  $('#workflow-chrome-title').textContent = wf.chrome[idx];
  $('#workflow-panel').setAttribute('aria-labelledby', `tab-${activeFeature}`);

  const navLabels = [
    ['多语方案', 'Multilingual', '多言語設定'],
    ['外观主题', 'Appearance', '外観'],
    ['词库同步', 'Dicts & Sync', '辞書と同期'],
    ['私有 AI', 'Private AI', 'AI 変換'],
  ];
  const mock = $('#studio-ui-mock');
  if (mock) {
    mock.innerHTML = `
      <div class="sm-sidebar" aria-hidden="true">
        ${navLabels.map((nl, i) => `<div class="sm-nav-item${i === wp.nav ? ' active' : ''}">${nl[idx]}</div>`).join('')}
        <div class="sm-sidebar-foot">${['纯 Rust 自研 · 零遥测', 'Pure Rust · Zero telemetry', '純 Rust 自研・計測なし'][idx]}</div>
      </div>
      <div class="sm-main">
        <div class="sm-main-head">
          <h4>${wp.head[idx]}</h4>
          <span class="sm-badge">${wp.badge[idx]}</span>
        </div>
        <div class="sm-row-list">
          ${wp.rows.map((r) => `
            <div class="sm-row">
              <div class="sm-row-text">
                <strong>${r.t[idx]}</strong>
                <span>${r.s[idx]}</span>
              </div>
              ${r.chip
                ? `<span class="sm-val-chip">${r.chip[idx]}</span>`
                : `<span class="sm-toggle${r.on ? '' : ' off'}" aria-hidden="true"></span>`}
            </div>
          `).join('')}
        </div>
      </div>`;
  }

  document.querySelectorAll('.workflow-tabs [role="tab"]').forEach((t) => {
    const sel = t.dataset.feature === activeFeature;
    t.setAttribute('aria-selected', String(sel));
    t.tabIndex = sel ? 0 : -1;
  });
}

function renderReleaseLine() {
  const idx = langIdx();
  const tag = hydratedTag;
  const line = $('#hero-release-line');
  if (line) {
    line.textContent = idx === 1
      ? `${tag} · Free Open Source / iOS $0.99`
      : idx === 2
        ? `${tag} · 無料公開 / iOS $0.99 買い切り`
        : `${tag} · 免费开源 / iOS $0.99 买断`;
  }
  const cv = $('#hero-chrome-ver');
  if (cv) cv.textContent = tag;
  const winVer = $('#win-version');
  if (winVer) {
    winVer.textContent = `${tag} · x64 + x86 WoW64 · 热更新 Shim${hydratedSizes.win ? ` · ${hydratedSizes.win}` : ''}`;
  }
  const macVer = $('#mac-version');
  if (macVer) {
    macVer.textContent = `${tag} · Apple Silicon & Intel · 公证 DMG${hydratedSizes.mac ? ` · ${hydratedSizes.mac}` : ''}`;
  }
  const andVer = $('#android-version');
  if (andVer) {
    andVer.textContent = androidReleaseState === 'missing'
      ? `${tag} · arm64-v8a`
      : `${tag} · arm64-v8a · 16KB 持久签名${hydratedSizes.android ? ` · ${hydratedSizes.android}` : ''}`;
  }
}

function applyLanguage() {
  document.documentElement.lang = LANG_ATTR[lang];
  const langBtn = $('#language');
  if (langBtn) langBtn.textContent = LANG_BTN[lang];
  document.querySelectorAll('[data-zh]').forEach((el) => {
    const val = el.getAttribute(`data-${lang}`);
    if (!val) return;
    if (el.tagName === 'H1') el.innerHTML = val;
    else el.textContent = val;
  });
  applyTheme();
  renderHeroShowcase();
  renderBenchmarks();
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
      : 'v1.4.0';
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
      $('#hero-win-cta').href = winSetupUrl;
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

document.querySelectorAll('[data-hero-desk]').forEach((btn) => {
  btn.addEventListener('click', () => {
    heroDeskMode = btn.dataset.heroDesk || 'mixed';
    renderHeroShowcase();
  });
});

document.querySelectorAll('[data-hero-mob]').forEach((btn) => {
  btn.addEventListener('click', () => {
    heroMobMode = btn.dataset.heroMob || 'cn';
    renderHeroShowcase();
  });
});

wireTablist('#bench-tabs [role="tab"]', (tab) => {
  activeBench = tab.dataset.bench || 'desktop';
  benchExpanded = false;
  renderBenchmarks();
});

$('#bench-expand-btn')?.addEventListener('click', () => {
  benchExpanded = !benchExpanded;
  renderBenchmarks();
});

wireTablist('#scenario-tabs [role="tab"]', (tab) => {
  activeScenario = tab.dataset.scenario || 'quanpin';
  if (activeScenario === 'english') activeDeviceView = 'mobile';
  renderPlayground();
});

document.querySelectorAll('.device-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    activeDeviceView = btn.dataset.view || 'desktop';
    renderPlayground();
  });
});

wireTablist('.workflow-tabs [role="tab"]', (tab) => {
  activeFeature = tab.dataset.feature || 'common';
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

renderDicts();
applyLanguage();
hydrateLatestRelease();
