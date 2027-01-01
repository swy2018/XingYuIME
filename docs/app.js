/* 星语输入法 · XingYu IME v1.4.0 — Pure-Rust Independent Engine Interactive Script
   Copyright (c) 2026 Wanyan Su (Su Wanyan Software Studio) · Apache-2.0 */

const REPO = 'swy2018/XingYuIME';
const RELEASES_API = `https://api.github.com/repos/${REPO}/releases/latest`;
const RELEASES_PAGE = `https://github.com/${REPO}/releases`;
const $ = (sel) => document.querySelector(sel);
const $$ = (sel) => Array.from(document.querySelectorAll(sel));

const LANGS = ['zh', 'en', 'ja'];
const LANG_ATTR = { zh: 'zh-CN', en: 'en', ja: 'ja' };
const LANG_BTN = { zh: '中 / EN / 日', en: 'EN / 日 / 中', ja: '日 / 中 / EN' };

const THEMES = ['light', 'dark', 'auto'];
const THEME_LABEL = {
  light: ['浅色', 'Light', 'ライト'],
  dark: ['深色', 'Dark', 'ダーク'],
  auto: ['自动', 'Auto', '自動'],
};

const MIC_SVG = '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="5.5" y="1.75" width="5" height="7.5" rx="2.5"/><path d="M3.25 7.5a4.75 4.75 0 0 0 9.5 0M8 12.25v2.25M5.75 14.5h4.5"/></svg>';
const WAVE_HEIGHTS = [10, 18, 24, 15, 22, 12, 26, 17, 21, 13, 19, 11];
const waveBarsHtml = (color) =>
  `<span class="v-wave-bars" aria-hidden="true">${WAVE_HEIGHTS.map((h) => `<i style="height:${h}px${color ? `;background:${color}` : ''}"></i>`).join('')}</span>`;

/* Verified Zero-Leakage Paired Benchmarks across CN, JP, EN & Self-Evolution (100% Offline) */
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
      { name: ["缩略词自动补全与大小写 (dont→don't)", 'Contractions & Proper Casing', '短縮形・大文字自動補正'], n: 'n = 39', xy: 100.0, base: 87.2, delta: '+12.8%', pos: true, cacc: '39/39 vs 34/39' },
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
  { id: 'porcelain_slate_light', name: ['青瓷浅蓝', 'Porcelain Blue', '青磁ブルー'], tagline: ['品牌蓝白 · 侧边强调条', 'Brand blue & white · accent bar', 'ブランド青白・縦バー'], bg: '#F8FBFF', border: '#C9D9F2', text: '#162235', label: '#5B6E8C', hBg: '#E6F0FF', hText: '#0F3D8A', accent: '#1A56DB', radius: 12, style: 'bar', dark: false },
  { id: 'cloud_mist_light', name: ['雾霭纯白', 'Cloud Mist', 'クラウドホワイト'], tagline: ['净白清爽 · 柔和胶囊', 'Crisp white pill', '純白ピル'], bg: '#FFFFFF', border: '#E2E8F0', text: '#111827', label: '#64748B', hBg: '#EFF6FF', hText: '#0F172A', accent: '#0369A1', radius: 12, style: 'pill', dark: false },
  { id: 'minimal_line', name: ['极简素线', 'Minimal Line', 'ミニマルライン'], tagline: ['无重框 · 下划线高亮', 'Clean underline highlight', '極簡下線'], bg: '#FCFCFD', border: '#E5E7EB', text: '#1F2937', label: '#6B7280', hBg: 'transparent', hText: '#111827', accent: '#1A56DB', radius: 8, style: 'underline', dark: false },
  { id: 'classic_block', name: ['经典方正', 'Classic Block', 'クラシック'], tagline: ['传统精悍 · 反色方块', 'Solid inverse block', '反転ブロック'], bg: '#FFFFFF', border: '#B8C4D4', text: '#1E293B', label: '#475569', hBg: '#1A56DB', hText: '#FFFFFF', accent: '#1A56DB', radius: 6, style: 'pill', dark: false },
  { id: 'matcha_forest', name: ['竹影森绿', 'Matcha Forest', '竹影グリーン'], tagline: ['温润青绿 · 墨绿竖条', 'Calm botanical green', '森林グリーン'], bg: '#F7FBF7', border: '#C5DEC7', text: '#1B3B2B', label: '#4F7560', hBg: '#DFF0E4', hText: '#11422A', accent: '#15803D', radius: 12, style: 'bar', dark: false },
  { id: 'retro_ink_paper', name: ['宣纸朱印', 'Ink Paper', '和紙朱印'], tagline: ['温润古纸 · 朱红描边', 'Ivory & vermilion', '和紙・朱印'], bg: '#FAF5EA', border: '#D9C7A7', text: '#261F19', label: '#786652', hBg: '#F5E8D5', hText: '#8F2618', accent: '#B83B2A', radius: 8, style: 'bar', dark: false },
  { id: 'sakura_blossom', name: ['樱落粉黛', 'Sakura Blossom', '桜ブロッサム'], tagline: ['樱粉柔光 · 实心胶囊', 'Soft sakura pill', '桜ピンク'], bg: '#FFF5F9', border: '#F5C6D8', text: '#3F1F2D', label: '#9B627A', hBg: '#BE185D', hText: '#FFFFFF', accent: '#BE185D', radius: 14, style: 'pill', dark: false },
  { id: 'sunset_amber', name: ['落日琥珀', 'Sunset Amber', '夕陽アンバー'], tagline: ['暖杏底色 · 焦糖琥珀', 'Warm apricot amber', '暖杏アンバー'], bg: '#FFF8EE', border: '#F2CCA0', text: '#3B1F10', label: '#9A6140', hBg: '#C2410C', hText: '#FFFFFF', accent: '#C2410C', radius: 13, style: 'pill', dark: false },
  { id: 'aurora_mist', name: ['极光流霞', 'Aurora Mist', 'オーロラミスト'], tagline: ['星海深靛 · 柔和胶囊', 'Indigo night pill', '星海インディゴ'], bg: '#181E3B', border: '#3E4A7A', text: '#E6ECFF', label: '#9BA9D4', hBg: '#4F46E5', hText: '#FFFFFF', accent: '#818CF8', radius: 14, style: 'pill', dark: true },
  { id: 'porcelain_slate_dark', name: ['星夜深蓝', 'Starlight Dark', '星夜ネイビー'], tagline: ['深海藏青 · 低眩光', 'Low-glare deep navy', '深海ネイビー'], bg: '#142035', border: '#2A3D5E', text: '#E5ECF6', label: '#8CA0C0', hBg: '#1F3559', hText: '#FFFFFF', accent: '#60A5FA', radius: 12, style: 'bar', dark: true },
  { id: 'obsidian_ink_dark', name: ['墨曜极黑', 'Obsidian Ink', '黒曜インク'], tagline: ['暗夜纯黑 · 琥珀金', 'Obsidian & amber', '純黒ゴールド'], bg: '#14161B', border: '#2A2E38', text: '#F3F4F6', label: '#9CA3AF', hBg: '#232833', hText: '#FACC15', accent: '#F59E0B', radius: 12, style: 'bar', dark: true },
  { id: 'cyber_neon', name: ['赛博夜霓', 'Cyber Cyan', 'サイバーシアン'], tagline: ['深空暗底 · 霓虹青框', 'Deep space cyan', 'ディープシアン'], bg: '#0C111E', border: '#1E3A5F', text: '#E2E8F0', label: '#7DD3FC', hBg: '#10283D', hText: '#67E8F9', accent: '#22D3EE', radius: 10, style: 'pill', dark: true },
  { id: 'high_contrast', name: ['高对比护眼', 'High Contrast', 'ハイコントラスト'], tagline: ['WCAG AAA 级反差', 'WCAG AAA contrast', 'WCAG AAA 準拠'], bg: '#000000', border: '#FFFFFF', text: '#FFFFFF', label: '#E2E8F0', hBg: '#FDE047', hText: '#000000', accent: '#FDE047', radius: 8, style: 'pill', dark: true },
];

/* 8 Universal Everyday Scenarios (AI Trilingual FIRST, Inline Voice SECOND) */
const SCENARIOS = {
  ai: {
    mode: 'AI',
    editor: ['三语混输：', 'Trilingual AI: ', '日中英混在：'],
    inline: 'jintian de demo yijing fa gei tokyo team le otsukaresamadeshita',
    preedit: 'jintian de demo yijing fa gei tokyo team le otsukaresamadeshita',
    fullpy: '[按需离线本机 AI · 同句中/英/日直出 · 127.0.0.1 隔离]',
    cands: [
      { text: '今天的 Demo 已经发给 Tokyo team 了，お疲れ様でした', comment: 'AI 三语优选' },
      { text: '今天的 demo 已经发给 Tokyo team 了，お疲れ様', comment: '' },
    ],
    hint: [
      '支持在设置中心一键下载并部署 7 款 0.8B–9B 开源本机离线 AI（免装 Ollama/Python，按显存自动推荐并开启 GPU 加速），默认关闭，按下 Tab 才显式触发。',
      '1-click deploy 7 Apache-2.0 local AI models (0.8B–9B, zero Ollama/Python, GPU-accelerated) inside Settings; stays off until you explicitly press Tab.',
      '設定画面から 7 種の本機 AI（0.8B〜9B・Ollama不要・GPU加速）をワンクリック導入。初期オフで、Tab 押下時のみローカル実行されます。',
    ],
  },
  voice: {
    mode: '语音',
    kind: 'voice_inline',
    editor: ['语音实时转写：', 'Live offline dictation: ', 'オフライン音声入力：'],
    inline: '明天的 sprint review 改到下午三点，よろしくお願いします。',
    preedit: 'AI 语音 · 自动简繁',
    fullpy: 'Qwen3-ASR 1.7B · 本地离线 · 中/英/日 + 22 方言 · Ctrl+Alt+V',
    cands: [
      { text: '明天的 sprint review 改到下午三点，よろしくお願いします。', comment: '离线实测 180 ms' },
    ],
    hint: [
      'v1.4.0 原位内嵌语音交互：桌面端点击候选框内置单色麦克风或按自由全局快捷键，候选框平滑变形为听写卡；移动端（点击右上「移动键盘」预览）从底部原生角标展开方案 B 内嵌语音面板，零悬浮胶囊。',
      'v1.4.0 inline voice UX: Desktop transforms the candidate box in-place via the inline mic button or your custom global hotkey; switch to Mobile Keyboard above to inspect Option B embedded dictation with zero floating capsule.',
      'v1.4.0 インライン音声 UI：PC は候補窓がそのまま音声カードに変形、上部の「モバイル」切替でフローティング不要の埋込パネルを体験できます。',
    ],
  },
  quanpin: {
    mode: '全',
    editor: ['下班以后，', 'After work today, ', '仕事が終わったら、'],
    inline: 'jintianxwuqukandianying',
    preedit: "jin'tian'x'wu'qu'kan'dian'ying",
    fullpy: '[全拼整句 · 11.17 MB INT8 双向神经重排]',
    cands: [{ text: '今天下午去看电影', comment: '' }, { text: '今天下午去看', comment: '' }, { text: '今天下午', comment: '' }, { text: '今天', comment: '' }],
    hint: [
      '全拼默认开箱即用，44 万+ 开源词库叠加 11.17 MB 纯 Rust INT8 双向 SwiGLU 神经重排器，长短句首选直出。',
      'Out-of-the-box Quanpin unites 440k+ entries with our 11.17 MB pure-Rust INT8 bidirectional SwiGLU neural reranker.',
      '標準全拼は 44 万語辞書と 11.17 MB 純 Rust INT8 双方向神経再順位を統合し、長文も先頭候補から一発変換します。',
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
      '72.8 万词形态学 + 2672×2672 品词矩阵：桌面端按空格进入文节切分（Shift+←/→ 伸缩、F6–F10 转假名）；切换到「移动键盘」即可预览原生 12 键フリック。',
      '728k morphological entries + 2672×2672 POS matrix: Space enters Desktop Bunsetsu resizing (Shift+Left/Right, F6–F10); toggle Mobile Keyboard above to preview 12-Key Kana Flick.',
      '72.8 万語形態素＋品詞連接行列。PC では文節変換・Shift+←/→ 伸縮・F6〜F10、「モバイル」切替で本格 12キー・フリック入力をプレビューできます。',
    ],
  },
  english: {
    mode: 'EN',
    kind: 'en_3slot',
    editor: ['Project update: ', 'Project update: ', 'プロジェクト連絡：'],
    inline: 'tommorow',
    preedit: 'tommorow',
    fullpy: '[移动端 12 万词三栏纠错 · 99.2% · 桌面保持纯直通]',
    cands: [{ text: '"tommorow"', comment: '原文' }, { text: 'tomorrow', comment: '智能纠错' }, { text: "tomorrow's", comment: '补全' }],
    hint: [
      '专为 Android / iOS 打造的 12 万词三栏英语引擎（桌面英文维持纯直通）：QWERTY 物理距离加权纠错 99.2%、缩略词 100%、空格纠错后按退格立刻还原。',
      '120k Mobile English engine on Android & iOS (desktop stays pure passthrough): 99.2% QWERTY autocorrect, 100% contractions, and instant Backspace undo.',
      'Android / iOS 専用の 12 万語英語 3 枠エンジン（PC 英数は完全スルー）：QWERTY 近接補正 99.2%、短縮形 100%、バックスペース即戻しに対応。',
    ],
  },
  shuangpin: {
    mode: '双',
    editor: ['早上出门发现，', 'Stepped outside and noticed ', '朝外へ出ると、'],
    inline: 'jktktqhh',
    preedit: "jk'tk'tq'h'h",
    fullpy: "[jin'tian'tian'qi'hen'hao]",
    cands: [{ text: '今天天气很好', comment: '' }, { text: '今天天气', comment: '' }, { text: '今天', comment: '' }, { text: '惊叹', comment: '' }],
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
    fullpy: '[小键盘数字与网址邮箱模式 · 不写入学习库]',
    cands: [{ text: 'alex2026', comment: '' }, { text: 'alex2026@example.com', comment: '邮箱补全' }, { text: 'alex2026@gmail.com', comment: '邮箱补全' }, { text: 'https://example.org', comment: '网址直通' }],
    hint: [
      '主键盘与右侧小键盘数字标点均可无缝进入输入框触发网址与邮箱补全，并自动拦截入库，绝不写入本地个人词频。',
      'Both main keyboard and numpad digits enter URL/email completion seamlessly while staying strictly excluded from local learning.',
      'メインキーとテンキーの数字・記号がそのままメール/URL 補完へ連動し、学習辞書へは一切保存されません。',
    ],
  },
  special: {
    mode: '特',
    editor: ['正体与拆字示例：', 'Traditional & radicals: ', '台湾正体・部首逆引き：'],
    inline: 'Uhuohuo',
    preedit: "Uhuo'huo",
    fullpy: '[Ctrl+Shift+F 台湾正体 / Shift+U 拆字 / Ctrl+Shift+R 人名]',
    cands: [{ text: '炎', comment: '火·火' }, { text: '焱', comment: '火·火·火' }, { text: '軟體工程', comment: '台湾正体' }, { text: '张伟', comment: '人名模式' }],
    hint: [
      'Ctrl+Shift+F 一键切换台湾正体，Shift+U 偏旁拆字反查生僻字，Ctrl+Shift+R 开启人名模式，并完整支持中文数词与量词精准直出。',
      'Ctrl+Shift+F switches to Taiwan Traditional, Shift+U looks up Hanzi by components, Ctrl+Shift+R enters Name Mode, plus crisp numeral decoding.',
      'Ctrl+Shift+F の台湾正体、Shift+U の部首逆引き、Ctrl+Shift+R の人名モード、正確な漢数字変換を標準搭載。',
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
  voice: {
    chrome: ['星语设置中心 · 双轨离线语音听写与全局快捷键', 'XingYu Studio — Dual-Track Offline Voice & Hotkeys', 'XingYu Studio — 二系統オフライン音声＆ショートカット'],
    title: ['候选框内嵌原位语音 × 自由录制全局快捷键', 'Inline candidate-box voice × custom global hotkeys', '候補窓インライン音声 × 自由なグローバルキー'],
    desc: [
      '彻底拒绝碍眼悬浮胶囊：桌面端在候选框内嵌入极简麦克风入口，并支持点击录制任意组合键作为全局语音热键（支持「点按开/关」与「按住说话」双模式）；基础单语（29–95 MB）与 AI 三语 22 方言独立开关，两岸简繁三层自动识别。',
      'Zero floating capsules: Desktop embeds a crisp monochrome mic right inside the candidate box and lets you record any global hotkey (toggle or hold-to-talk). Base monolingual (29–95 MB) and AI Trilingual + 22 dialects stay cleanly decoupled.',
      '邪魔なフローティング表示を撤廃。候補窓内マイクまたは自由登録したグローバルキー（切替／押下中録音）で即座に起動し、軽量単言語と AI 多言語・22 方言を独立スイッチで管理できます。',
    ],
    spec1: ['轨道 A 单语（中 95 / 英 29 / 日 46 MB）· 轨道 B AI 三语 + 22 方言（158 MB – 2.35 GB）', 'Track A Base (95 / 29 / 46 MB) · Track B AI Trilingual + 22 Dialects', 'Track A 単言語（95/29/46 MB）・Track B AI 三言語＋22 方言'],
    spec2: ['Windows / macOS 候选框原位变形 · Android 底部原生角标展开方案 B · 0 MB 局域网直连 PC', 'Desktop in-place transform · Android bottom-corner Option B · 0 MB LAN Relay', 'PC 候補窓原位変形・Android 右下埋込 UI・0 MB LAN 中継'],
    spec3: ['密码框与敏感栏自动静默阻断 · 全部语音模型 SHA-256 强校验 · 一键彻底删除', 'Auto-blocked in password fields · Strict SHA-256 model check · 1-click delete', 'パスワード欄自動遮断・全モデル SHA-256 検証・即時削除'],
    rows: [
      { t: ['基础单语极速听写快捷键（轨道 A）', 'Base Monolingual Hotkey (Track A)', '単言語音声ショートカット'], s: ['随当前中/英/日模式自动切换极小带标点模型，支持点按录制任意快捷键', 'Auto-follows active CN/EN/JA mode; click to record any combo', '現在の言語に自動追従・クリックで任意キー録音'], kbd: 'Ctrl + Alt + S' },
      { t: ['AI 多语混输 + 22 方言快捷键（轨道 B）', 'AI Trilingual + 22 Dialects Hotkey', 'AI 三言語＋22 方言キー'], s: ['独立开关启用，同句精准转写中英日与粤语/闽南语/四川话等方言', 'Dedicated toggle for single-sentence CN/EN/JA & 22 dialects', '独立スイッチで日中英混在と 22 方言を高精度認識'], kbd: 'Ctrl + Alt + V' },
      { t: ['触发交互与两岸口音路由', 'Trigger Mode & CN/TW Auto Router', '録音方式＆大陸/台湾自動判定'], s: ['支持「点按开/关」或「按住说话」，三层路由自动区分大陆简体与台湾正体（s2twp）', 'Toggle or Hold-to-Talk; 3-layer Simplified vs Taiwan Traditional routing', '切替／長押し対応・簡体字と台湾正体を 3 層自動切替'], toggle: ['按住 / 自动简繁', 'Hold · Auto CN/TW', '長押し・自動判定'] },
      { t: ['手机 0 MB 局域网语音中继', '0 MB Phone-to-PC LAN Voice Relay', 'スマホ 0 MB LAN 音声中継'], s: ['Android 免占本机空间，凭独立随机 Bearer 令牌直连自家电脑 1.7B 旗舰引擎', 'Zero phone storage: Bearer-protected LAN link to desktop 1.7B', 'スマホ容量ゼロで自宅 PC の 1.7B エンジンへ安全接続'], toggle: ['局域网安全隔离', 'LAN Bearer Auth', 'LAN 認証保護'] },
    ],
  },
  ai: {
    chrome: ['星语设置中心 · 一键下载并部署本机离线 AI', 'XingYu Studio — 1-Click Local AI Deployment', 'XingYu Studio — ワンクリック本機 AI 導入'],
    title: ['免装 Ollama / Python，按硬件一键部署 7 款离线本机 AI', 'Zero Ollama/Python: 1-click deploy 7 offline local AI models', 'Ollama・Python 不要、7 種オフライン本機 AI をワンクリック導入'],
    desc: [
      '自动检测本机内存、显存与 GPU 后端（Vulkan / Metal），直接为你高亮推荐最合适的 0.8B–9B Apache-2.0 开源 GGUF 模型；国内高速镜像自动回退、断点续传、SHA-256 强校验，按需停服即可秒释放全部显存。',
      'Automatically detects RAM, VRAM, and Vulkan/Metal support to recommend the ideal 0.8B–9B Apache-2.0 GGUF model. Resumable SHA-256 verified downloads, and 1-click stop frees GPU memory immediately.',
      'RAM/VRAM と GPU（Vulkan/Metal）を自動判定し最適な 0.8B〜9B モデルを推奨。SHA-256 検証・レジューム対応、ワンクリック停止で即座に VRAM を解放します。',
    ],
    spec1: ['7 款开源模型（0.61 GB 极速 CPU 版 → 2.66 GB 全能推荐 → 5.40 GB 9B 旗舰）', '7 open models (0.61 GB CPU → 2.66 GB Recommended → 5.40 GB Flagship)', '7 種オープンモデル（0.61 GB CPU 〜 5.40 GB フラッグシップ）'],
    spec2: ['内置官方 llama.cpp 引擎 · 首帧预热与空闲自动释放 · 支持自定义 OpenAI 接口', 'Built-in llama.cpp · Warmup & idle unload · Custom OpenAI gateway optional', '公式 llama.cpp 内蔵・事前ウォームアップ・独自 API も併用可'],
    spec3: ['仅监听 127.0.0.1 环回地址 · 强制随机 Bearer 令牌 · 离机前 PII 自动脱敏', 'Strictly 127.0.0.1 loopback · Random Bearer auth · Pre-call PII scrubbing', '127.0.0.1 環回限定・ランダムトークン・機密自動マスク'],
    rows: [
      { t: ['默认推荐：4B 多语全能 (Transliteration-3.4-4B)', 'Recommended: 4B Multilingual', '標準推奨：4B 多言語万能'], s: ['12 语全能标杆 · 16 GB 内存 + 4 GB+ 独显 / 16 GB Mac · 含引擎 2.66 GB', '12-lang benchmark · 16 GB RAM + 4 GB+ GPU · 2.66 GB total', '12 言語対応・合計 2.66 GB・Vulkan/Metal 加速'], toggle: ['硬件匹配 · 推荐', 'Best Fit · Rec', '最適・推奨'] },
      { t: ['轻薄本极速：0.8B / 2B 专精轻量', 'Ultrabook Fast: 0.8B / 2B', '軽量ノート向け：0.8B / 2B'], s: ['纯 CPU 80–180 ms 极速响应 · 仅占 0.61 GB / 1.31 GB', 'Pure CPU 80–180 ms response · Only 0.61 GB / 1.31 GB', 'CPU のみ 80〜180 ms・0.61 GB / 1.31 GB'], kbd: '0.61 – 1.31 GB' },
      { t: ['旗舰三语与精度：Qwen3-8B / 9B 中英旗舰', 'Flagship: Qwen3-8B / 9B CN+EN', '最上位：Qwen3-8B / 9B'], s: ['复杂专业术语与跨语种敬语天花板 · 8 GB+ 独显 / 16–24 GB Mac', 'Complex domain terms & Keigo · 8 GB+ VRAM / 16–24 GB Mac', '専門用語・敬語最高精度・4.79 – 5.40 GB'], kbd: '4.79 – 5.40 GB' },
      { t: ['安全隔离与一键清理', 'Loopback Isolation & 1-Click Delete', 'ローカル隔離＆完全削除'], s: ['仅本机 127.0.0.1 监听，支持一键停止释放显存或彻底回收磁盘空间', 'Loopback 127.0.0.1 only; stop to free VRAM or delete anytime', '127.0.0.1 限定・停止で VRAM 解放・いつでも削除可能'], toggle: ['100% 离线运行', '100% Offline', '完全オフライン'] },
    ],
  },
  common: {
    chrome: ['星语设置中心 · 多语言方案、快捷键与实时进度更新', 'XingYu Studio — Schemes, Hotkeys & Live Updater', 'XingYu Studio — 多言語・キー・進捗付更新'],
    title: ['中/繁/英/日全功能一键热切，全端自由改键与实时自更新', 'Full CN/TW/EN/JP switching, custom hotkeys & live updater', '中・繁・英・日の即時切替・自由改鍵・進捗付自動更新'],
    desc: [
      '一套纯 Rust 核心原生统一全拼、8 套主流双拼、台湾正体、72.8 万词形态学日语（桌面文节 + 移动 12 键フリック）与 12 万词移动三栏英语；Windows 永久 Shim 免重启热更新，三端内置实时进度条与 SHA-256 校验自更新。',
      'One pure-Rust core unifies Quanpin, 8 Shuangpin schemes, Taiwan Traditional, 728k Japanese, and 120k Mobile English — paired with no-restart Windows hot-swap and live-progress SHA-256 self-updaters.',
      '純 Rust コアで全拼・8種双拼・台湾正体・72.8万語日本語・12万語モバイル英語を統一。再起動不要ホット更新とリアルタイム進捗付自動更新を搭載。',
    ],
    spec1: ['全拼 / 8 套双拼 · 72.8 万词日语（文节 & 12 键フリック）· 12 万词移动英语三栏', 'Quanpin / 8 SP · 728k JP (Bunsetsu & Flick) · 120k Mobile EN', '全拼・8種双拼・72.8万語日本語・12万語モバイル英語'],
    spec2: ['Shift 切中英 + 独立 Caps Lock · Windows 永久 Shim 免重启热更新 · macOS 公证', 'Shift CN/EN + independent Caps Lock · Windows hot-swap Shim · Notarized macOS', 'Shift 切替・独立 Caps Lock・再起動不要更新・Apple 公証'],
    spec3: ['三端自动更新显示实时进度条、已下载字节、实时速率与严格 SHA-256 验签', 'Live progress bar, bytes, transfer speed & strict SHA-256 update verification', '進捗バー・速度・厳格な SHA-256 検証付き自動更新'],
    rows: [
      { t: ['中 / 繁 / 日 / 英全语种方案', 'CN / TW / JA / EN Schemes', '中・繁・日・英フル対応'], s: ['全拼 + 8 套双拼 + 11 组模糊音 + 72.8 万词日语 + 移动 12 万词英语', 'Quanpin + 8 Shuangpin + 728k Japanese + 120k Mobile English', '全拼＋8種双拼＋72.8万語日本語＋12万語英語'], toggle: ['四端统一内核', '4-OS Unified', '4端末統一核'] },
      { t: ['Windows & macOS 全套自由快捷键', 'Customizable Desktop Hotkeys', '自由なデスクトップ改鍵'], s: ['Shift 切中英（已打字母先上屏再切）、独立 Caps Lock、繁简/日语热键自定义', 'Shift CN/EN, independent Caps Lock, custom TW/JA/Voice hotkeys', 'Shift 切替・独立 Caps Lock・全ホットキー編集可能'], kbd: 'Shift · Ctrl+Shift+F' },
      { t: ['13 套内置主题与候选词悬停操作', '13 Curated Skins & Hover Pin/Hide', '13 種テーマ＆ホバー固定'], s: ['跟随系统深浅色自动切换，悬停候选词即可置顶、隐去或恢复排序', 'Auto-follows OS theme; hover any candidate to pin or hide', 'OS 外観連動・ホバーで候補の固定や非表示が可能'], kbd: '13 Themes' },
      { t: ['三端实时进度条自动更新', 'Live-Progress Verified Updater', 'リアルタイム進捗付自動更新'], s: ['显示百分比、已下载大小与实时速度，安装前流式核对 SHA-256 哈希', 'Percentage, downloaded MB, speed & streaming SHA-256 check', '進捗率・転送速度を表示し、導入前に SHA-256 を検証'], toggle: ['SHA-256 强校验', 'SHA-256 Verified', 'SHA-256 検証済'] },
    ],
  },
  dict: {
    chrome: ['星语设置中心 · 23 套开源词库、本地自进化与 E2EE 同步', 'XingYu Studio — 23 Dicts, Self-Evolution & E2EE', 'XingYu Studio — 23 辞書・自己進化・E2EE 同期'],
    title: ['23 套合规开源专业词库、本地自进化与零账号 E2EE 同步', '23 open-source dicts, self-evolution & zero-account E2EE', '23 種の専門辞書・ローカル自己進化・登録不要 E2EE 同期'],
    desc: [
      '按需装卸 23 套商业合规开源专业词库，支持四端本地导入 .dict.yaml / .txt / .tsv 词表；随时管理本地自我进化词条、单条精准遗忘或手动触发零账号四端 E2EE 端到端加密同步。',
      'Install 23 open-source specialty dicts on demand or import local wordlists across all 4 platforms. Inspect self-evolution entries, forget any single item, or trigger zero-account E2EE sync.',
      '23 種の専門辞書を任意導入でき、全 4 端末でローカル辞書取込に対応。自己進化の個別忘却や登録不要 E2EE 同期も一画面で完結します。',
    ],
    spec1: ['23 套开源词库（CC-BY-4.0 / Unlicense / MIT）+ .dict.yaml / .txt / .tsv 本地导入', '23 open-source dicts + local .dict.yaml / .txt / .tsv import', '23 種の専門辞書＋ローカル辞書インポート'],
    spec2: ['OOV 记忆 70%→100% · 退格改错 0%→80% · 只读上下文与密码/OTP 0 泄露', 'OOV 70%→100% · Retype fix 0%→80% · Secrets & OTP 0 leaks', 'OOV 70→100%・修正学習 0→80%・機密/OTP 漏洩ゼロ'],
    spec3: ['Argon2id + AES-256-GCM 零账号同步（文件夹 / WebDAV / 局域网 / iOS iCloud）', 'Argon2id + AES-256-GCM sync (Folder / WebDAV / LAN / iCloud)', 'Argon2id + AES-256-GCM 同期（初期オフ・アカウント不要）'],
    rows: [
      { t: ['零拷贝四合一语言包与 INT8 重排', 'Zero-Copy Packs & INT8 Reranker', 'ゼロコピー辞書＆INT8 再順位'], s: ['XYLM 中文 + XYJA 72.8 万日语 + XYEN 12 万英语 + 11.17 MB INT8 · 基础 4.91 MB', 'XYLM + XYJA 728k + XYEN 120k + 11.17 MB INT8 · 4.91 MB base RSS', '日中英ゼロコピー辞書＋INT8・常駐わずか 4.91 MB'], toggle: ['4.91 MB RSS', '4.91 MB RSS', '4.91 MB 常駐'] },
      { t: ['本地自我进化 & 单条遗忘', 'On-Device Self-Evolution & Forget', '自己進化＆個別忘却'], s: ['只读上下文与敏感栏永不入库，个人新词可随时单条遗忘或一键清空', 'Secrets never learned; forget individual phrases or clear all anytime', '機密除外済・学習語を 1 件ずつ忘却または全消去可能'], kbd: '单条遗忘 / 清空' },
      { t: ['23 套商业合规开源专业词库', '23 Commercial-Safe Specialty Dicts', '23 種の専門分野辞書'], s: ['医学、化学、IT、法律、财经、诗词、方言、维基百科等一键装卸', 'Medical, IT, Law, Finance, Chemistry, Poetry, Wikipedia & more', '医学・化学・IT・法律・金融・方言などワンクリック導入'], kbd: '23 Packs' },
      { t: ['零账号四端 E2EE 端到端加密同步', 'Zero-Account 4-OS E2EE Sync', '登録不要 4 端末 E2EE 同期'], s: ['默认关闭 · 经由你自己的 OneDrive / iCloud Drive / WebDAV / 局域网同步', 'Off by default · Syncs over your own Folder / WebDAV / LAN / iCloud', '初期オフ・自分のフォルダ・WebDAV・LAN で安全同期'], toggle: ['默认关闭 · 零账号', 'Opt-in · No Account', '初期オフ・登録不要'] },
    ],
  },
};

let lang = 'zh';
let themeMode = 'light';
let heroDeskMode = 'ai';
let heroMobMode = 'voice';
let activeScenario = 'ai';
let activeDeviceView = 'desktop';
let activeSkinId = 'porcelain_slate_light';
let activeAiVoiceTab = 'voice';
let activeBench = 'desktop';
let benchExpanded = false;
let activeFeature = 'voice';
let hydratedTag = 'v1.4.0';

try {
  const savedLang = localStorage.getItem('xingyu-site-lang');
  if (savedLang && LANGS.includes(savedLang)) lang = savedLang;
  const savedTheme = localStorage.getItem('xingyu-site-theme');
  if (savedTheme && THEMES.includes(savedTheme)) themeMode = savedTheme;
} catch { /* ignore */ }

const langIdx = () => LANGS.indexOf(lang);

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

function applyLanguage() {
  document.documentElement.lang = LANG_ATTR[lang];
  const langBtn = $('#language');
  if (langBtn) langBtn.textContent = LANG_BTN[lang];
  const attr = `data-${lang}`;
  $$(`[${attr}]`).forEach((el) => {
    const val = el.getAttribute(attr);
    if (val == null) return;
    if (el.tagName === 'H1' && val.includes('<')) el.innerHTML = val;
    else el.textContent = val;
  });
  applyTheme();
  renderHeroDesktop();
  renderHeroMobile();
  renderSkinGrid();
  renderPlayground();
  renderBenchmarks();
  renderStudio();
  renderDictGrid();
  updateReleaseLine();
}

function updateReleaseLine() {
  const idx = langIdx();
  const line = $('#hero-release-line');
  if (line) {
    line.textContent = [
      `${hydratedTag} · 三端免费开源 / iOS $0.99`,
      `${hydratedTag} · 3 OS Free Open Source / iOS $0.99`,
      `${hydratedTag} · 3 端末無料 OSS / iOS $0.99`,
    ][idx];
  }
  const hVer = $('#header-version');
  if (hVer) hVer.textContent = hydratedTag;
  const cVer = $('#hero-chrome-ver');
  if (cVer) cVer.textContent = hydratedTag;
}

/* ==================== Hero Dual-Device Showcase ==================== */
function renderHeroDesktop() {
  const idx = langIdx();
  const body = $('#hero-desktop-body');
  const badge = $('#hd-ime-badge');
  if (!body) return;

  if (heroDeskMode === 'voice') {
    if (badge) badge.textContent = '语';
    body.innerHTML = `
      <div class="hd-editor-box">
        <span>${['实时听写：', 'Live dictation: ', '音声入力：'][idx]}</span><span class="hd-inline-code">明天的 sprint review 改到下午三点，よろしくお願いします。</span><span class="hd-caret" aria-hidden="true"></span>
      </div>
      <div class="hd-cand-card">
        <div class="voice-inline-row1">
          <span class="v-track-pill">${MIC_SVG}<span>${['AI 语音', 'AI Voice', 'AI 音声'][idx]}</span></span>
          <span class="v-var-pill">${['自动简繁', 'Auto CN/TW', '簡繁自動'][idx]}</span>
          ${waveBarsHtml()}
          <span class="v-timer">00:04</span>
          <span class="v-commit-pill">${['上屏 ↵', 'Commit ↵', '確定 ↵'][idx]}</span>
          <span class="v-close-pill" aria-hidden="true">×</span>
        </div>
        <div class="voice-inline-row2">
          <span>${['Qwen3-ASR 1.7B · 100% 本地离线 · 中/英/日 + 22 方言', 'Qwen3-ASR 1.7B · 100% Offline · CN/EN/JA + 22 Dialects', 'Qwen3-ASR 1.7B · 完全オフライン · 日中英＋22 方言'][idx]}</span>
          <span>${['全局热键 Ctrl+Alt+V · 无悬浮胶囊', 'Global Hotkey Ctrl+Alt+V · No Floating Pill', 'グローバルキー Ctrl+Alt+V · 候補窓内完結'][idx]}</span>
        </div>
      </div>
      <p class="hd-footnote">${['点击候选框内置麦克风或按自由全局快捷键，候选框平滑原位变形为听写卡；基础单语（29–95 MB）与 AI 混输彻底分离。', 'Click the inline mic or press your global hotkey to morph the candidate box in-place — zero floating overlay.', '候補窓内マイクまたは自由ショートカットで原位変形。単言語モデルと AI 三言語を独立切替できます。'][idx]}</p>
    `;
  } else if (heroDeskMode === 'ja') {
    if (badge) badge.textContent = 'あ';
    body.innerHTML = `
      <div class="hd-editor-box">
        <span>${['朝のメモ：', 'Morning note: ', '朝のメモ：'][idx]}</span><span class="hd-clause-active">今日は</span><span class="hd-clause-other">いい天気ですね</span><span class="hd-caret" aria-hidden="true"></span>
      </div>
      <div class="hd-cand-card">
        <div class="hd-cand-head">
          <span class="hd-preedit-str">今日は │ いい天気ですね</span>
          <span class="hd-head-tools">
            <span class="hd-mode-chip">${['文節 1/2 · 0.11 ms', 'Clause 1/2 · 0.11 ms', '文節 1/2 · 0.11 ms'][idx]}</span>
            <span class="hd-icon-btn" title="Inline Voice">${MIC_SVG}</span>
          </span>
        </div>
        <div class="hd-cand-row">
          <span class="hd-cand-item active"><span class="num">1</span>今日は<span class="hd-cand-tag">72.8万词</span></span>
          <span class="hd-cand-item"><span class="num">2</span>きょうは</span>
          <span class="hd-cand-item"><span class="num">3</span>キョウハ</span>
          <span class="hd-cand-item"><span class="num">4</span>kyouha</span>
        </div>
      </div>
      <p class="hd-footnote">${['72.8 万词形态学 + 2672×2672 词性矩阵：Shift+←/→ 动态伸缩文节，F6–F10 一键转假名，金标实测领先系统原生 +8.4%（27.5× 提速）。', '728k morphological lexicon + 2672×2672 POS matrix: Shift+←/→ resizes clauses, F6–F10 converts scripts; +8.4% over native at 27.5× speed.', '72.8 万語形態素＋品詞行列。Shift+←/→ 伸縮・F6〜F10 変換に対応し、OS 標準比 +8.4% 精度・27.5 倍高速。'][idx]}</p>
    `;
  } else {
    if (badge) badge.textContent = '星';
    body.innerHTML = `
      <div class="hd-editor-box">
        <span>${['项目同步：', 'Team sync: ', '進捗連絡：'][idx]}</span><span class="hd-inline-code">jintian de demo yijing fa gei tokyo team le otsukaresamadeshita</span><span class="hd-caret" aria-hidden="true"></span>
      </div>
      <div class="hd-cand-card">
        <div class="hd-cand-head">
          <span class="hd-preedit-str">jintian de demo yijing fa gei tokyo team le otsukaresamadeshita</span>
          <span class="hd-head-tools">
            <span class="hd-mode-chip">${['本机 AI · 127.0.0.1', 'Local AI · 127.0.0.1', '本機 AI · 127.0.0.1'][idx]}</span>
            <span class="hd-icon-btn" title="Inline Voice">${MIC_SVG}<i class="ai-dot"></i></span>
          </span>
        </div>
        <div class="hd-cand-row">
          <span class="hd-cand-item active"><span class="num">1</span>今天的 Demo 已经发给 Tokyo team 了，お疲れ様でした<span class="hd-cand-tag">AI 三语优选</span></span>
          <span class="hd-cand-item"><span class="num">2</span>今天的 demo 已经发给 Tokyo team 了，お疲れ様</span>
        </div>
      </div>
      <p class="hd-footnote">${['内置一键部署 7 款 0.8B–9B 离线本机 AI（免装 Ollama，127.0.0.1 隔离），搭配 11.17 MB 纯 Rust INT8 双向神经重排，中英日同句自然直出。', '1-click deploy 7 offline GGUF local AI models (0.8B–9B, zero Ollama, 127.0.0.1 isolated) alongside our 11.17 MB pure-Rust INT8 reranker.', '7 種のオフライン本機 AI をワンクリック導入（Ollama 不要・127.0.0.1 隔離）。日中英の同一文混在も自然に一発変換。'][idx]}</p>
    `;
  }
}

function renderHeroMobile() {
  const idx = langIdx();
  const phone = $('#hero-mobile-phone');
  const cap = $('#hero-mobile-caption');
  if (!phone) return;

  if (heroMobMode === 'ja') {
    phone.innerHTML = `
      <div class="hm-screen-top">きょうはいい<span class="hd-inline-code">てんきですね</span></div>
      <div class="hm-kb-bar">
        <span style="color:var(--accent)">今日はいい天気ですね</span>
        <span style="color:var(--ink-muted)">今日はいい天気</span>
      </div>
      <div class="hm-flick-grid" aria-hidden="true">
        <span class="hm-fk fn">戻す</span><span class="hm-fk">あ</span><span class="hm-fk active">か</span><span class="hm-fk">さ</span><span class="hm-fk fn">⌫</span>
        <span class="hm-fk fn">←</span><span class="hm-fk">た</span><span class="hm-fk">な</span><span class="hm-fk">は</span><span class="hm-fk fn">→</span>
        <span class="hm-fk fn">あA1</span><span class="hm-fk">ま</span><span class="hm-fk">や</span><span class="hm-fk">ら</span><span class="hm-fk fn">空白</span>
        <span class="hm-fk fn">🌐</span><span class="hm-fk fn">゛゜小</span><span class="hm-fk">わ</span><span class="hm-fk">、。</span><span class="hm-fk active">確定</span>
      </div>
      <div class="hm-sysbar"><span>12 キー・フリック入力</span><span>${MIC_SVG}</span></div>
    `;
    if (cap) {
      cap.textContent = [
        '原生 12 键日语フリック（五瓣十字滑行 + 浊音小假名循环）与罗马字一键切换。',
        'Authentic 12-Key Japanese Kana Flick with 5-way petals, dakuten cycle & Romaji toggle.',
        '本格的な 12キー・フリック入力（濁点/小文字循環）とローマ字切替を標準搭載。',
      ][idx];
    }
  } else if (heroMobMode === 'en') {
    phone.innerHTML = `
      <div class="hm-screen-top">See you <span class="hd-inline-code">tommorow</span> morning</div>
      <div class="hm-en-slots">
        <span>"tommorow"</span>
        <span class="best">tomorrow</span>
        <span>tomorrow's</span>
      </div>
      <div class="hm-keys-grid" aria-hidden="true">
        <div class="hm-krow">${['Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P'].map((k) => `<span class="hm-k${k === 'O' ? ' hot' : ''}">${k}</span>`).join('')}</div>
        <div class="hm-krow">${['A', 'S', 'D', 'F', 'G', 'H', 'J', 'K', 'L'].map((k) => `<span class="hm-k">${k}</span>`).join('')}</div>
        <div class="hm-krow"><span class="hm-k wide">⇧</span>${['Z', 'X', 'C', 'V', 'B', 'N', 'M'].map((k) => `<span class="hm-k">${k}</span>`).join('')}<span class="hm-k wide">⌫</span></div>
        <div class="hm-krow"><span class="hm-k wide">123</span><span class="hm-k" style="flex:4.2">English · Space</span><span class="hm-k wide">↵</span></div>
      </div>
      <div class="hm-sysbar"><span>120K 3-Slot · 99.2% Fix</span><span>${MIC_SVG}</span></div>
    `;
    if (cap) {
      cap.textContent = [
        '12 万词移动三栏英语：99.2% 错拼纠错、100% 缩略词补全、空格纠错退格秒撤。',
        '120k Mobile 3-slot English: 99.2% typo fix, 100% contractions, instant Backspace undo.',
        '12 万語モバイル英語 3 枠：99.2% 誤打補正・100% 短縮形・スペース確定後の即戻し。',
      ][idx];
    }
  } else {
    phone.innerHTML = `
      <div class="hm-screen-top">帮我把这份 proposal 发给東京チーム。</div>
      <div class="hm-kb-bar">
        <div class="hm-seg"><span>${['单语', 'Base', '単言語'][idx]}</span><span class="on">${['AI 混输', 'AI Mixed', 'AI 混在'][idx]}</span></div>
        <span style="color:var(--accent)">${['简繁自动 · LAN 1.7B', 'Auto CN/TW · LAN', '簡繁自動・LAN'][idx]}</span>
      </div>
      <div class="hm-voice-stage">
        <div class="hm-wave-card">${waveBarsHtml()}</div>
        <div class="hm-voice-status">${['正在离线聆听 · 00:03', 'Listening Offline · 00:03', 'オフライン認識中 · 00:03'][idx]}</div>
        <div class="hm-voice-sub">${['方案 B 键盘原位展开 · 零悬浮胶囊 · 0 MB 直连 PC', 'Option B in-keyboard panel · Zero floating pill', 'キーボード原位展開・フローティング不要'][idx]}</div>
        <div class="hm-voice-actions">
          <span class="hm-action-sq">⌨</span>
          <span class="hm-action-commit">${['完成并上屏', 'Commit Text', '確定して入力'][idx]}</span>
          <span class="hm-action-sq">⌫</span>
        </div>
      </div>
      <div class="hm-sysbar"><span>🌐 中 / EN / 日</span><span>${MIC_SVG}</span></div>
    `;
    if (cap) {
      cap.textContent = [
        '方案 B 原生内嵌语音：点击键盘右下角原生图标在键盘区原位展开，横竖屏零高度跳动。',
        'Option B native voice: tap the bottom-corner mic to swap the keyboard area in-place with zero jump.',
        '右下角の標準マイクからキーボード領域を原位切替。画面のガタつき・浮遊カプセルなし。',
      ][idx];
    }
  }
}

/* ==================== Playground & 13 Skins ==================== */
function getSkin() {
  return SKINS.find((s) => s.id === activeSkinId) || SKINS[0];
}

function renderSkinGrid() {
  const idx = langIdx();
  const grid = $('#skin-grid');
  const meta = $('#skin-current-meta');
  if (!grid) return;
  const current = getSkin();
  if (meta) meta.textContent = `${current.name[idx]} · ${current.tagline[idx]}`;
  grid.innerHTML = SKINS.map((s) => `
    <button type="button" class="skin-chip" data-skin="${s.id}" aria-pressed="${s.id === activeSkinId}">
      <span class="skin-swatch" aria-hidden="true"><i style="background:${s.bg}"></i><i style="background:${s.accent}"></i></span>
      <span>${s.name[idx]}</span>
    </button>
  `).join('');
}

function renderPlayground() {
  const idx = langIdx();
  const sc = SCENARIOS[activeScenario] || SCENARIOS.ai;
  const skin = getSkin();

  const edText = $('#mock-editor-text');
  const edPre = $('#mock-inline-preedit');
  if (edText) edText.textContent = sc.editor[idx];
  if (edPre) edPre.textContent = sc.inline;

  const hint = $('#stage-hint');
  if (hint) hint.textContent = sc.hint[idx];

  const deskEl = $('#ime-preview');
  const mobEl = $('#mobile-preview');
  if (!deskEl || !mobEl) return;

  if (activeDeviceView === 'desktop') {
    deskEl.hidden = false;
    mobEl.hidden = true;
    deskEl.style.background = skin.bg;
    deskEl.style.borderColor = skin.border;
    deskEl.style.color = skin.text;
    deskEl.style.borderRadius = `${skin.radius}px`;

    if (sc.kind === 'voice_inline') {
      deskEl.innerHTML = `
        <div class="voice-inline-row1">
          <span class="v-track-pill" style="background:${skin.accent};color:${skin.id === 'high_contrast' ? '#000' : '#fff'}">${MIC_SVG}<span>${['AI 语音', 'AI Voice', 'AI 音声'][idx]}</span></span>
          <span class="v-var-pill" style="background:${skin.hBg};border-color:${skin.border};color:${skin.hText === 'transparent' ? skin.text : skin.hText}">${['自动简繁', 'Auto CN/TW', '自動判定'][idx]}</span>
          ${waveBarsHtml(skin.accent)}
          <span class="v-timer" style="color:${skin.accent}">00:04</span>
          <span class="v-commit-pill" style="background:${skin.accent};color:${skin.id === 'high_contrast' ? '#000' : '#fff'}">${['上屏 ↵', 'Commit ↵', '確定 ↵'][idx]}</span>
          <span class="v-close-pill" style="background:${skin.hBg};color:${skin.label}">×</span>
        </div>
        <div class="voice-inline-row2" style="border-top-color:${skin.border};color:${skin.label}">
          <span>${sc.fullpy}</span>
          <span>${['离线实测 180 ms', '180 ms Offline', 'オフライン 180 ms'][idx]}</span>
        </div>
      `;
    } else {
      const candsHtml = sc.cands.map((c, i) => {
        const isFirst = i === 0;
        let sty = `color:${skin.text};`;
        if (isFirst) {
          if (skin.style === 'bar') sty = `background:${skin.hBg};color:${skin.hText};border-left:3.5px solid ${skin.accent};font-weight:700;`;
          else if (skin.style === 'underline') sty = `color:${skin.hText};border-bottom:2.5px solid ${skin.accent};border-radius:0;font-weight:700;`;
          else sty = `background:${skin.hBg};color:${skin.hText};font-weight:700;`;
        }
        return `<span class="ime-cand" style="${sty}">
          <span class="lbl" style="color:${isFirst && skin.hText === '#FFFFFF' ? '#e5eeff' : skin.label}">${i + 1}</span>
          <span>${c.text}</span>
          ${c.comment ? `<span class="tag" style="background:${skin.accent}22;color:${skin.accent}">${c.comment}</span>` : ''}
        </span>`;
      }).join('');

      deskEl.innerHTML = `
        <div class="ime-top">
          <div class="ime-preedit-wrap">
            <span class="ime-preedit" style="color:${skin.accent}">${sc.preedit}</span>
            <span class="ime-fullpy" style="color:${skin.label}">${sc.fullpy}</span>
          </div>
          <div class="hd-head-tools">
            <span class="ime-mode-pill" style="background:${skin.accent}20;color:${skin.accent}">${sc.mode}</span>
            <span class="hd-icon-btn" style="background:${skin.hBg};border-color:${skin.border};color:${skin.label}">${MIC_SVG}</span>
          </div>
        </div>
        <div class="ime-divider" style="background:${skin.border}"></div>
        <div class="ime-cands">${candsHtml}</div>
      `;
    }
  } else {
    deskEl.hidden = true;
    mobEl.hidden = false;
    mobEl.style.background = skin.bg;
    mobEl.style.borderColor = skin.border;
    mobEl.style.color = skin.text;

    if (sc.kind === 'voice_inline') {
      mobEl.innerHTML = `
        <div class="hm-kb-bar" style="background:${skin.bg};border-bottom-color:${skin.border}">
          <div class="hm-seg" style="background:${skin.hBg};border-color:${skin.border}">
            <span style="color:${skin.label}">${['单语', 'Base', '単言語'][idx]}</span>
            <span class="on" style="background:${skin.accent};color:${skin.id === 'high_contrast' ? '#000' : '#fff'}">${['AI 混输', 'AI Mixed', 'AI 混在'][idx]}</span>
          </div>
          <span style="color:${skin.accent};font-size:0.8rem">LAN 1.7B</span>
        </div>
        <div class="hm-voice-stage" style="background:${skin.bg}">
          <div class="hm-wave-card" style="background:${skin.hBg};border-color:${skin.accent}55">${waveBarsHtml(skin.accent)}</div>
          <div class="hm-voice-status" style="color:${skin.text}">${['正在离线聆听 · 00:04', 'Listening Offline · 00:04', 'オフライン認識中 · 00:04'][idx]}</div>
          <div class="hm-voice-sub" style="color:${skin.label}">${['方案 B 键盘原位展开 · 同步跟随当前皮肤', 'Option B embedded voice follows active skin', '現在のテーマに連動する原位展開パネル'][idx]}</div>
          <div class="hm-voice-actions">
            <span class="hm-action-sq" style="background:${skin.hBg};border-color:${skin.border};color:${skin.text}">⌨</span>
            <span class="hm-action-commit" style="background:${skin.accent};color:${skin.id === 'high_contrast' ? '#000' : '#fff'}">${['完成并上屏', 'Commit Text', '確定して入力'][idx]}</span>
            <span class="hm-action-sq" style="background:${skin.hBg};border-color:${skin.border};color:${skin.text}">⌫</span>
          </div>
        </div>
        <div class="hm-sysbar" style="background:${skin.bg};border-top-color:${skin.border};color:${skin.label}"><span>🌐 中 / EN / 日</span><span>${MIC_SVG}</span></div>
      `;
    } else if (sc.kind === 'ja_bunsetsu') {
      const mCands = sc.mobCands || sc.cands;
      mobEl.innerHTML = `
        <div class="hm-kb-bar" style="background:${skin.bg};border-bottom-color:${skin.border}">
          ${mCands.slice(0, 2).map((c, i) => `<span style="color:${i === 0 ? skin.accent : skin.label};font-weight:${i === 0 ? 800 : 600}">${c.text}</span>`).join('')}
        </div>
        <div class="hm-flick-grid" style="background:${skin.dark ? '#0a1120' : '#e6eef9'}">
          ${['戻す', 'あ', 'か', 'さ', '⌫', '←', 'た', 'な', 'は', '→', 'あA1', 'ま', 'や', 'ら', '空白', '🌐', '゛゜小', 'わ', '、。', '確定'].map((k, i) => {
            const isAct = k === 'か' || k === '確定';
            const st = isAct
              ? `background:${skin.accent};color:${skin.id === 'high_contrast' ? '#000' : '#fff'};border-color:${skin.accent}`
              : `background:${skin.bg};color:${skin.text};border-color:${skin.border}`;
            return `<span class="hm-fk" style="${st}">${k}</span>`;
          }).join('')}
        </div>
        <div class="hm-sysbar" style="background:${skin.bg};border-top-color:${skin.border};color:${skin.label}"><span>12 キー・フリック</span><span>${MIC_SVG}</span></div>
      `;
    } else if (sc.kind === 'en_3slot') {
      mobEl.innerHTML = `
        <div class="hm-en-slots" style="background:${skin.bg};border-bottom-color:${skin.border}">
          <span style="color:${skin.label}">${sc.cands[0].text}</span>
          <span class="best" style="background:${skin.accent};color:${skin.id === 'high_contrast' ? '#000' : '#fff'}">${sc.cands[1].text}</span>
          <span style="color:${skin.label}">${sc.cands[2].text}</span>
        </div>
        <div class="hm-keys-grid" style="background:${skin.dark ? '#0a1120' : '#e6eef9'}">
          ${[
            ['Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P'],
            ['A', 'S', 'D', 'F', 'G', 'H', 'J', 'K', 'L'],
            ['⇧', 'Z', 'X', 'C', 'V', 'B', 'N', 'M', '⌫'],
          ].map((row) => `<div class="hm-krow">${row.map((k) => `<span class="hm-k" style="background:${skin.bg};color:${skin.text};border-color:${skin.border}">${k}</span>`).join('')}</div>`).join('')}
          <div class="hm-krow">
            <span class="hm-k wide" style="background:${skin.hBg};color:${skin.text};border-color:${skin.border}">123</span>
            <span class="hm-k" style="flex:4;background:${skin.bg};color:${skin.accent};border-color:${skin.border}">English · 99.2%</span>
            <span class="hm-k wide" style="background:${skin.accent};color:${skin.id === 'high_contrast' ? '#000' : '#fff'};border-color:${skin.accent}">↵</span>
          </div>
        </div>
        <div class="hm-sysbar" style="background:${skin.bg};border-top-color:${skin.border};color:${skin.label}"><span>🌐 中 / EN / 日</span><span>${MIC_SVG}</span></div>
      `;
    } else {
      mobEl.innerHTML = `
        <div class="hm-kb-bar" style="background:${skin.bg};border-bottom-color:${skin.border};justify-content:flex-start;gap:12px;overflow:hidden">
          ${sc.cands.slice(0, 3).map((c, i) => `<span style="white-space:nowrap;color:${i === 0 ? skin.accent : skin.label};font-weight:${i === 0 ? 800 : 600}">${c.text}</span>`).join('')}
        </div>
        <div class="hm-keys-grid" style="background:${skin.dark ? '#0a1120' : '#e6eef9'}">
          ${[
            ['Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P'],
            ['A', 'S', 'D', 'F', 'G', 'H', 'J', 'K', 'L'],
            ['⇧', 'Z', 'X', 'C', 'V', 'B', 'N', 'M', '⌫'],
          ].map((row) => `<div class="hm-krow">${row.map((k) => `<span class="hm-k" style="background:${skin.bg};color:${skin.text};border-color:${skin.border}">${k}</span>`).join('')}</div>`).join('')}
          <div class="hm-krow">
            <span class="hm-k wide" style="background:${skin.hBg};color:${skin.text};border-color:${skin.border}">123</span>
            <span class="hm-k" style="flex:4;background:${skin.bg};color:${skin.accent};border-color:${skin.border}">星语 · ${sc.mode}</span>
            <span class="hm-k wide" style="background:${skin.accent};color:${skin.id === 'high_contrast' ? '#000' : '#fff'};border-color:${skin.accent}">↵</span>
          </div>
        </div>
        <div class="hm-sysbar" style="background:${skin.bg};border-top-color:${skin.border};color:${skin.label}"><span>🌐 中 / EN / 日</span><span>${MIC_SVG}</span></div>
      `;
    }
  }
}

/* ==================== Benchmarks ==================== */
function renderBenchmarks() {
  const idx = langIdx();
  const ds = BENCH_DATASETS[activeBench] || BENCH_DATASETS.desktop;
  const kpisEl = $('#bench-kpis');
  const barsEl = $('#bench-bars');
  const expBtn = $('#bench-expand-btn');
  if (!kpisEl || !barsEl) return;

  kpisEl.innerHTML = ds.kpis.map((k) => `
    <div class="bench-kpi">
      <div class="bench-kpi-lbl">${k.lbl[idx]}</div>
      <div class="bench-kpi-val">${k.val}</div>
      <div class="bench-kpi-sub">${k.sub[idx]}</div>
    </div>
  `).join('');

  const visibleRows = ds.expandable && !benchExpanded ? ds.rows.slice(0, 6) : ds.rows;
  barsEl.innerHTML = visibleRows.map((r) => `
    <div class="bench-row">
      <div class="bench-row-head">
        <span>${r.name[idx]} <small style="color:var(--ink-muted);font-weight:600">(${r.n})</small></span>
        <span class="bench-row-meta">
          <span style="color:var(--accent)">${r.xy.toFixed(r.xy === 100 ? 1 : 2)}%</span>
          <span style="color:var(--ink-muted)">vs ${r.base.toFixed(2)}%</span>
          <span class="bench-delta ${r.pos ? 'pos' : 'neg'}">${r.delta}</span>
          <span style="color:var(--ink-muted);font-size:0.82rem">${r.cacc}</span>
        </span>
      </div>
      <div class="bench-track-pair" aria-hidden="true">
        <div class="bench-track"><div class="bench-fill xy" style="width:${Math.max(2, Math.min(100, r.xy))}%"></div></div>
        <div class="bench-track"><div class="bench-fill base" style="width:${Math.max(2, Math.min(100, r.base))}%"></div></div>
      </div>
    </div>
  `).join('');

  if (expBtn) {
    expBtn.hidden = !ds.expandable;
    if (ds.expandable) {
      expBtn.textContent = benchExpanded
        ? ['收起至前 6 项重点场景', 'Collapse to top 6 categories', '上位 6 分類に折りたたむ'][idx]
        : ['展开全部 12 类细分（含日常口语与专名实况）', 'Show all 12 categories (incl. casual chat & entities)', '全 12 分類をすべて表示'][idx];
    }
  }
}

/* ==================== Studio Settings Visuals ==================== */
function renderStudio() {
  const idx = langIdx();
  const wf = WORKFLOWS[activeFeature] || WORKFLOWS.voice;
  const setTxt = (sel, text) => { const el = $(sel); if (el) el.textContent = text; };
  setTxt('#workflow-chrome-title', wf.chrome[idx]);
  setTxt('#workflow-title', wf.title[idx]);
  setTxt('#workflow-description', wf.desc[idx]);
  setTxt('#workflow-spec1', wf.spec1[idx]);
  setTxt('#workflow-spec2', wf.spec2[idx]);
  setTxt('#workflow-spec3', wf.spec3[idx]);

  const panel = $('#workflow-panel');
  if (panel) panel.setAttribute('aria-labelledby', `tab-${activeFeature}`);

  const mock = $('#studio-ui-mock');
  if (!mock) return;
  mock.innerHTML = wf.rows.map((r) => `
    <div class="sm-row">
      <div>
        <strong>${r.t[idx]}</strong>
        <span>${r.s[idx]}</span>
      </div>
      ${r.kbd ? `<span class="sm-kbd">${r.kbd}</span>` : `<span class="sm-toggle">${r.toggle[idx]}</span>`}
    </div>
  `).join('');
}

function renderDictGrid() {
  const grid = $('#dict-grid');
  if (!grid) return;
  grid.innerHTML = EXTRA_DICTS.map(([name, id, lic]) => `
    <div class="dict-pill">
      <strong>${name}</strong>
      <span>${id} · ${lic}</span>
    </div>
  `).join('');
}

/* ==================== Accessible Tablist Controller (MWG Keyboard + until-found) ==================== */
function bindTablist(containerSel, onSelect) {
  const container = $(containerSel);
  if (!container) return;
  const tabs = () => Array.from(container.querySelectorAll('[role="tab"]'));

  const activate = (tab, moveFocus = false) => {
    tabs().forEach((t) => {
      const sel = t === tab;
      t.setAttribute('aria-selected', sel ? 'true' : 'false');
      t.tabIndex = sel ? 0 : -1;
    });
    if (moveFocus) tab.focus();
    onSelect(tab);
  };

  container.addEventListener('click', (e) => {
    const tab = e.target.closest('[role="tab"]');
    if (tab) activate(tab, false);
  });

  container.addEventListener('keydown', (e) => {
    const list = tabs();
    const i = list.indexOf(document.activeElement);
    if (i < 0) return;
    let next = -1;
    if (e.key === 'ArrowRight') next = (i + 1) % list.length;
    else if (e.key === 'ArrowLeft') next = (i - 1 + list.length) % list.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = list.length - 1;
    if (next >= 0) {
      e.preventDefault();
      activate(list[next], true);
    }
  });

  return activate;
}

function setAiVoicePanel(key) {
  activeAiVoiceTab = key;
  const pVoice = $('#av-panel-voice');
  const pLocal = $('#av-panel-localai');
  if (pVoice && pLocal) {
    if (key === 'voice') {
      pVoice.removeAttribute('hidden');
      pLocal.setAttribute('hidden', 'until-found');
    } else {
      pLocal.removeAttribute('hidden');
      pVoice.setAttribute('hidden', 'until-found');
    }
  }
}

/* ==================== Live GitHub Releases Hydration ==================== */
function fmtMB(bytes) {
  return bytes ? `${(bytes / (1024 * 1024)).toFixed(1)} MB` : '';
}

async function hydrateRelease() {
  try {
    const resp = await fetch(RELEASES_API, { headers: { Accept: 'application/vnd.github+json' } });
    if (!resp.ok) return;
    const data = await resp.json();
    if (!data || !data.tag_name) return;
    hydratedTag = data.tag_name;
    updateReleaseLine();

    const assets = Array.isArray(data.assets) ? data.assets : [];
    const findAsset = (re) => assets.find((a) => re.test(a.name || ''));

    const winExe = findAsset(/Setup-x64\.exe$/i);
    const winZip = findAsset(/Portable-x64\.zip$/i);
    const winSha = findAsset(/Setup-x64\.exe\.sha256$/i);
    const macDmg = findAsset(/macOS-Universal2-signed-notarized\.dmg$/i);
    const macZip = findAsset(/macOS-Universal2-signed-notarized\.zip$/i);
    const apk = findAsset(/Android-arm64\.apk$/i);
    const apkSha = findAsset(/Android-arm64\.apk\.sha256$/i);
    const sums = findAsset(/^SHA256SUMS\.txt$/i);

    const setHref = (sel, asset) => {
      const el = $(sel);
      const url = asset && safeGitHubReleaseUrl(asset.browser_download_url);
      if (el && url) {
        el.href = url;
        el.hidden = false;
      }
    };

    setHref('#dl-win-setup', winExe);
    setHref('#dl-win-portable', winZip);
    setHref('#dl-win-sha', winSha);
    setHref('#dl-mac', macDmg);
    setHref('#dl-mac-zip', macZip);
    setHref('#dl-android', apk);
    setHref('#dl-android-sha', apkSha);
    setHref('#dl-checksums', sums || { browser_download_url: data.html_url || RELEASES_PAGE });

    const wMeta = $('#win-version');
    if (wMeta && winExe) wMeta.textContent = `${hydratedTag} · x64 + x86 WoW64 · ${fmtMB(winExe.size)}`;
    const mMeta = $('#mac-version');
    if (mMeta && macDmg) mMeta.textContent = `${hydratedTag} · Apple Silicon & Intel · ${fmtMB(macDmg.size)}`;
    const aMeta = $('#android-version');
    if (aMeta && apk) aMeta.textContent = `${hydratedTag} · arm64-v8a · ${fmtMB(apk.size)}`;
  } catch { /* Graceful fallback to static v1.4.0 links */ }
}

/* ==================== Init ==================== */
document.addEventListener('DOMContentLoaded', () => {
  // Language cycle
  const langBtn = $('#language');
  if (langBtn) {
    langBtn.addEventListener('click', () => {
      lang = LANGS[(LANGS.indexOf(lang) + 1) % LANGS.length];
      try { localStorage.setItem('xingyu-site-lang', lang); } catch {}
      applyLanguage();
    });
  }

  // Theme cycle
  const themeBtn = $('#theme-toggle');
  if (themeBtn) {
    themeBtn.addEventListener('click', () => {
      themeMode = THEMES[(THEMES.indexOf(themeMode) + 1) % THEMES.length];
      try { localStorage.setItem('xingyu-site-theme', themeMode); } catch {}
      applyTheme();
    });
  }

  // Mobile popover nav close on click
  const menu = $('#site-menu');
  if (menu) {
    menu.addEventListener('click', (e) => {
      if (e.target.closest('a') && typeof menu.hidePopover === 'function' && menu.matches(':popover-open')) {
        menu.hidePopover();
      }
    });
  }

  // Hero desktop & mobile switches
  $$('[data-hero-desk]').forEach((btn) => {
    btn.addEventListener('click', () => {
      heroDeskMode = btn.dataset.heroDesk;
      $$('[data-hero-desk]').forEach((b) => b.setAttribute('aria-pressed', String(b === btn)));
      renderHeroDesktop();
    });
  });

  $$('[data-hero-mob]').forEach((btn) => {
    btn.addEventListener('click', () => {
      heroMobMode = btn.dataset.heroMob;
      $$('[data-hero-mob]').forEach((b) => b.setAttribute('aria-pressed', String(b === btn)));
      renderHeroMobile();
    });
  });

  // Playground tabs, device switch & skins
  bindTablist('#scenario-tabs', (tab) => {
    activeScenario = tab.dataset.scenario;
    const panel = $('#scenario-tabpanel');
    if (panel) panel.setAttribute('aria-labelledby', tab.id);
    renderPlayground();
  });

  $$('.device-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      activeDeviceView = btn.dataset.view;
      $$('.device-btn').forEach((b) => b.setAttribute('aria-pressed', String(b === btn)));
      renderPlayground();
    });
  });

  const skinGrid = $('#skin-grid');
  if (skinGrid) {
    skinGrid.addEventListener('click', (e) => {
      const chip = e.target.closest('[data-skin]');
      if (!chip) return;
      activeSkinId = chip.dataset.skin;
      renderSkinGrid();
      renderPlayground();
    });
  }

  // Dual-Track Voice & Local AI tabs with hidden="until-found" + beforematch sync
  const activateAv = bindTablist('#aivoice-tabs', (tab) => setAiVoicePanel(tab.dataset.av));
  const pLocal = $('#av-panel-localai');
  if (pLocal) {
    pLocal.addEventListener('beforematch', () => {
      const tab = $('#av-tab-localai');
      if (tab && activateAv) activateAv(tab, false);
    });
  }
  const pVoice = $('#av-panel-voice');
  if (pVoice) {
    pVoice.addEventListener('beforematch', () => {
      const tab = $('#av-tab-voice');
      if (tab && activateAv) activateAv(tab, false);
    });
  }

  // Benchmarks tabs & expand
  bindTablist('#bench-tabs', (tab) => {
    activeBench = tab.dataset.bench;
    benchExpanded = false;
    renderBenchmarks();
  });
  const expBtn = $('#bench-expand-btn');
  if (expBtn) {
    expBtn.addEventListener('click', () => {
      benchExpanded = !benchExpanded;
      renderBenchmarks();
    });
  }

  // Studio tabs
  bindTablist('#studio-tabs', (tab) => {
    activeFeature = tab.dataset.feature;
    renderStudio();
  });

  applyLanguage();
  hydrateRelease();
});
