/* 星语输入法 · XingYu IME — Starlight Porcelain Interactive Script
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

/* Verified zero-3-gram-leakage paired benchmarks (100% offline, n=9,350 & n=265) */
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
        sub: ['基线 36.98% · <strong>+27.55%</strong>（Top-9 71.70%）', 'Baseline 36.98% · <strong>+27.55%</strong> (Top-9 71.70%)', '基準 36.98% · <strong>+27.55%</strong>（Top-9 71.70%）'],
      },
      {
        lbl: ['逐字准确率 CharAcc', 'Character Accuracy', '文字単位精度'],
        val: '78.51%',
        sub: ['基线 56.43% · <strong>+22.08%</strong>', 'Baseline 56.43% · <strong>+22.08%</strong>', '基準 56.43% · <strong>+22.08%</strong>'],
      },
      {
        lbl: ['单方独胜比（Only-Wins）', 'Head-to-Head Wins', '単独勝利比'],
        val: '7.08×',
        sub: ['星语独胜 <strong>85</strong> vs 基线 12', 'XingYu <strong>85</strong> vs Baseline 12', '星語 <strong>85</strong> vs 基準 12'],
      },
    ],
    expandable: false,
    rows: [
      { name: ['移动同源整句 Top-1', 'Mobile Paired Top-1', 'モバイル同源 Top-1'], n: 'n = 265', xy: 64.53, base: 36.98, delta: '+27.55%', pos: true, cacc: 'Top-9: 71.70%' },
      { name: ['移动同源逐字准确率', 'Mobile Character Accuracy', 'モバイル文字精度'], n: 'n = 265', xy: 78.51, base: 56.43, delta: '+22.08%', pos: true, cacc: '100% 离线引擎' },
      { name: ['双端独胜胜率占比', 'Head-to-Head Win Share', '単独勝利シェア'], n: '85 : 12', xy: 87.63, base: 12.37, delta: '7.08×', pos: true, cacc: '系统级单行交互' },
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
        sub: ['密码 / API Key / 链接 <strong>0 泄露</strong>', 'Secrets / Keys / URLs <strong>0 Leaks</strong>', '機密・キー・URL <strong>漏洩 0 件</strong>'],
      },
    ],
    expandable: false,
    rows: [
      { name: ['OOV 新短语学习后 Top-1', 'OOV Recall (After vs Before)', 'OOV 新語記憶（学習前後）'], n: '20 / 20', xy: 100.0, base: 70.0, delta: '+30.0%', pos: true, cacc: '100% 本地闭环' },
      { name: ['退格重打纠错命中率', 'Retype Correction Hit Rate', '修正再変換ヒット率'], n: '8 / 10', xy: 80.0, base: 0.0, delta: '+80.0%', pos: true, cacc: '支持单条遗忘' },
      { name: ['敏感凭据与 PII 拦截率', 'PII & Credential Block Rate', '機密文字列ブロック率'], n: '0 Leaks', xy: 100.0, base: 0.0, delta: '0 泄露', pos: true, cacc: '纯中文隐私清洗' },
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

/* 100% Universal Everyday Typing Scenarios */
const SCENARIOS = {
  quanpin: {
    mode: '全',
    editor: ['下班以后，', 'After work today, ', '仕事が終わったら、'],
    inline: 'jintianxwuqukandianying',
    preedit: "jin'tian'x'wu'qu'kan'dian'ying",
    fullpy: '[全拼整句 · INT8 重排]',
    cands: [{ text: '今天下午去看电影', comment: '' }, { text: '今天下午去看', comment: '' }, { text: '今天下午', comment: '' }, { text: '今天', comment: '' }, { text: '今', comment: '' }],
    hint: [
      '全拼默认开箱即用，支持超级简拼与长短句神经重排，无需翻页即可首选直出。',
      'Out-of-the-box Quanpin combines shorthand matching with INT8 neural reranking for accurate full-sentence output.',
      '標準全拼は略語と INT8 ニューラル再順位を統合し、長文も先頭候補から一発変換します。',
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
  partial: {
    mode: '词',
    editor: ['会议纪要定稿于', 'Meeting notes finalized for ', '議事録の確定日：'],
    inline: 'mingtian',
    preedit: "ming'tian",
    fullpy: '[桌面端 [ / ] 以词定字]',
    cands: [{ text: '明天', comment: '[ 明 / ] 天' }, { text: '名片', comment: '' }, { text: '鸣笛', comment: '' }, { text: '命途', comment: '' }, { text: '明', comment: '' }],
    hint: [
      '桌面端按 [ 选词首字、按 ] 选词尾字，轻松输入生僻单字；移动端则以系统级单行交互呈现干净候选条。',
      'On desktop, press [ for the first character or ] for the last character of a word; mobile keeps a clean single-row candidate strip.',
      'デスクトップでは [ / ] で語頭・語尾の単字確定が可能。モバイルはすっきりした単行候補バーを維持します。',
    ],
  },
  special: {
    mode: '特',
    editor: ['数词与拆字示例：', 'Numerals & radicals: ', '漢数字と部首逆引き：'],
    inline: 'Uhuohuo',
    preedit: "Uhuo'huo",
    fullpy: '[Shift+U 拆字 / Ctrl+Shift+R 人名]',
    cands: [{ text: '炎', comment: '火·火' }, { text: '焱', comment: '火·火·火' }, { text: '一百二十五', comment: '中文数词' }, { text: '张伟', comment: '人名模式' }, { text: '陈明', comment: '人名模式' }],
    hint: [
      'Shift+U 偏旁拆字反查生僻字，Ctrl+Shift+R 开启中文人名模式，并完整支持中文数词与量词精准直出。',
      'Shift+U looks up rare Hanzi by components, Ctrl+Shift+R enters Chinese Name Mode, plus crisp numeral & quantifier decoding.',
      'Shift+U の部首逆引き、Ctrl+Shift+R の人名モード、正確な漢数字変換を標準搭載。',
    ],
  },
  ai: {
    mode: 'AI',
    editor: ['整理待办：', 'Action items: ', 'タスク整理：'],
    inline: 'bang wo ba zhe duan hui yi ji yao zheng li cheng dai ban qing dan',
    preedit: 'bang wo ba zhe duan hui yi ji yao zheng li cheng dai ban qing dan',
    fullpy: '[按需私有 AI · 离机前 PII 脱敏]',
    cands: [{ text: '帮我把这段会议纪要整理成待办清单', comment: 'AI 优选' }, { text: '帮我把这段会议纪要整理成待办', comment: '' }],
    hint: [
      '默认完全关闭；仅在主动按下 Tab 或移动端 AI 键时，将当前输入串脱敏后发往自托管网关、OpenAI 兼容接口或本地 Ollama。',
      'Off by default; press Tab or the mobile AI key to call your own gateway, OpenAI-compatible API, or local Ollama with PII scrubbing.',
      '初期オフ。Tab / AI キー押下時のみ PII 除去付きで自ホスト・OpenAI 互換・Ollama へ接続します。',
    ],
  },
  japanese: {
    mode: '日',
    editor: ['出張予定：', 'Travel note: ', '出張予定：'],
    inline: 'tokyoshinkansen',
    preedit: 'tokyoshinkansen',
    fullpy: '[とうきょうしんかんせん · F6–F10]',
    cands: [{ text: '東京新幹線', comment: '複合変換' }, { text: 'とうきょうしんかんせん', comment: 'F6 ひら' }, { text: 'トウキョウシンカンセン', comment: 'F7 カタ' }, { text: '軟體工程', comment: '台湾正体' }],
    hint: [
      'Ctrl+Shift+J 进入专业日语模式，支持复合罗马音分词、小假名与 F6–F10 全半角转换；Ctrl+Shift+F 一键切换台湾正体。',
      'Ctrl+Shift+J enables Pro Japanese with compound Romaji segmentation and F6–F10 script conversion; Ctrl+Shift+F switches to Taiwan Traditional.',
      'Ctrl+Shift+J で複合ローマ字・F6〜F10 対応の日本語モード、Ctrl+Shift+F で台湾正体へ即時切替。',
    ],
  },
};

/* Exact 23 built-in commercial-safe open-source dictionaries from core/xingyu-core/src/extra_dicts.rs */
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
    img: 'studio-common',
    chrome: ['星语设置中心 · 输入方案与快捷键', 'XingYu Studio — Input Schemes', 'XingYu Studio — 入力方式'],
    title: ['全拼与八大双拼一键热切，全端自由改键', 'Quanpin & 8 Shuangpin schemes with custom hotkeys', '全拼・8種双拼の即時切替と自由なショートカット'],
    desc: [
      '默认全拼开箱即用，内置全部 8 套主流双拼与 11 组模糊音容错；Windows 与 macOS 均支持自由定制快捷键，全屏应用与终端自动智能兼容。',
      'Out-of-the-box Quanpin plus 8 built-in Shuangpin layouts, 11 fuzzy Pinyin pairs, fully customizable desktop hotkeys, and smart fullscreen/terminal handling.',
      '標準全拼に加え 8 種の双拼配列と 11 組のあいまい音を内蔵。Windows / macOS 両対応のカスタムショートカットを備えます。',
    ],
    spec1: ['全拼简拼 · 8 套主流双拼 · 小键盘数字与网址邮箱直通', 'Quanpin shorthand · 8 Shuangpin schemes · numpad URL/email completion', '全拼略語・8種双拼・テンキーでのメール/URL 補完'],
    spec2: ['Windows 永久 Shim 热更新，覆盖升级后旧窗口免重启生效', 'Windows hot-swap Shim upgrades running apps without restart', 'Windows 常駐 Shim により起動中アプリの再起動なしで更新反映'],
    spec3: ['科技品牌大小写规范、中文数词量词与终端默认英文切回', 'Tech brand casing, Chinese numerals & terminal auto-English', '技術ブランド補正・漢数字・ターミナル自動英数'],
  },
  appearance: {
    img: 'studio-appearance',
    chrome: ['星语设置中心 · 外观与悬浮栏', 'XingYu Studio — Appearance & Floating Bar', 'XingYu Studio — 外観とテーマ'],
    title: ['13 套内置主题与 1:1 实时预览', '13 built-in themes with 1:1 live preview', '13 種の内蔵テーマと 1:1 リアルタイムプレビュー'],
    desc: [
      '覆盖青瓷浅蓝、雾霭纯白、宣纸朱印、星夜深蓝与 WCAG AAA 高对比共 13 套主题，支持微调圆角、字重、间距并 1:1 实时同步至原生候选窗。',
      'Thirteen light, dark, paper, and WCAG AAA high-contrast skins with live tuning of radius, typography, and spacing synced 1:1 to native candidate windows.',
      '青磁ブルー・純白・和紙・星夜ダーク・WCAG AAA 高コントラストまで 13 種を内蔵。微調整が即座に候補窓へ反映されます。',
    ],
    spec1: ['支持跟随系统深浅色自动切换与保存个人自定义配色', 'Follows OS Light/Dark appearance · Save custom skin presets', 'OS 外観連動・カスタム配色保存'],
    spec2: ['悬停候选词一键置顶、隐去或恢复默认排序', 'Hover any candidate to pin, hide, or reset ordering', '候補ホバーで固定・非表示・初期化'],
    spec3: ['全屏专注与游戏场景自动隐藏悬浮状态条，零打扰', 'Auto-hides floating status bar in fullscreen apps', '全画面アプリ時はフローティングバーを自動非表示'],
  },
  dict: {
    img: 'studio-dict',
    chrome: ['星语设置中心 · 词库、自进化与 E2EE 同步', 'XingYu Studio — Dicts, Evolution & E2EE', 'XingYu Studio — 辞書・自己進化・E2EE'],
    title: ['23 套开源专业词库、本地自进化与 E2EE 同步', '23 open-source dicts, self-evolution & E2EE sync', '23 種の専門辞書・自己進化・E2EE 同期'],
    desc: [
      '按需装卸 23 套商业合规开源专业词库，支持五端本地导入自定义词表；随时查看本地自我进化词条、单条精准遗忘或手动触发零账号五端 E2EE 同步。',
      'Install 23 commercial-safe open-source specialty dicts on demand or import local wordlists across all 5 platforms. Inspect self-evolution stats, forget single entries, or trigger zero-account E2EE sync.',
      '23 種の専門辞書を任意導入でき、全 5 端末でローカル辞書取込に対応。自己進化の個別忘却や登録不要 E2EE 同期も一画面で完結。',
    ],
    spec1: ['23 套开源词库（CC-BY-4.0 / Unlicense / MIT）+ .dict.yaml / .txt / .tsv 导入', '23 open-source dicts + local .dict.yaml / .txt / .tsv import', '23 種の専門辞書＋ローカル辞書インポート'],
    spec2: ['本地自我进化纯中文脱敏清洗，随时单条遗忘或一键清空', 'On-device self-evolution with pure-CJK PII filter, forgettable & clearable', 'ローカル自己進化は機密除外済・個別忘却＆全消去対応'],
    spec3: ['零账号五端 E2EE 同步（文件夹 / WebDAV / 局域网），默认关闭', 'Opt-in zero-account E2EE sync (Folder / WebDAV / LAN)', '登録不要 5 端末 E2EE 同期（初期オフ・手動実行）'],
  },
  ai: {
    img: 'studio-ai',
    chrome: ['星语设置中心 · 按需私有 AI 混输', 'XingYu Studio — Opt-in Private AI', 'XingYu Studio — プライベート AI'],
    title: ['按需私有 AI 混输，离机前自动脱敏', 'Opt-in private AI with pre-dispatch PII scrubbing', 'オンデマンド AI と送信前ローカル PII 除去'],
    desc: [
      '默认完全关闭、日常打字零联网；仅在主动按下 Tab 或移动端 AI 键时，将当前输入串发往自托管推理网关、OpenAI 兼容接口或本地 Ollama，离机前自动剔除敏感信息。',
      'Disabled by default with zero background traffic. Triggered strictly via Tab or the mobile AI key to call your own gateway, OpenAI-compatible API, or local Ollama with automatic PII scrubbing.',
      '初期オフで常時オフライン動作。Tab / AI キー押下時のみ自ホスト・OpenAI 互換・Ollama へ送信前 PII 除去付きで接続します。',
    ],
    spec1: ['兼容 OpenAI 协议、本地 Ollama 与自托管推理服务', 'Supports OpenAI-compatible APIs, local Ollama, and custom gateways', 'OpenAI 互換・ローカル Ollama・自ホスト API に対応'],
    spec2: ['AI API 密钥严格仅留本机，永不写入同步密文或备份文件', 'AI API keys stay strictly on-device and never enter sync vaults', 'AI キーは端末内限定・同期やバックアップから完全除外'],
    spec3: ['内置本地缓存与亚毫秒离线引擎兜底，断网依旧流畅', 'Local LRU cache + sub-ms offline fallback keep typing instant offline', 'ローカルキャッシュ＋オフラインエンジンで断線時も快適'],
  },
};

let lang = 'zh';
let themeMode = 'light';
let activeBench = 'desktop';
let benchExpanded = false;
let activeScenario = 'quanpin';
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
  $('#mock-inline-preedit').textContent = sc.inline;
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

    $('#ime-preedit').textContent = sc.preedit;
    $('#ime-fullpy').textContent = sc.fullpy;
    $('#ime-fullpy').style.color = sk.label;
    $('#ime-mode-badge').textContent = sc.mode;
    $('#ime-mode-badge').style.color = sk.accent;
    $('#ime-divider').style.background = sk.border;

    const styleClass = sk.style === 'bar' ? 'style-bar' : sk.style === 'underline' ? 'style-underline' : '';
    $('#ime-cands').innerHTML = sc.cands.map((c, i) => `
      <span class="ime-cand${i === 0 ? ` is-active ${styleClass}` : ''}"
        style="${i === 0
          ? `background:${sk.hBg};color:${sk.hText};border-radius:${Math.max(4, sk.radius - 3)}px;font-weight:700;--cand-accent:${sk.accent};`
          : `color:${sk.text};`}">
        <span class="ime-cand-idx" style="color:${i === 0 ? (sk.hText === '#FFFFFF' ? '#FFFFFF' : sk.accent) : sk.label};">${i + 1}</span>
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
    $('#mobile-sim-chevron').style.color = sk.label;
    $('#mobile-sim-cands').innerHTML = sc.cands.map((c, i) => `
      <span class="mobile-sim-cand${i === 0 ? ' is-active' : ''}"
        style="${i === 0 ? `background:${sk.hBg};color:${sk.hText};` : `color:${sk.text};`}">${c.text}</span>
    `).join('');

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
        <span class="ms-key w-space" style="background:${keyBg};color:${sk.label};">${['空格', 'space', '空白'][idx]}</span>
        <span class="ms-key w-ai" style="background:${sk.text};color:${sk.bg};">AI</span>
        <span class="ms-key w-ret" style="background:${sk.accent};color:#FFFFFF;">${['发送', 'Send', '送信'][idx]}</span>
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

const WORKFLOW_PANELS = {
  common: {
    nav: 0,
    head: ['常规输入与快捷键', 'General & Hotkeys', '基本設定・ショートカット'],
    badge: ['即时热生效', 'Live Reload', '即時反映'],
    rows: [
      { t: ['拼音方案', 'Input Scheme', '入力方式'], s: ['全拼默认开箱即用，一键切换 8 套主流双拼', 'Quanpin + 8 built-in Shuangpin schemes', '全拼＋8種の双拼を即時切替'], chip: ['全拼 / 8 套双拼', 'Quanpin / 8 SP', '全拼 / 8種双拼'] },
      { t: ['小键盘数字与网址邮箱直通', 'Numpad URL & Email Completion', 'テンキーでのメール/URL 補完'], s: ['主键盘与右侧小键盘数字标点无缝进入输入框并自动补全', 'Main & numpad digits enter URL/email completion seamlessly', 'メインキー・テンキー両対応で自動補完'], on: true },
      { t: ['全端自定义快捷键', 'Customizable Desktop Hotkeys', 'カスタムショートカット'], s: ['Shift 切中英 · 独立 Caps Lock · 自由改键防冲突', 'Shift CN/EN · Independent Caps Lock · Rebindable', 'Shift 切替・独立 Caps Lock・自由割当'], chip: ['Shift · Caps', 'Shift · Caps', 'Shift · Caps'] },
      { t: ['Windows 免重启热更新核心', 'Windows Hot-Swap Shim Core', 'Windows ホットスワップ更新'], s: ['覆盖升级后，已打开的浏览器与编辑器窗口自动生效', 'Running apps pick up upgrades automatically without restart', '起動中アプリの再起動不要で更新反映'], on: true },
    ],
  },
  appearance: {
    nav: 1,
    head: ['外观、主题与悬浮栏', 'Appearance & Floating Bar', '外観・テーマ・ステータスバー'],
    badge: ['13 套内置主题', '13 Built-in Skins', '13 種内蔵テーマ'],
    rows: [
      { t: ['默认主题风格', 'Active Theme', '適用テーマ'], s: ['跟随系统深浅色自动切换，或锁定喜爱的配色', 'Auto-follows OS light/dark or locks your favorite palette', 'OS 外観連動または任意テーマ固定'], chip: ['青瓷浅蓝', 'Porcelain Blue', '青磁ブルー'] },
      { t: ['候选窗 1:1 实时预览', '1:1 Live Candidate Preview', '1:1 リアルタイムプレビュー'], s: ['字号、圆角、边框与高亮样式修改后毫秒同步至原生窗口', 'Typography, radius & highlight sync instantaneously', 'サイズ・角丸・ハイライトを即時反映'], on: true },
      { t: ['候选项悬停快捷操作', 'Hover Pin & Hide Controls', 'ホバー固定・非表示'], s: ['一键置顶常用词、隐去误选词或恢复默认排序', 'Pin favorites, hide unwanted candidates, or reset anytime', '固定・非表示・初期化をワンクリックで'], on: true },
      { t: ['全屏专注自动隐藏悬浮条', 'Auto-Hide in Fullscreen Apps', '全画面時の自動非表示'], s: ['全屏观影、演示或游戏场景零打扰', 'Zero distraction in fullscreen presentations & games', '全画面表示やゲーム時に自動で非表示'], on: true },
    ],
  },
  dict: {
    nav: 2,
    head: ['词库、本地自进化与 E2EE 同步', 'Dictionaries, Evolution & E2EE', '辞書・自己進化・E2EE 同期'],
    badge: ['100% 离线零遥测', '100% Offline', '完全オフライン'],
    rows: [
      { t: ['纯 Rust INT8 双向神经重排', 'Pure-Rust INT8 Neural Reranker', '純 Rust INT8 神経再順位'], s: ['11.17 MB 内置权重 · 44 万+ 词库 · 4.91 MB 基础内存', '11.17 MB built-in weights · 440k+ lexicon · 4.91 MB RSS', '11.17 MB 内蔵・44万語辞書・常駐 4.91 MB'], on: true },
      { t: ['本地自我进化管理', 'On-Device Self-Evolution', 'ローカル自己進化管理'], s: ['纯中文隐私清洗 · 支持单条精准遗忘与一键清空', 'Pure-CJK scrubbing · Forget single words or clear all', '純 CJK フィルタ・個別忘却＆全消去'], chip: ['单条遗忘 / 清空', 'Forget / Clear', '個別忘却 / 初期化'] },
      { t: ['23 套开源专业词库 + 本地导入', '23 Open-Source Dicts + Import', '23 種専門辞書＋ローカル取込'], s: ['支持 .dict.yaml / .txt / .tsv，纯词表自动注音', 'Install on demand or import .dict.yaml / .txt / .tsv', '任意追加＆標準形式インポート対応'], chip: ['23 套可选', '23 Available', '23 種対応'] },
      { t: ['零账号五端 E2EE 双向同步', 'Zero-Account 5-Platform E2EE', '登録不要 5 端末 E2EE 同期'], s: ['Argon2id + AES-256-GCM · 文件夹 / WebDAV / 局域网', 'Argon2id + AES-256-GCM · Folder / WebDAV / LAN', 'Argon2id + AES-256-GCM・手動実行'], on: false },
    ],
  },
  ai: {
    nav: 3,
    head: ['按需私有 AI 混输', 'Opt-In Private AI', 'オンデマンド AI'],
    badge: ['默认关闭 · 离机脱敏', 'Off by Default', '初期オフ・PII 除去'],
    rows: [
      { t: ['显式按键按需触发', 'Explicit Key Trigger Only', '明示キー押下時のみ動作'], s: ['日常打字 100% 离线，仅在按下 Tab 或 AI 键时请求', '100% offline unless you explicitly press Tab or AI key', '普段は完全オフライン、Tab / AI 押下時のみ接続'], on: false },
      { t: ['自托管与开源接口兼容', 'OpenAI-Compatible & Ollama', 'OpenAI 互換・Ollama 対応'], s: ['直连个人自建网关、OpenAI 协议接口或本机 Ollama', 'Connect to your own gateway, OpenAI API, or local Ollama', '自ホスト API やローカル Ollama に直接接続'], chip: ['自建 / Ollama', 'Custom / Ollama', '自ホスト / Ollama'] },
      { t: ['离机前本地 PII 脱敏', 'Pre-Dispatch PII Scrubbing', '送信前ローカル PII 除去'], s: ['自动剔除密钥、手机号、证件与银行卡号，API Key 永不同步', 'Redacts secrets, phones, IDs & cards; keys never sync', '機密・電話番号・カード番号を送信前に自動除去'], on: true },
      { t: ['本地缓存与离线引擎兜底', 'Local Cache & Offline Fallback', 'ローカルキャッシュ＆オフライン代替'], s: ['网络波动或断网时自动毫秒级无缝回退离线候选', 'Instant sub-ms fallback to offline core if unreachable', '通信不可時も即座にオフライン変換へ切替'], on: true },
    ],
  },
};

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
    ['输入方案', 'Schemes', '入力方式'],
    ['外观与悬浮栏', 'Appearance', '外観'],
    ['词库与同步', 'Dicts & Sync', '辞書と同期'],
    ['私有 AI 混输', 'Private AI', 'AI 変換'],
  ];
  const mock = $('#studio-ui-mock');
  if (mock) {
    mock.innerHTML = `
      <div class="sm-sidebar" aria-hidden="true">
        ${navLabels.map((nl, i) => `<div class="sm-nav-item${i === wp.nav ? ' active' : ''}">${nl[idx]}</div>`).join('')}
        <div class="sm-sidebar-foot">${['纯本地隐私架构 · 零遥测', 'Local-first · Zero telemetry', 'ローカル完結・計測なし'][idx]}</div>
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
      </div>
    `;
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
      ? `${tag} · Verified Auto-Update / App Store`
      : idx === 2
        ? `${tag} · 検証済アップデート / App Store`
        : `${tag} · 校验自更新 / App Store`;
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
