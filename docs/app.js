const REPO = 'swy2018/XingYuIME';
const RELEASES_API = `https://api.github.com/repos/${REPO}/releases/latest`;
const RELEASES_PAGE = `https://github.com/${REPO}/releases`;

const $ = (sel) => document.querySelector(sel);

const SKINS = [
  { id: 'porcelain_slate_light', name: ['青瓷浅蓝', 'Porcelain Blue', '青磁ブルー'], tagline: ['品牌蓝白 · 侧边强调条', 'Brand blue & white · bar highlight', 'ブランド青白・バー強調'], fill: 'solid', bg: '#F8FBFF', bg2: '#EEF5FF', angle: 135, border: '#D5E2F2', bw: 1, divider: false, divColor: '#DCE6F4', preedit: '#182233', text: '#182233', label: '#5B6E8C', comment: '#64748B', hStyle: 'bar', hBg: '#EAF2FF', hBorder: '#BFD7FA', hText: '#0F3D8A', hLabel: '#2563EB', accent: '#2563EB', radius: 10, hRadius: 7, px: 14, py: 10 },
  { id: 'cloud_mist_light', name: ['雾霭纯白', 'Cloud Mist', 'クラウドホワイト'], tagline: ['净白清爽 · 柔和浅灰高亮', 'Crisp white · soft pill highlight', '純白・ソフトピル強調'], fill: 'solid', bg: '#FFFFFF', bg2: '#F8FAFC', angle: 180, border: '#E2E8F0', bw: 1, divider: true, divColor: '#EEF2F7', preedit: '#0F172A', text: '#111827', label: '#64748B', comment: '#64748B', hStyle: 'pill', hBg: '#F1F5F9', hBorder: '#CBD5E1', hText: '#0F172A', hLabel: '#0369A1', accent: '#0369A1', radius: 11, hRadius: 8, px: 14, py: 10 },
  { id: 'minimal_line', name: ['极简素线', 'Minimal Line', 'ミニマルライン'], tagline: ['无重框轻盈 · 下划线高亮', 'Ultra-clean · underline highlight', '極簡・アンダーライン'], fill: 'solid', bg: '#FCFCFD', bg2: '#FCFCFD', angle: 180, border: '#E5E7EB', bw: 1, divider: true, divColor: '#F1F5F9', preedit: '#111827', text: '#1F2937', label: '#6B7280', comment: '#6B7280', hStyle: 'underline', hBg: '#F3F4F6', hBorder: '#E5E7EB', hText: '#111827', hLabel: '#111827', accent: '#111827', radius: 6, hRadius: 4, px: 14, py: 9 },
  { id: 'classic_block', name: ['经典方正', 'Classic Block', 'クラシックブロック'], tagline: ['传统精悍 · 整块反色高亮', 'Traditional · solid block highlight', 'クラシック・反転ブロック'], fill: 'solid', bg: '#FFFFFF', bg2: '#FFFFFF', angle: 180, border: '#B8C4D4', bw: 1, divider: true, divColor: '#E2E8F0', preedit: '#1E293B', text: '#1E293B', label: '#475569', comment: '#64748B', hStyle: 'block', hBg: '#1D4ED8', hBorder: '#1D4ED8', hText: '#FFFFFF', hLabel: '#DBEAFE', accent: '#1D4ED8', radius: 4, hRadius: 4, px: 12, py: 9 },
  { id: 'matcha_forest', name: ['竹影森绿', 'Matcha Forest', '竹影グリーン'], tagline: ['暖白宣底 · 护眼墨绿竖条', 'Warm paper · forest green bar', '温白・森林グリーン'], fill: 'linear', bg: '#FAFDF9', bg2: '#F0F7F1', angle: 145, border: '#C9DEC9', bw: 1, divider: false, divColor: '#D7E8D8', preedit: '#1B3B2B', text: '#1E3A2B', label: '#4F7560', comment: '#5C7C6A', hStyle: 'bar', hBg: '#E1F2E6', hBorder: '#A7D5B6', hText: '#11422A', hLabel: '#15803D', accent: '#15803D', radius: 10, hRadius: 7, px: 14, py: 10 },
  { id: 'retro_ink_paper', name: ['宣纸朱印', 'Ink Paper', '和紙朱印'], tagline: ['温润古纸 · 浓墨朱红描边', 'Warm ivory · vermilion outline', '和紙風・朱色アウトライン'], fill: 'linear', bg: '#FBF7EE', bg2: '#F4ECDC', angle: 165, border: '#DCCCB0', bw: 1.2, divider: true, divColor: '#E5D8BF', preedit: '#2D251E', text: '#261F19', label: '#786652', comment: '#85715B', hStyle: 'outline', hBg: '#F8EFE0', hBorder: '#B83B2A', hText: '#8F2618', hLabel: '#B83B2A', accent: '#B83B2A', radius: 6, hRadius: 5, px: 14, py: 10 },
  { id: 'sakura_blossom', name: ['樱落粉黛', 'Sakura Blossom', '桜ブロッサム'], tagline: ['樱粉柔光渐变 · 实心胶囊', 'Soft sakura gradient · pill', '桜グラデ・ピル強調'], fill: 'linear', bg: '#FFF8FB', bg2: '#FFEAF2', angle: 135, border: '#F5C6D8', bw: 1, divider: false, divColor: '#F8D5E2', preedit: '#4A2334', text: '#3F1F2D', label: '#9B627A', comment: '#9B627A', hStyle: 'pill', hBg: '#BE185D', hBorder: '#BE185D', hText: '#FFFFFF', hLabel: '#FFE4EF', accent: '#BE185D', radius: 14, hRadius: 9, px: 15, py: 10 },
  { id: 'sunset_amber', name: ['落日琥珀', 'Sunset Amber', '夕陽アンバー'], tagline: ['暖杏渐变 · 焦糖橘红胶囊', 'Warm apricot · amber pill', '暖杏グラデ・琥珀ピル'], fill: 'linear', bg: '#FFFBF5', bg2: '#FEF0DC', angle: 130, border: '#F3CFA5', bw: 1, divider: false, divColor: '#F4DBBD', preedit: '#432312', text: '#3B1F10', label: '#9A6140', comment: '#9A6140', hStyle: 'pill', hBg: '#C2410C', hBorder: '#C2410C', hText: '#FFFFFF', hLabel: '#FFEDD5', accent: '#C2410C', radius: 12, hRadius: 8, px: 15, py: 10 },
  { id: 'aurora_mist', name: ['极光流霞', 'Aurora Mist', 'オーロラミスト'], tagline: ['星海蓝紫渐变 · 柔和胶囊', 'Indigo night gradient · pill', '星海ブルー紫・ダーク'], fill: 'linear', bg: '#151D38', bg2: '#241B44', angle: 135, border: '#3E4A7A', bw: 1, divider: false, divColor: '#303A64', preedit: '#EBF1FF', text: '#E6ECFF', label: '#9BA9D4', comment: '#9BA9D4', hStyle: 'pill', hBg: '#4F46E5', hBorder: '#818CF8', hText: '#FFFFFF', hLabel: '#E0E7FF', accent: '#818CF8', radius: 14, hRadius: 9, px: 15, py: 11 },
  { id: 'porcelain_slate_dark', name: ['星夜深蓝', 'Starlight Dark', '星夜ネイビー'], tagline: ['深海藏青 · 低眩光竖条', 'Low-glare deep navy · bar', '低グレア深紺・バー強調'], fill: 'solid', bg: '#161F31', bg2: '#1D2840', angle: 160, border: '#2B3A55', bw: 1, divider: false, divColor: '#26344E', preedit: '#E5ECF6', text: '#E5ECF6', label: '#8CA0C0', comment: '#94A3B8', hStyle: 'bar', hBg: '#213252', hBorder: '#3B598A', hText: '#FFFFFF', hLabel: '#60A5FA', accent: '#60A5FA', radius: 10, hRadius: 7, px: 14, py: 10 },
  { id: 'obsidian_ink_dark', name: ['墨曜极黑', 'Obsidian Ink', '黒曜インク'], tagline: ['暗夜纯黑 · 琥珀金高亮', 'Pure obsidian · amber gold', '純黒・アンバーゴールド'], fill: 'solid', bg: '#14161B', bg2: '#1A1D24', angle: 180, border: '#2A2E38', bw: 1, divider: true, divColor: '#242832', preedit: '#F3F4F6', text: '#F3F4F6', label: '#9CA3AF', comment: '#9CA3AF', hStyle: 'bar', hBg: '#232833', hBorder: '#3B4252', hText: '#FACC15', hLabel: '#F59E0B', accent: '#F59E0B', radius: 10, hRadius: 7, px: 14, py: 10 },
  { id: 'cyber_neon', name: ['赛博夜霓', 'Cyber Cyan', 'サイバーシアン'], tagline: ['深空暗底 · 霓虹青描边', 'Deep space · cyan outline', 'ディープダーク・シアン枠'], fill: 'linear', bg: '#0C111E', bg2: '#13182E', angle: 125, border: '#1E3A5F', bw: 1.2, divider: true, divColor: '#192B47', preedit: '#E0F2FE', text: '#E2E8F0', label: '#7DD3FC', comment: '#94A3B8', hStyle: 'outline', hBg: '#10283D', hBorder: '#22D3EE', hText: '#67E8F9', hLabel: '#22D3EE', accent: '#22D3EE', radius: 8, hRadius: 6, px: 14, py: 10 },
  { id: 'high_contrast', name: ['高对比护眼', 'High Contrast', 'ハイコントラスト'], tagline: ['WCAG AAA 级反差 · 粗边框', 'WCAG AAA contrast · crisp border', 'WCAG AAA 高コントラスト'], fill: 'solid', bg: '#000000', bg2: '#000000', angle: 180, border: '#FFFFFF', bw: 2, divider: true, divColor: '#64748B', preedit: '#FFFFFF', text: '#FFFFFF', label: '#E2E8F0', comment: '#CBD5E1', hStyle: 'block', hBg: '#FDE047', hBorder: '#FDE047', hText: '#000000', hLabel: '#000000', accent: '#FDE047', radius: 6, hRadius: 4, px: 14, py: 10 },
];

const SCENARIOS = {
  trailing: {
    editor: ['本周四产品评审，', 'Thursday design review, ', '木曜のレビュー、'],
    inline: 'womkt',
    preedit: "wo'mk't",
    fullpy: "[wo'ming't…]",
    badge: '双',
    cands: [
      { text: '我明天', comment: '' },
      { text: '我命题', comment: '' },
      { text: '我名头', comment: '' },
      { text: '我名', comment: '' },
      { text: '我明', comment: '' },
    ],
    hint: [
      'v1.1.9 零拷贝 30 万+ 词库与 53 万+ N-gram 模型：全拼/双拼尾声母整句、中英混输与中文数词亚毫秒直出；桌面端保留双输入框同步，移动端为系统级单行原生体验。',
      'v1.1.9 zero-copy 300k+ lexicon & 530k+ N-grams: sub-ms trailing-initial sentences, mixed CN+EN, and Chinese numerals — dual-box preedit on desktop, system-grade single-row native bar on mobile.',
      'v1.1.9 ゼロコピー30万語辞書＆53万 N-gram：末尾子音文変換・中英混在・漢数字を1ms未満で処理。デスクトップ同時表示、モバイルはシステム級単行バー。',
    ],
  },
  quanpin: {
    editor: ['今晚把设计稿发给你，', 'Sending the draft tonight, ', '今夜デザイン案を送ります、'],
    inline: 'jintianws',
    preedit: 'jin tian w s',
    fullpy: '[超级简拼 · 尾声母]',
    badge: '中',
    cands: [
      { text: '今天晚上', comment: '' },
      { text: '今天我是', comment: '' },
      { text: '今天我说', comment: '' },
      { text: '今天', comment: '' },
      { text: '进天', comment: '' },
    ],
    hint: [
      '默认全拼支持超级简拼（jtws / smsh）与多音节尾声母补全（jintianws → 今天晚上、womingtianq → 我明天去）。',
      'Default Quanpin supports super-shorthand (jtws / smsh) and multi-syllable trailing initial completion (jintianws → 今天晚上).',
      'デフォルト全拼はスーパー略語（jtws / smsh）と多音節末尾子音補完に対応しています。',
    ],
  },
  shuangpin: {
    editor: ['下周二飞往', 'Flying next Tuesday to ', '来週火曜日に出発：'],
    inline: 'bwjk',
    preedit: "bw'jk",
    fullpy: "[bei'jing]",
    badge: '双',
    cands: [
      { text: '北京', comment: '[ 北 / ] 京' },
      { text: '背景', comment: '' },
      { text: '背井', comment: '' },
      { text: '北境', comment: '' },
      { text: '悲剧', comment: '' },
    ],
    hint: [
      '小鹤双拼等八套方案单键 a/e/o 直接出「啊/呃/哦」，[ / ] 以词定字，严格区分平翘舌（z/c/s vs v/i/u），移动端默认收起双拼展开释放阅读空间。',
      '8 Shuangpin schemes with single-key a/e/o vowels, [ / ] partial commit, strict flat/retroflex separation, and uncluttered mobile preedit.',
      '8種の双拼で単キー a/e/o、[ / ] 単字確定、そり舌音の厳密分離に対応。モバイルは展開表示を初期オフでスッキリ表示。',
    ],
  },
  special: {
    editor: ['联系人与生僻字：', 'Contacts & rare Hanzi: ', '人名と難読漢字：'],
    inline: 'Umumu',
    preedit: "Umu'mu",
    fullpy: '[Shift+U 拆字 / Ctrl+Shift+R 人名]',
    badge: '拆',
    cands: [
      { text: '林', comment: '木·木' },
      { text: '森', comment: '木·木·木' },
      { text: '棽', comment: '林·木' },
      { text: '李伟', comment: '人名模式' },
      { text: '李薇', comment: '人名模式' },
    ],
    hint: [
      'Ctrl+Shift+R 进入智能中文人名模式（liwei → 李伟/李威/李薇）；Shift+U 按偏旁部首或五笔编码直接反查不认识的生僻字。',
      'Ctrl+Shift+R enters Chinese Name Mode (liwei → 李伟/李薇); Shift+U looks up unfamiliar characters by radicals or 5-stroke components.',
      'Ctrl+Shift+R で人名特化モード、Shift+U で読みの分からない漢字を部首・五筆パーツから直接逆引きできます。',
    ],
  },
  ai: {
    editor: ['更新日志：', 'Release note: ', '更新メモ：'],
    inline: 'wobacomfyuijpjbleantigravity',
    preedit: 'wobacomfyuijpjbleantigravity',
    fullpy: '[UnimeType 3.0 2B]',
    badge: 'AI',
    cands: [
      { text: '我把 ComfyUI 接进了 Antigravity', comment: 'AI 780ms' },
      { text: '我把', comment: '' },
      { text: '握把', comment: '' },
    ],
    hint: [
      '接入本地或家庭 NAS 的星语 /v1/convert、OpenAI 或 Ollama 模型，返回多条 N-best 候选并自动脱敏；移动端底行 ⚙ 在组词时动态切换为极简 AI 图标一键触发。',
      'Optional self-hosted /v1/convert, OpenAI, or Ollama endpoint returns N-best mixed CN/EN/JP candidates with local PII scrubbing; mobile bottom ⚙ seamlessly morphs into a minimalist AI key while composing.',
      '自ホストの /v1/convert・OpenAI・Ollama 連携で日中英長文を N-best 自動整形。モバイルでは入力中に底行の ⚙ がミニマルな AI キーへ切り替わります。',
    ],
  },
  symbol: {
    editor: ['新设备与链接：', 'Hardware & URLs: ', '機材とリンク：'],
    inline: 'macbookpro',
    preedit: 'macbookpro / https://... / α',
    fullpy: '[智能纠错 & 网址零学习]',
    badge: '中',
    cands: [
      { text: 'MacBook Pro', comment: '品牌纠错' },
      { text: 'https://github.com', comment: '不入词库' },
      { text: 'α', comment: 'aaerfa' },
      { text: '△', comment: 'sjjnxk' },
      { text: '✅', comment: 'dv' },
    ],
    hint: [
      '内置希腊/数学符号与品牌大小写纠错；输入网址、邮箱或含 ?token= 链接时数字标点不截断且严格禁止写入个人词频。',
      'Built-in math/Greek symbols and brand auto-casing; URLs and emails commit cleanly without breaking on digits or entering learned history.',
      '記号・ブランド名自動補正に加え、URL やメールアドレス（トークン含む）は学習辞書へ一切記録されません。',
    ],
  },
  japanese: {
    editor: ['メッセージ：', 'Message: ', 'メッセージ：'],
    inline: 'hoshinoerika',
    preedit: 'hoshinoerika',
    fullpy: '[ほしのえりか · F6–F10]',
    badge: 'あ',
    cands: [
      { text: '星野絵里香', comment: '複合変換' },
      { text: 'ほしのえりか', comment: 'F6 ひら' },
      { text: 'ホシノエリカ', comment: 'F7 カタ' },
      { text: 'ﾎｼﾉｴﾘｶ', comment: 'F8 半ｶﾀ' },
      { text: 'hoshinoerika', comment: 'F10 半英' },
    ],
    hint: [
      'Ctrl+Shift+J 秒切专业日语模式，支持长复合罗马音分词、lla/xtsu 小假名及 F6–F10 假名/全半角英数转换；Ctrl+Shift+F 切换台湾正体。',
      'Ctrl+Shift+J switches to pro Japanese mode with compound Romaji segmentation, lla/xtsu small kana, and F6–F10 script conversion; Ctrl+Shift+F toggles Taiwan Traditional.',
      'Ctrl+Shift+J で複合語変換・小仮名・F6〜F10 文字種変換対応の日本語モードへ、Ctrl+Shift+F で台湾正体へ即時切替。',
    ],
  },
};

const WORKFLOWS = {
  common: {
    img: 'studio-common',
    chrome: ['星语设置中心 · 输入方案与双拼', 'XingYu Studio — Input Schemes', 'XingYu Studio — 入力方式'],
    title: ['全拼与八大双拼一键热切', 'Quanpin & 8 Shuangpin schemes with instant hot-swap', '全拼と8種の双拼をワンクリック切替'],
    desc: [
      '默认全拼开箱即用，也内置小鹤、自然码、微软、智能 ABC、紫光、拼音加加、国标等八套主流双拼方案，小鹤/自然码/微软等方案支持单键 a/e/o 直出，并具备 [ / ] 以词定字与全屏游戏兼容。',
      'Out-of-the-box Quanpin plus 8 built-in Shuangpin schemes with single-key a/e/o vowels on non-conflicting layouts (Xiaohe, Ziranma, Microsoft, etc.), bracket partial commit, explicit Shift-uppercase shape filter, and fullscreen game compatibility.',
      '初期状態で全拼がすぐ使え、小鶴・自然碼・MS など8種の双拼を内蔵。非衝突配列での単キー a/e/o、[ / ] 単字確定、ゲーム互換も備えます。',
    ],
    spec1: ['全拼简拼 · 8 套双拼 · 零声母单键优化 · 11 组模糊音', 'Quanpin shorthand · 8 Shuangpin · Single-key vowels · Fuzzy Pinyin', '全拼・8種双拼・単キー母音・11組あいまい音'],
    spec2: ['全屏与无边框游戏自动防吞键，终端自动默认英文', 'Auto non-inline mode in fullscreen games; English default in terminals', '全画面ゲーム自動非インライン、ターミナル自動英語'],
    spec3: ['品牌大小写纠错（macbookpro → MacBook Pro）与邮箱网址补全', 'Brand casing correction (macbookpro → MacBook Pro) & URL completion', 'ブランド名自動補正とメール/URL 補完'],
  },
  appearance: {
    img: 'studio-appearance',
    chrome: ['星语设置中心 · 外观与悬浮栏', 'XingYu Studio — Appearance & Floating Bar', 'XingYu Studio — 外観設定'],
    title: ['13 套内置皮肤与 1:1 实时预览', '13 built-in themes with 1:1 live preview', '13種の内蔵テーマと 1:1 リアルタイムプレビュー'],
    desc: [
      '涵盖浅色蓝白、深色暗夜、宣纸、樱花、极光、赛博、高对比等 13 套内置皮肤，支持自由微调圆角、渐变、高亮样式、字重与悬浮状态栏按钮，悬停候选词即可一键置顶或删词。',
      'Includes 13 curated light, dark, creative, and WCAG AAA high-contrast skins. Customize gradients, highlight styles, typography weight, opacity, and floating bar buttons with instant hot-reload.',
      'ライト・ダーク・和紙・桜・ハイコントラストまで13種を標準収録。角丸・ハイライト様式・フォント太さ・フローティングバーをリアルタイム調整。',
    ],
    spec1: ['跟随系统深浅色自动切换 · 支持保存个人自定义皮肤', 'System Light/Dark auto-switching · Save custom skin presets', 'OS 外観モード連動・カスタムテーマ保存対応'],
    spec2: ['极简任务栏与无冗余托盘设计，全屏自动隐藏状态栏', 'Clean desktop presence with auto-hide floating bar in fullscreen', '冗長なトレイ常駐を廃し、全画面時は自動非表示'],
    spec3: ['鼠标悬停候选词一键置顶首位、删词或还原默认排序', 'Hover any candidate to pin to #1, hide, or reset order', '候補ホバーで1位固定・非表示・初期化を実行'],
  },
  dict: {
    img: 'studio-dict',
    chrome: ['星语设置中心 · 专业词库与短语', 'XingYu Studio — Dictionaries & Phrases', 'XingYu Studio — 専門辞書'],
    title: ['18 套开源专业词库与本地自定义导入', '18 open-source dicts & local custom import', '18種の専門辞書とローカル辞書インポート'],
    desc: [
      '内置动态日期宏短语与本机置顶/删词记忆；提供 18 套合规商用开源扩展词库（万象 7 套 + 维基百科/维基词典/网络流行语 3 套 + 清华 THUOCL 8 套）按需一键下载安装与随时卸载，并支持五端自由导入本地 .dict.yaml / .txt / .tsv 词库文件（绝不后台自动拉取）。',
      'Dynamic phrases ($year/$month/$day), local pin/delete memory, 18 commercial-safe open-source specialty dictionaries (7 Wanxiang + 3 Wikipedia/Wiktionary/Web Slang + 8 THUOCL) with on-demand one-click install/uninstall, plus 5-platform local .dict.yaml / .txt / .tsv custom dictionary import.',
      '動的日付マクロ定型文、ローカル固定管理に加え、18種の商用利用可能なオープンソース専門辞書（万象7種・Wikipedia/Wiktionary/ネット用語3種・清華THUOCL8種）のオンデマンド導入と、全5プラットフォームでのローカル .dict.yaml / .txt / .tsv 辞書インポートに対応します。',
    ],
    spec1: ['18 套合规开源词库（CC-BY-4.0 / Unlicense / MIT）按需下载，离线毫秒出词', '18 commercial-safe open-source dicts (CC-BY-4.0 / Unlicense / MIT), instant offline lookup', '18種のオープンソース専門辞書をオンデマンド導入、オフライン即時変換'],
    spec2: ['全五端支持导入雾凇、白霜等本地 .dict.yaml / .txt / .tsv 自定义词库，自动标注拼音', 'Import local Rime .dict.yaml / .txt / .tsv custom dicts on all 5 platforms with auto Pinyin annotation', '全プラットフォームでローカル .dict.yaml / .txt / .tsv 辞書を取込可能（拼音自動付与）'],
    spec3: ['个人词库、词频与导入词库 100% 留存本机（iOS/iPadOS 可选 Apple 原生 iCloud 同步）', 'Personal freqs & imported dicts stay local (optional native Apple iCloud KVS on iOS/iPadOS)', '個人辞書・学習頻度・取込辞書はローカル完結（iOS/iPadOS は純正 iCloud 同期対応）'],
  },
  ai: {
    img: 'studio-ai',
    chrome: ['星语设置中心 · 私有 AI 混输', 'XingYu Studio — Private AI Transliteration', 'XingYu Studio — AI 変換'],
    title: ['私有本地 / NAS AI 混输，长句一次成文', 'Private local/NAS AI for long mixed sentences', 'プライベート AI による日中英長文一括変換'],
    desc: [
      '默认关闭，日常打字绝不联网；按需接入兼容星语 /v1/convert、OpenAI /chat/completions 或本地 Ollama 接口，仅在显式按下 Tab / AI 时触发异步混输，请求前自动脱敏敏感信息。',
      'Disabled by default for 100% offline typing. Optionally connect a /v1/convert, OpenAI, or local Ollama endpoint — invoked strictly on explicit Tab / AI trigger with local PII scrubbing and instant offline fallback.',
      '初期状態は無効で常時オフライン動作。/v1/convert・OpenAI・Ollama へ任意接続可能で、Tab / AI の明示操作時のみローカル PII 除去付きで非同期変換します。',
    ],
    spec1: ['UnimeType 3.0 2B 仅占约 1.9 GB 内存，响应敏捷', 'UnimeType 3.0 2B runs in ~1.9 GB RAM with fast response', 'UnimeType 3.0 2B は約 1.9GB RAM で軽快動作'],
    spec2: ['密码框自动阻断一切 AI 发送，支持私有 Bearer 鉴权', 'Strict password-field bypass & optional Bearer token auth', 'パスワード欄は完全送信抑止、Bearer 認証対応'],
    spec3: ['离线内置通用尾声母 Viterbi 整句引擎与二元联想，断网照样精准', 'Built-in offline universal trailing-initial Viterbi & bigram LM stay accurate offline', 'オフライン時も汎用末尾子音 Viterbi と 2-gram 予測で高精度変換'],
  },
};

const LANGS = ['zh', 'en', 'ja'];
const LANG_LABEL = { zh: '中 / EN / 日', en: 'EN / 日 / 中', ja: '日 / 中 / EN' };

let lang = 'zh';
let activeScenario = 'trailing';
let activeDeviceView = 'desktop';
let activeSkinId = 'porcelain_slate_light';
let activeFeature = 'common';
let hydratedTag = 'v1.1.9';
let hydratedSizes = { win: '', android: '', mac: '' };
// 'unknown' before API check / on API failure; 'official' when exact official signed APK matched; 'missing' when release lacks official APK
let androidReleaseState = 'unknown';
const skinButtons = new Map();

function safeGitHubReleaseUrl(raw) {
  if (typeof raw !== 'string') return null;
  try {
    const u = new URL(raw);
    if (u.protocol !== 'https:') return null;
    if (u.origin !== 'https://github.com') return null;
    if (!u.pathname.startsWith(`/${REPO}/releases/`)) return null;
    return u.href;
  } catch {
    return null;
  }
}

function renderReleaseLine() {
  const tag = hydratedTag;
  const el = $('#hero-release-line');
  if (el) {
    el.textContent = lang === 'en'
      ? `${tag} · Verified Auto-Update / App Store`
      : lang === 'ja'
        ? `${tag} · 検証済アップデート / App Store`
        : `${tag} · 校验自更新 / App Store`;
  }
  const winMeta = $('#win-version');
  if (winMeta) {
    const sz = hydratedSizes.win ? ` · ${hydratedSizes.win}` : '';
    winMeta.textContent = lang === 'en'
      ? `${tag}${sz} · x64 & x86 · Built-in Verified Auto-Update`
      : lang === 'ja'
        ? `${tag}${sz} · 64bit/32bit 対応 · 検証済自動更新内蔵`
        : `${tag}${sz} · 64 位与 32 位完整支持 · 内置校验自更新`;
  }
  const androidMeta = $('#android-version');
  const androidBadge = $('#android-badge');
  const androidBtnLabel = $('#dl-android span');
  if (androidMeta) {
    if (androidReleaseState === 'missing') {
      androidMeta.textContent = lang === 'en'
        ? `${tag} · Official signed APK pending in this release`
        : lang === 'ja'
          ? `${tag} · 公式署名版 APK はこのリリースに含まれていません`
          : `${tag} · 当前版本暂未包含官方持久签名 APK`;
    } else if (androidReleaseState === 'official') {
      const sz = hydratedSizes.android ? ` · ${hydratedSizes.android}` : '';
      androidMeta.textContent = lang === 'en'
        ? `${tag}${sz} · arm64-v8a · Built-in Verified Auto-Update`
        : lang === 'ja'
          ? `${tag}${sz} · arm64-v8a · 検証済自動更新内蔵`
          : `${tag}${sz} · arm64-v8a · 内置校验自更新`;
    } else {
      androidMeta.textContent = lang === 'en'
        ? `${tag} · arm64-v8a · Check GitHub Releases for latest signed APK`
        : lang === 'ja'
          ? `${tag} · arm64-v8a · GitHub Releases で最新署名版を確認`
          : `${tag} · arm64-v8a · 请前往 GitHub Releases 获取最新官方签名包`;
    }
  }
  if (androidBadge) {
    androidBadge.textContent = androidReleaseState === 'official'
      ? (lang === 'en' ? 'Official Signed' : lang === 'ja' ? '公式署名済' : '官方持久签名')
      : androidReleaseState === 'missing'
        ? (lang === 'en' ? 'Pending Official APK' : lang === 'ja' ? '公式版準備中' : '官方包暂未就绪')
        : 'GitHub Releases';
  }
  if (androidBtnLabel) {
    androidBtnLabel.textContent = androidReleaseState === 'official'
      ? (lang === 'en' ? 'Download Android APK' : lang === 'ja' ? 'Android APK を入手' : '下载 Android APK')
      : androidReleaseState === 'missing'
        ? (lang === 'en' ? 'Official APK Unavailable' : lang === 'ja' ? '公式 APK 未公開' : '官方签名包暂不可用')
        : (lang === 'en' ? 'Get APK on Releases' : lang === 'ja' ? 'Releases で APK を確認' : '前往 Releases 获取 APK');
  }
  const macMeta = $('#mac-version');
  if (macMeta) {
    const sz = hydratedSizes.mac ? ` · ${hydratedSizes.mac}` : '';
    macMeta.textContent = lang === 'en'
      ? `${tag}${sz} · Apple Silicon & Intel · Built-in Verified Auto-Update`
      : lang === 'ja'
        ? `${tag}${sz} · Apple Silicon & Intel · 検証済自動更新内蔵`
        : `${tag}${sz} · Apple Silicon & Intel · 内置校验自更新`;
  }
}

try {
  const saved = localStorage.getItem('xingyu-site-lang');
  if (LANGS.includes(saved)) lang = saved;
} catch { /* storage optional */ }

const langIdx = () => (lang === 'en' ? 1 : lang === 'ja' ? 2 : 0);

function applyLanguage() {
  document.documentElement.lang = lang === 'en' ? 'en' : lang === 'ja' ? 'ja' : 'zh-CN';
  document.title = lang === 'en'
    ? 'XingYu IME — Native Trilingual (CN/EN/JP) Input Method'
    : lang === 'ja'
      ? '星語入力 · XingYu IME — 日中英3言語対応ネイティブ入力メソッド'
      : '星语输入法 · XingYu IME — 中英日三语五端输入法';

  const btn = $('#language');
  if (btn) btn.textContent = LANG_LABEL[lang];

  document.querySelectorAll('[data-zh]').forEach((el) => {
    const val = el.dataset[lang] || el.dataset.zh;
    if (val !== undefined) el.textContent = val;
  });
  document.querySelectorAll('[data-alt-zh]').forEach((el) => {
    const alt = el.dataset[`alt${lang[0].toUpperCase()}${lang.slice(1)}`] || el.dataset.altZh;
    if (alt) el.setAttribute('alt', alt);
  });

  renderReleaseLine();
  renderSkinGrid();
  renderPlayground();
  renderWorkflow();
}

function renderSkinGrid() {
  const grid = $('#skin-grid');
  if (!grid) return;
  const idx = langIdx();
  if (skinButtons.size === 0) {
    for (const s of SKINS) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'skin-chip';
      const sw = document.createElement('span');
      sw.className = 'skin-swatch';
      sw.style.background = s.fill === 'linear' ? `linear-gradient(${s.angle}deg, ${s.bg}, ${s.bg2})` : s.bg;
      sw.style.setProperty('--sw-accent', s.accent);
      const label = document.createElement('span');
      btn.append(sw, label);
      btn.addEventListener('click', () => {
        activeSkinId = s.id;
        renderSkinGrid();
        renderPlayground();
      });
      grid.append(btn);
      skinButtons.set(s.id, { btn, label, skin: s });
    }
  }
  for (const { btn, label, skin } of skinButtons.values()) {
    btn.setAttribute('aria-pressed', String(skin.id === activeSkinId));
    label.textContent = skin.name[idx];
  }
}

function renderPlayground() {
  const idx = langIdx();
  const sc = SCENARIOS[activeScenario] || SCENARIOS.trailing;
  const sk = SKINS.find((x) => x.id === activeSkinId) || SKINS[0];

  const editor = $('#mock-editor-text');
  if (editor) editor.textContent = sc.editor[idx];
  const inlinePre = $('#mock-inline-preedit');
  if (inlinePre) inlinePre.textContent = sc.inline || '';

  const box = $('#ime-preview');
  const mob = $('#mobile-preview');
  const isMob = activeDeviceView === 'mobile';
  if (box) box.hidden = isMob;
  if (mob) mob.hidden = !isMob;

  box.style.background = sk.fill === 'linear' ? `linear-gradient(${sk.angle}deg, ${sk.bg}, ${sk.bg2})` : sk.bg;
  box.style.border = `${sk.bw}px solid ${sk.border}`;
  box.style.borderRadius = `${sk.radius}px`;
  box.style.padding = `${sk.py}px ${sk.px}px`;
  box.style.boxShadow = `0 18px 40px -16px rgb(13 23 41 / ${sk.id === 'high_contrast' ? 0 : 0.24})`;

  const pre = $('#ime-preedit');
  const full = $('#ime-fullpy');
  const badge = $('#ime-mode-badge');
  const div = $('#ime-divider');

  pre.textContent = sc.preedit;
  pre.style.color = sk.preedit;
  full.textContent = sc.fullpy;
  full.style.color = sk.comment;
  badge.textContent = sc.badge;
  badge.style.color = sk.hLabel;
  badge.style.background = sk.hBg;
  badge.style.borderColor = sk.hBorder;

  div.style.display = sk.divider ? 'block' : 'none';
  div.style.background = sk.divColor;

  const list = $('#ime-cands');
  list.replaceChildren();
  sc.cands.forEach((c, i) => {
    const item = document.createElement('span');
    item.className = `ime-cand${i === 0 ? ` is-active style-${sk.hStyle}` : ''}`;
    item.style.borderRadius = `${sk.hRadius}px`;
    item.style.setProperty('--cand-accent', sk.accent);

    if (i === 0) {
      item.style.background = sk.hStyle === 'underline' ? 'transparent' : sk.hBg;
      item.style.borderColor = sk.hStyle === 'underline' ? 'transparent' : sk.hBorder;
      item.style.color = sk.hText;
    } else {
      item.style.color = sk.text;
    }

    const num = document.createElement('span');
    num.className = 'ime-cand-idx';
    num.textContent = `${i + 1}.`;
    num.style.color = i === 0 ? sk.hLabel : sk.label;

    const txt = document.createElement('span');
    txt.textContent = c.text;
    item.append(num, txt);

    if (c.comment) {
      const cm = document.createElement('span');
      cm.className = 'ime-cand-comment';
      cm.textContent = c.comment;
      cm.style.color = i === 0 ? sk.hLabel : sk.comment;
      item.append(cm);
    }
    list.append(item);
  });

  // Render live 13-skin Android/iOS native single-row mobile keyboard preview (zero dual preedit box!)
  if (mob) {
    const shellBg = sk.fill === 'linear' ? `linear-gradient(${sk.angle}deg, ${sk.bg2}, ${sk.bg})` : sk.bg2;
    mob.style.background = shellBg;
    mob.style.borderColor = sk.border;
    const darkIds = new Set(['aurora_mist', 'porcelain_slate_dark', 'obsidian_ink_dark', 'cyber_neon', 'high_contrast']);
    const isDarkSkin = darkIds.has(sk.id);
    const mTop = $('#mobile-sim-top');
    if (mTop) {
      mTop.style.background = 'transparent';
      mTop.style.borderBottomColor = 'transparent';
    }
    const mCands = $('#mobile-sim-cands');
    if (mCands) {
      mCands.replaceChildren();
      const hiBg = sk.id === 'high_contrast'
        ? sk.hBg
        : isDarkSkin
          ? 'rgb(255 255 255 / 0.16)'
          : '#ffffff';
      const hiText = sk.id === 'high_contrast' ? sk.hText : sk.text;
      sc.cands.forEach((c, i) => {
        const chip = document.createElement('span');
        chip.className = `mobile-sim-cand${i === 0 ? ' is-active' : ''}`;
        chip.textContent = c.text;
        if (i === 0) {
          chip.style.background = hiBg;
          chip.style.color = hiText;
          chip.style.borderColor = 'transparent';
        } else {
          chip.style.color = sk.text;
        }
        mCands.append(chip);
      });
    }
    const mChevron = $('#mobile-sim-chevron');
    if (mChevron) {
      mChevron.style.color = sk.text;
    }
    const mKeys = $('#mobile-sim-keys');
    if (mKeys) {
      mKeys.replaceChildren();
      const rows = [
        { cls: '', keys: ['q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p'] },
        { cls: 'r2', keys: ['a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l'] },
        { cls: '', keys: [{ t: '⇧', sp: true, w: 'w-wide' }, 'z', 'x', 'c', 'v', 'b', 'n', 'm', { t: '⌫', sp: true, w: 'w-wide' }] },
        {
          cls: '',
          keys: [
            { t: '123', sp: true, w: 'w-wide' },
            { t: '英', sp: true },
            { t: '，' },
            { t: lang === 'en' ? 'space' : '空格', w: 'w-space' },
            { t: '。' },
            { t: sc.badge === '拆' ? '⚙' : 'AI', primary: sc.badge !== '拆', sp: sc.badge === '拆', w: 'w-ai' },
            { t: lang === 'en' ? 'Done' : '确认', primary: true, w: 'w-ret' },
          ],
        },
      ];
      const darkIds = new Set(['aurora_mist', 'porcelain_slate_dark', 'obsidian_ink_dark', 'cyber_neon', 'high_contrast']);
      const isDarkSkin = darkIds.has(sk.id);
      const capBg = isDarkSkin ? 'rgb(255 255 255 / 0.11)' : '#ffffff';
      const spBg = isDarkSkin ? 'rgb(255 255 255 / 0.06)' : sk.divColor;
      const onAccent = sk.id === 'high_contrast' || sk.id === 'cyber_neon' ? '#071225' : '#ffffff';
      rows.forEach((row) => {
        const rEl = document.createElement('div');
        rEl.className = `mobile-sim-row${row.cls ? ` ${row.cls}` : ''}`;
        row.keys.forEach((k) => {
          const obj = typeof k === 'string' ? { t: k } : k;
          const kEl = document.createElement('span');
          kEl.className = `ms-key${obj.sp ? ' sp' : ''}${obj.w ? ` ${obj.w}` : ''}`;
          kEl.textContent = obj.t;
          if (obj.primary) {
            kEl.style.background = sk.accent;
            kEl.style.color = onAccent;
            kEl.style.borderColor = sk.accent;
          } else {
            kEl.style.background = obj.sp ? spBg : capBg;
            kEl.style.color = sk.text;
            kEl.style.borderColor = sk.border;
          }
          rEl.append(kEl);
        });
        mKeys.append(rEl);
      });
    }
  }

  $('#stage-hint').textContent = sc.hint[idx];
  $('#skin-current-meta').textContent = `${sk.name[idx]} · ${sk.tagline[idx]}`;
  $('#scenario-tabpanel')?.setAttribute('aria-labelledby', `scenario-tab-${activeScenario}`);

  document.querySelectorAll('#scenario-tabs [role="tab"]').forEach((tab) => {
    const sel = tab.dataset.scenario === activeScenario;
    tab.setAttribute('aria-selected', String(sel));
    tab.tabIndex = sel ? 0 : -1;
  });
  document.querySelectorAll('.device-btn').forEach((btn) => {
    btn.setAttribute('aria-pressed', String(btn.dataset.view === activeDeviceView));
  });
}

function ensureTabVisibleInBar(tab) {
  const bar = tab?.parentElement;
  if (!bar) return;
  const pad = 12;
  const left = tab.offsetLeft - pad;
  const right = tab.offsetLeft + tab.offsetWidth + pad;
  if (left < bar.scrollLeft) {
    bar.scrollTo({ left: Math.max(0, left), behavior: 'smooth' });
  } else if (right > bar.scrollLeft + bar.clientWidth) {
    bar.scrollTo({ left: right - bar.clientWidth, behavior: 'smooth' });
  }
}

function renderWorkflow() {
  const idx = langIdx();
  const wf = WORKFLOWS[activeFeature] || WORKFLOWS.common;
  $('#workflow-title').textContent = wf.title[idx];
  $('#workflow-description').textContent = wf.desc[idx];
  $('#workflow-spec1').textContent = wf.spec1[idx];
  $('#workflow-spec2').textContent = wf.spec2[idx];
  $('#workflow-spec3').textContent = wf.spec3[idx];
  const chrome = $('#workflow-chrome-title');
  if (chrome) chrome.textContent = wf.chrome[idx];

  const src = `assets/${wf.img}.webp`;
  const srcset = `assets/${wf.img}-800w.webp 800w, assets/${wf.img}.webp 1440w`;
  $('#workflow-source-webp').srcset = srcset;
  $('#workflow-image').src = src;
  $('#workflow-image').alt = wf.title[idx];
  $('#workflow-image-link').href = src;
  $('#workflow-panel').setAttribute('aria-labelledby', `tab-${activeFeature}`);

  document.querySelectorAll('.workflow-tabs [role="tab"]').forEach((tab) => {
    const sel = tab.dataset.feature === activeFeature;
    tab.setAttribute('aria-selected', String(sel));
    tab.tabIndex = sel ? 0 : -1;
  });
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
    const res = await fetch(RELEASES_API, {
      headers: { Accept: 'application/vnd.github+json' },
    });
    if (!res.ok) return;
    const rel = await res.json();
    const tag = typeof rel.tag_name === 'string' && /^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$/.test(rel.tag_name)
      ? rel.tag_name
      : 'v1.1.9';
    hydratedTag = tag;
    renderReleaseLine();
    const ver = tag.replace(/^v/, '');
    const assets = Array.isArray(rel.assets) ? rel.assets : [];

    const headerVer = $('#header-version');
    if (headerVer) {
      headerVer.textContent = `v${ver}`;
      headerVer.setAttribute('aria-label', `Version ${ver}`);
    }

    const findExact = (name) => assets.find((a) => typeof a?.name === 'string' && a.name === name);
    const findAsset = (re) => assets.find((a) => typeof a?.name === 'string' && re.test(a.name));
    const winSetupName = `XingYuIME-${ver}-Setup-x64.exe`;
    const androidApkName = `XingYuIME-${ver}-Android-arm64.apk`;
    const winSetup = findExact(winSetupName);
    const winSha = findExact(`${winSetupName}.sha256`);
    const winZip = findExact(`XingYuIME-${ver}-Windows-Portable-x64-x86.zip`);
    const macDmg = findAsset(/^XingYuIME-.*macOS-Universal2-signed-notarized\.dmg$/i)
      || findAsset(/^XingYuIME-.*macOS-Universal2-.*\.dmg$/i);
    const macZip = findAsset(/^XingYuIME-.*macOS-Universal2-signed-notarized\.zip$/i)
      || findAsset(/^XingYuIME-.*macOS-Universal2-.*\.zip$/i);
    // WEB07: Strictly match the official persistent-signed Android APK (never match ephemeral -community.apk)
    const androidApk = findExact(androidApkName);
    const androidSha = findExact(`${androidApkName}.sha256`);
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
        androidBtn.style.pointerEvents = '';
        androidBtn.style.opacity = '';
      }
      const androidShaUrl = safeGitHubReleaseUrl(androidSha?.browser_download_url);
      if (androidShaEl) {
        if (androidShaUrl) {
          androidShaEl.href = androidShaUrl;
          androidShaEl.hidden = false;
        } else {
          androidShaEl.hidden = true;
        }
      }
    } else {
      // WEB07: Never pretend a community-only release has the official signed APK; disable direct links honestly
      androidReleaseState = 'missing';
      hydratedSizes.android = '';
      if (androidBtn) {
        androidBtn.removeAttribute('href');
        androidBtn.setAttribute('aria-disabled', 'true');
        androidBtn.style.pointerEvents = 'none';
        androidBtn.style.opacity = '0.5';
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
    const macZipEl = $('#dl-mac-zip');
    if (macZipEl && macZipUrl) macZipEl.href = macZipUrl;
    renderReleaseLine();

    const checksumsUrl = safeGitHubReleaseUrl(checksums?.browser_download_url);
    const releasePageUrl = safeGitHubReleaseUrl(rel.html_url);
    if (checksumsUrl) {
      $('#dl-checksums').href = checksumsUrl;
    } else if (releasePageUrl) {
      $('#dl-checksums').href = releasePageUrl;
    }
  } catch {
    $('#dl-checksums').href = RELEASES_PAGE;
  }
}

$('#language')?.addEventListener('click', () => {
  lang = LANGS[(LANGS.indexOf(lang) + 1) % LANGS.length];
  try { localStorage.setItem('xingyu-site-lang', lang); } catch { /* ignore */ }
  applyLanguage();
});

document.querySelectorAll('#site-menu a').forEach((a) => {
  a.addEventListener('click', () => {
    const menu = $('#site-menu');
    if (menu && typeof menu.hidePopover === 'function' && menu.matches(':popover-open')) {
      menu.hidePopover();
    }
  });
});

wireTablist('#scenario-tabs [role="tab"]', (tab) => {
  activeScenario = tab.dataset.scenario;
  renderPlayground();
  ensureTabVisibleInBar(tab);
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
  ensureTabVisibleInBar(tab);
});

applyLanguage();
hydrateLatestRelease();
