const REPO = 'swy2018/XingYuIME';
const RELEASES_API = `https://api.github.com/repos/${REPO}/releases/latest`;
const RELEASES_PAGE = `https://github.com/${REPO}/releases`;

const $ = (sel) => document.querySelector(sel);

const SKINS = [
  { id: 'porcelain_slate_light', name: ['青瓷浅蓝', 'Porcelain Blue', '青磁ブルー'], tagline: ['品牌蓝白 · 侧边强调条', 'Brand blue & white · bar highlight', 'ブランド青白・バー強調'], fill: 'solid', bg: '#F8FBFF', bg2: '#EEF5FF', angle: 135, border: '#D5E2F2', bw: 1, divider: false, divColor: '#DCE6F4', preedit: '#182233', text: '#182233', label: '#5B6E8C', comment: '#64748B', hStyle: 'bar', hBg: '#EAF2FF', hBorder: '#BFD7FA', hText: '#0F3D8A', hLabel: '#2563EB', accent: '#2563EB', radius: 10, hRadius: 7, px: 14, py: 10 },
  { id: 'cloud_mist_light', name: ['雾霭纯白', 'Cloud Mist', 'クラウドホワイト'], tagline: ['净白清爽 · 柔和浅灰高亮', 'Crisp white · soft pill highlight', '純白・ソフトピル強調'], fill: 'solid', bg: '#FFFFFF', bg2: '#F8FAFC', angle: 180, border: '#E2E8F0', bw: 1, divider: true, divColor: '#EEF2F7', preedit: '#0F172A', text: '#111827', label: '#64748B', comment: '#64748B', hStyle: 'pill', hBg: '#F1F5F9', hBorder: '#CBD5E1', hText: '#0F172A', hLabel: '#0284C7', accent: '#0284C7', radius: 11, hRadius: 8, px: 14, py: 10 },
  { id: 'minimal_line', name: ['极简素线', 'Minimal Line', 'ミニマルライン'], tagline: ['无重框轻盈 · 下划线高亮', 'Ultra-clean · underline highlight', '極簡・アンダーライン'], fill: 'solid', bg: '#FCFCFD', bg2: '#FCFCFD', angle: 180, border: '#E5E7EB', bw: 1, divider: true, divColor: '#F1F5F9', preedit: '#111827', text: '#1F2937', label: '#6B7280', comment: '#6B7280', hStyle: 'underline', hBg: '#F3F4F6', hBorder: '#E5E7EB', hText: '#111827', hLabel: '#111827', accent: '#111827', radius: 6, hRadius: 4, px: 14, py: 9 },
  { id: 'classic_block', name: ['经典方正', 'Classic Block', 'クラシックブロック'], tagline: ['传统精悍 · 整块反色高亮', 'Traditional · solid block highlight', 'クラシック・反転ブロック'], fill: 'solid', bg: '#FFFFFF', bg2: '#FFFFFF', angle: 180, border: '#B8C4D4', bw: 1, divider: true, divColor: '#E2E8F0', preedit: '#1E293B', text: '#1E293B', label: '#475569', comment: '#64748B', hStyle: 'block', hBg: '#1D4ED8', hBorder: '#1D4ED8', hText: '#FFFFFF', hLabel: '#DBEAFE', accent: '#1D4ED8', radius: 4, hRadius: 4, px: 12, py: 9 },
  { id: 'matcha_forest', name: ['竹影森绿', 'Matcha Forest', '竹影グリーン'], tagline: ['暖白宣底 · 护眼墨绿竖条', 'Warm paper · forest green bar', '温白・森林グリーン'], fill: 'linear', bg: '#FAFDF9', bg2: '#F0F7F1', angle: 145, border: '#C9DEC9', bw: 1, divider: false, divColor: '#D7E8D8', preedit: '#1B3B2B', text: '#1E3A2B', label: '#4F7560', comment: '#5C7C6A', hStyle: 'bar', hBg: '#E1F2E6', hBorder: '#A7D5B6', hText: '#11422A', hLabel: '#15803D', accent: '#15803D', radius: 10, hRadius: 7, px: 14, py: 10 },
  { id: 'retro_ink_paper', name: ['宣纸朱印', 'Ink Paper', '和紙朱印'], tagline: ['温润古纸 · 浓墨朱红描边', 'Warm ivory · vermilion outline', '和紙風・朱色アウトライン'], fill: 'linear', bg: '#FBF7EE', bg2: '#F4ECDC', angle: 165, border: '#DCCCB0', bw: 1.2, divider: true, divColor: '#E5D8BF', preedit: '#2D251E', text: '#261F19', label: '#786652', comment: '#85715B', hStyle: 'outline', hBg: '#F8EFE0', hBorder: '#B83B2A', hText: '#8F2618', hLabel: '#B83B2A', accent: '#B83B2A', radius: 6, hRadius: 5, px: 14, py: 10 },
  { id: 'sakura_blossom', name: ['樱落粉黛', 'Sakura Blossom', '桜ブロッサム'], tagline: ['樱粉柔光渐变 · 实心胶囊', 'Soft sakura gradient · pill', '桜グラデ・ピル強調'], fill: 'linear', bg: '#FFF8FB', bg2: '#FFEAF2', angle: 135, border: '#F5C6D8', bw: 1, divider: false, divColor: '#F8D5E2', preedit: '#4A2334', text: '#3F1F2D', label: '#9B627A', comment: '#9B627A', hStyle: 'pill', hBg: '#D94682', hBorder: '#D94682', hText: '#FFFFFF', hLabel: '#FFE4EF', accent: '#D94682', radius: 14, hRadius: 9, px: 15, py: 10 },
  { id: 'sunset_amber', name: ['落日琥珀', 'Sunset Amber', '夕陽アンバー'], tagline: ['暖杏渐变 · 焦糖橘红胶囊', 'Warm apricot · amber pill', '暖杏グラデ・琥珀ピル'], fill: 'linear', bg: '#FFFBF5', bg2: '#FEF0DC', angle: 130, border: '#F3CFA5', bw: 1, divider: false, divColor: '#F4DBBD', preedit: '#432312', text: '#3B1F10', label: '#9A6140', comment: '#9A6140', hStyle: 'pill', hBg: '#C2410C', hBorder: '#C2410C', hText: '#FFFFFF', hLabel: '#FFEDD5', accent: '#C2410C', radius: 12, hRadius: 8, px: 15, py: 10 },
  { id: 'aurora_mist', name: ['极光流霞', 'Aurora Mist', 'オーロラミスト'], tagline: ['星海蓝紫渐变 · 柔和胶囊', 'Indigo night gradient · pill', '星海ブルー紫・ダーク'], fill: 'linear', bg: '#151D38', bg2: '#241B44', angle: 135, border: '#3E4A7A', bw: 1, divider: false, divColor: '#303A64', preedit: '#EBF1FF', text: '#E6ECFF', label: '#9BA9D4', comment: '#9BA9D4', hStyle: 'pill', hBg: '#4F46E5', hBorder: '#818CF8', hText: '#FFFFFF', hLabel: '#E0E7FF', accent: '#818CF8', radius: 14, hRadius: 9, px: 15, py: 11 },
  { id: 'porcelain_slate_dark', name: ['星夜深蓝', 'Starlight Dark', '星夜ネイビー'], tagline: ['深海藏青 · 低眩光竖条', 'Low-glare deep navy · bar', '低グレア深紺・バー強調'], fill: 'solid', bg: '#161F31', bg2: '#1D2840', angle: 160, border: '#2B3A55', bw: 1, divider: false, divColor: '#26344E', preedit: '#E5ECF6', text: '#E5ECF6', label: '#8CA0C0', comment: '#94A3B8', hStyle: 'bar', hBg: '#213252', hBorder: '#3B598A', hText: '#FFFFFF', hLabel: '#60A5FA', accent: '#60A5FA', radius: 10, hRadius: 7, px: 14, py: 10 },
  { id: 'obsidian_ink_dark', name: ['墨曜极黑', 'Obsidian Ink', '黒曜インク'], tagline: ['暗夜纯黑 · 琥珀金高亮', 'Pure obsidian · amber gold', '純黒・アンバーゴールド'], fill: 'solid', bg: '#14161B', bg2: '#1A1D24', angle: 180, border: '#2A2E38', bw: 1, divider: true, divColor: '#242832', preedit: '#F3F4F6', text: '#F3F4F6', label: '#9CA3AF', comment: '#9CA3AF', hStyle: 'bar', hBg: '#232833', hBorder: '#3B4252', hText: '#FACC15', hLabel: '#F59E0B', accent: '#F59E0B', radius: 10, hRadius: 7, px: 14, py: 10 },
  { id: 'cyber_neon', name: ['赛博夜霓', 'Cyber Cyan', 'サイバーシアン'], tagline: ['深空暗底 · 霓虹青描边', 'Deep space · cyan outline', 'ディープダーク・シアン枠'], fill: 'linear', bg: '#0C111E', bg2: '#13182E', angle: 125, border: '#1E3A5F', bw: 1.2, divider: true, divColor: '#192B47', preedit: '#E0F2FE', text: '#E2E8F0', label: '#7DD3FC', comment: '#94A3B8', hStyle: 'outline', hBg: '#10283D', hBorder: '#22D3EE', hText: '#67E8F9', hLabel: '#22D3EE', accent: '#22D3EE', radius: 8, hRadius: 6, px: 14, py: 10 },
  { id: 'high_contrast', name: ['高对比护眼', 'High Contrast', 'ハイコントラスト'], tagline: ['WCAG AAA 级反差 · 粗边框', 'WCAG AAA contrast · crisp border', 'WCAG AAA 高コントラスト'], fill: 'solid', bg: '#000000', bg2: '#000000', angle: 180, border: '#FFFFFF', bw: 2, divider: true, divColor: '#64748B', preedit: '#FFFFFF', text: '#FFFFFF', label: '#E2E8F0', comment: '#CBD5E1', hStyle: 'block', hBg: '#FDE047', hBorder: '#FDE047', hText: '#000000', hLabel: '#000000', accent: '#FDE047', radius: 6, hRadius: 4, px: 14, py: 10 },
];

const SCENARIOS = {
  quanpin: {
    preedit: "rw'kk",
    fullpy: "[rang'wo'kan'kan]",
    badge: '中',
    cands: [
      { text: '让我看看', comment: '' },
      { text: '人物刻画', comment: '' },
      { text: '人文科学', comment: '' },
      { text: '热望', comment: '' },
      { text: '让我', comment: '' },
    ],
    hint: [
      '默认全拼模式支持超级简拼与末字声母（如输入 bir 即可候选「比如」）。',
      'Default Quanpin supports super-shorthand and trailing initial completion (e.g. bir → 比如).',
      'デフォルト全拼はスーパー略語と末尾子音補完に対応しています。',
    ],
  },
  shuangpin: {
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
      '小鹤双拼模式：保留末字声母且关闭全局超级简拼防串词；按 [ 上屏「北」，按 ] 上屏「京」；按 Shift+大写字母触发形码筛选。',
      'Xiaohe Shuangpin: bracket partial commit ([ → 北, ] → 京) and explicit Shift+Letter auxiliary shape filtering.',
      '小鶴双拼モード：[ / ] で先頭・末尾文字を単字確定、Shift+大文字で補助碼フィルタリング。',
    ],
  },
  ai: {
    preedit: 'wobacomfyuijpjbleantigravity',
    fullpy: '[UnimeType 3.0 2B]',
    badge: '✨AI',
    cands: [
      { text: '我把 ComfyUI 接进了 Antigravity', comment: '✨ AI 780ms' },
      { text: '我把', comment: '' },
      { text: '握把', comment: '' },
    ],
    hint: [
      '接入本地 / NAS 的 UnimeType 3.0 2B 模型，自动处理中英日超长混输、专有名词大小写与中英文盘古空格。',
      'Optional self-hosted UnimeType 3.0 2B handles long CN/EN/JP sentences with smart casing and spacing.',
      '自ホストの UnimeType 3.0 2B 連携で日中英混在の長文と大小文字・スペースを自動整形します。',
    ],
  },
  symbol: {
    preedit: 'macbookpro / aaerfa / sjjnxk',
    fullpy: '[智能纠错 & 符号]',
    badge: '中',
    cands: [
      { text: 'MacBook Pro', comment: '品牌纠错' },
      { text: 'α', comment: 'aaerfa' },
      { text: '△', comment: 'sjjnxk' },
      { text: '∑', comment: 'qqhe' },
      { text: '✅', comment: 'dv' },
    ],
    hint: [
      '完整覆盖搜狗同款快捷符号、数学希腊字母、品牌大小写自动纠正以及邮箱/网址后缀补全。',
      'Full Sogou-compatible math/Greek symbol shortcuts, brand casing auto-correction, and URL/email completion.',
      '数学・ギリシャ記号ショートカット、ブランド名自動補正、メール/URL 補完を標準搭載。',
    ],
  },
  japanese: {
    preedit: 'yasashii / lla',
    fullpy: '[やさしい / ぁ]',
    badge: 'あ',
    cands: [
      { text: '優しい', comment: 'やさしい' },
      { text: '易しい', comment: '' },
      { text: 'ぁ', comment: 'lla' },
      { text: 'ァ', comment: 'lla' },
      { text: '繁體轉換', comment: 'Ctrl+Shift+F' },
    ],
    hint: [
      'Ctrl+Shift+J 一键切换纯日语输入（完整支持 lla/xtsu 小假名与汉字假名转换）；Ctrl+Shift+F 秒切台湾繁体。',
      'Ctrl+Shift+J switches to full Japanese mode (with lla/xtsu small kana); Ctrl+Shift+F toggles Taiwan Traditional.',
      'Ctrl+Shift+J で小仮名 (lla/xtsu) 完全対応の日本語モードへ、Ctrl+Shift+F で台湾繁体へ即時切替。',
    ],
  },
};

const WORKFLOWS = {
  common: {
    img: 'studio-common',
    title: ['全拼与 8 大双拼方案一键热切', 'Quanpin & 8 Shuangpin schemes with instant hot-swap', '全拼と8種の双拼をワンクリック切替'],
    desc: [
      '默认开箱即用全拼与超级简拼，也内置小鹤、自然码、微软、搜狗、智能 ABC、紫光、拼音加加、国标共 8 套双拼方案；完整支持末字声母补全、[ ] 以词定字、Shift+大写字母形码筛选与游戏防吞键。',
      'Out-of-the-box Quanpin plus 8 built-in Shuangpin schemes (Xiaohe, Ziranma, MS, Sogou, ABC, Ziguang, Jiajia, GB). Includes bracket partial commit, explicit Shift-uppercase shape filter, and fullscreen game compatibility.',
      '初期状態で全拼がすぐ使え、小鶴・自然碼・MS・Sogou など8種の双拼を内蔵。[ ] 単字確定、Shift 補助碼、ゲーム誤動作防止も備えます。',
    ],
    spec1: ['全拼超级简拼 · 8 大双拼 · 模糊音 · 中英日无缝切换', 'Quanpin shorthand · 8 Shuangpin · Fuzzy Pinyin · CN/EN/JP', '全拼・8種双拼・あいまい音・日中英シームレス切替'],
    spec2: ['LoL / CS2 / FF14 / WoW 等全屏游戏自动切换非内嵌模式', 'Auto non-inline mode for LoL, CS2, FF14, WoW & terminals', 'LoL / CS2 / FF14 / WoW など全画面ゲーム自動非インライン'],
    spec3: ['品牌大小写纠错（macbookpro → MacBook Pro）与邮箱网址补全', 'Brand casing correction (macbookpro → MacBook Pro) & URL completion', 'ブランド名自動補正とメール/URL 補完'],
  },
  appearance: {
    img: 'studio-appearance',
    title: ['13 套商业级皮肤与 1:1 Direct2D 实时预览', '13 built-in themes with 1:1 Direct2D live preview', '13種の内蔵テーマと 1:1 リアルタイムプレビュー'],
    desc: [
      '涵盖浅色经典、深色暗夜、宣纸、樱花、极光、赛博、高对比等 13 套内置皮肤，支持自由微调圆角、渐变角度、高亮样式（竖条/胶囊/下划线/描边/整块）、字体字重与悬浮状态栏开关。',
      'Includes 13 curated light, dark, creative, and WCAG AAA high-contrast skins. Customize gradients, highlight styles, typography weight, opacity, and floating bar buttons with instant hot-reload.',
      'ライト・ダーク・和紙・桜・ハイコントラストまで13種を標準収録。角丸・ハイライト様式・フォント太さ・フローティングバーをリアルタイム調整。',
    ],
    spec1: ['跟随系统深浅色自动切换 · 支持保存个人自定义皮肤', 'System Light/Dark auto-switching · Save custom skin presets', 'OS 外観モード連動・カスタムテーマ保存対応'],
    spec2: ['Windows 端已移除冗余托盘图标，仅保留清爽输入法指示与悬浮栏', 'Clean Windows experience with redundant tray icon removed', '冗長なトレイアイコンを廃止しすっきりした表示'],
    spec3: ['鼠标悬停候选词一键置顶首位、删词或还原默认排序', 'Hover any candidate to pin to #1, hide, or reset order', '候補ホバーで1位固定・非表示・初期化を実行'],
  },
  dict: {
    img: 'studio-dict',
    title: ['万象 7 大可选专业词库与个人词库严格隔离', '7 optional Wanxiang dicts & isolated personal lexicon', '万象7種の専門辞書と個人辞書の厳格分離'],
    desc: [
      '内置 8 小时自动增量词库更新与搜狗同款自定义短语（支持 $year/$month/$day 动态日期宏），并支持一键勾选下载化学、医学、药品、动植物、诗词、方言、台风 7 大官方扩展词库。',
      'Automatic 8-hour dictionary refresh, Sogou-style dynamic custom phrases ($year/$month/$day), plus one-click install for all 7 official Wanxiang specialty dictionaries.',
      '8時間ごとの自動更新、動的日付マクロ対応の定型文、そして化学・医学・医薬品・動植物・漢詩・方言・台風の7種専門辞書をワンクリック導入。',
    ],
    spec1: ['未登录时个人词频与置顶记忆 100% 仅保存在本机', 'Personal frequency & pins stay 100% local when signed out', '未ログイン時は個人辞書・学習頻度を100%ローカル保存'],
    spec2: ['公开仓库与公开安装包绝不包含任何开发者个人词库', 'Public repo & installers ship zero personal dictionaries', '公開リポジトリ・インストーラーに個人辞書は一切不含'],
    spec3: ['支持导入已有外部置顶/删词记忆，无缝迁移多年打字习惯', 'Import legacy pin/delete memories seamlessly', '既存のピン留め・削除記憶のインポートに対応'],
  },
  ai: {
    img: 'studio-ai',
    title: ['私有本地 / NAS AI 混输，长句中英日一次成文', 'Private local/NAS AI for long CN/EN/JP mixed sentences', 'プライベート AI による日中英長文一括変換'],
    desc: [
      '可接入运行在本机或家庭 NAS 的 UnimeType 3.0 2B 模型，支持自动 / 混合 / Tab 主动触发三种策略。AI 不可用或未开启时 100% 无感回退本地离线引擎，绝不卡顿。',
      'Optionally connect a local or home-NAS UnimeType 3.0 2B endpoint with Auto, Hybrid, or Tab-only trigger modes. Falls back seamlessly to local offline decoding with zero stutter.',
      'ローカル PC や自宅 NAS の UnimeType 3.0 2B に接続可能。自動・ハイブリッド・Tab 手動の3モードを備え、オフライン時は遅延なくローカル変換へフォールバック。',
    ],
    spec1: ['UnimeType 3.0 2B 实测仅占 ~1.9 GB 内存，延迟 ~700–900 ms', 'UnimeType 3.0 2B uses ~1.9 GB RAM at ~700–900 ms latency', 'UnimeType 3.0 2B は約 1.9GB RAM・約 700–900ms で動作'],
    spec2: ['密码框自动零发送，支持自定义 Bearer Token 鉴权', 'Strict password-field bypass & optional Bearer token auth', 'パスワード欄は完全送信抑止、Bearer 認証対応'],
    spec3: ['可基于个人常用语料在消费级显卡上用 QLoRA 15 分钟个性化增训', 'Fine-tune with QLoRA on a single consumer GPU in ~15–30 min', 'コンシューマー GPU で QLoRA 個別追加学習が可能'],
  },
  account: {
    img: 'studio-account',
    title: ['自托管多端 CRDT 私有同步，随时一键永久注销', 'Self-hosted CRDT sync with one-click account deletion', '自ホスト CRDT 同期とワンクリック完全アカウント削除'],
    desc: [
      '配套开源 Rust 同步服务端（Docker 一键部署），支持分项控制「外观与常规设置」「置顶/删词与自定义短语」「个人词频统计」三类同步开关；退出或切换账号时事务级防串写。',
      'Pair with the open-source Rust sync server (Docker ready) with granular toggles for Settings, Pins/Phrases, and User Frequency. Account switches are strictly isolated to prevent cross-account bleed.',
      'オープンソースの Rust 同期サーバー（Docker 対応）で設定・固定/定型文・学習頻度を個別に同期。アカウント切替時の混在を完全に防ぎます。',
    ],
    spec1: ['默认强制 HTTPS/TLS 校验，内网 NAS HTTP 须显式手动开启', 'HTTPS/TLS enforced by default; LAN HTTP requires explicit opt-in', 'HTTPS/TLS を標準強制、LAN HTTP は明示オプトイン'],
    spec2: ['多设备并发改词基于时间戳墓碑 CRDT 自动无冲突收敛', 'Conflict-free CRDT timestamp & tombstone convergence across 5 OSes', 'CRDT タイムスタンプ＆トゥームストーンで5端末無衝突収束'],
    spec3: ['内置永久注销并删除云端全部账号数据，符合 App Store 5.1.1(v)', 'Built-in permanent account & cloud data erasure (App Store 5.1.1(v))', 'クラウドデータ含むアカウント完全削除をアプリ内に実装'],
  },
};

const LANGS = ['zh', 'en', 'ja'];
const LANG_LABEL = { zh: '中 / EN / 日', en: 'EN / 日 / 中', ja: '日 / 中 / EN' };

let lang = 'zh';
let activeScenario = 'quanpin';
let activeSkinId = 'porcelain_slate_light';
let activeFeature = 'common';
let hydratedTag = 'v1.0.0';
const skinButtons = new Map();

// WEB01: Strictly validate any GitHub Release URL before writing to DOM `href` sinks!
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
  const el = $('#hero-release-line');
  if (!el) return;
  const tag = hydratedTag;
  el.textContent = lang === 'en'
    ? `Current release ${tag} · Windows Setup (x64 + x86), macOS Universal2, Android 16KB APK & Xcode 26 iOS/iPadOS`
    : lang === 'ja'
      ? `最新バージョン ${tag} · Windows インストーラー (x64/x86)・macOS Universal2・Android 16KB APK・Xcode 26 iOS/iPadOS`
      : `当前版本 ${tag} · 含 Windows 正式安装向导（x64 + x86）、macOS Universal2、Android 16KB APK 与 Xcode 26 iOS/iPadOS 工程`;
}

try {
  const saved = localStorage.getItem('xingyu-site-lang');
  if (LANGS.includes(saved)) lang = saved;
} catch { /* storage optional */ }

const langIdx = () => (lang === 'en' ? 1 : lang === 'ja' ? 2 : 0);

function applyLanguage() {
  document.documentElement.lang = lang === 'en' ? 'en' : lang === 'ja' ? 'ja' : 'zh-CN';
  document.title = lang === 'en'
    ? 'XingYu IME — Free Open-Source Trilingual (CN/EN/JP) 5-Platform IME'
    : lang === 'ja'
      ? '星語入力 · XingYu IME — 日中英3言語・5プラットフォーム対応オープンソース IME'
      : '星语输入法 · XingYu IME — 开源商业级中英日三语五端输入法';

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

// WEB02: Build skin chips once and update aria-pressed & localized labels in place so keyboard focus is preserved!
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
  const sc = SCENARIOS[activeScenario] || SCENARIOS.quanpin;
  const sk = SKINS.find((x) => x.id === activeSkinId) || SKINS[0];

  const box = $('#ime-preview');
  box.style.background = sk.fill === 'linear' ? `linear-gradient(${sk.angle}deg, ${sk.bg}, ${sk.bg2})` : sk.bg;
  box.style.border = `${sk.bw}px solid ${sk.border}`;
  box.style.borderRadius = `${sk.radius}px`;
  box.style.padding = `${sk.py}px ${sk.px}px`;
  box.style.boxShadow = `0 16px 36px -14px rgb(15 23 42 / ${sk.id === 'high_contrast' ? 0 : 0.25})`;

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
      item.style.borderColor = sk.hStyle === 'outline' ? sk.hBorder : (sk.hStyle === 'underline' ? 'transparent' : sk.hBorder);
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

  $('#stage-hint').textContent = sc.hint[idx];
  $('#skin-current-meta').textContent = `${sk.name[idx]} · ${sk.tagline[idx]}`;
  $('#scenario-tabpanel')?.setAttribute('aria-labelledby', `scenario-tab-${activeScenario}`);

  document.querySelectorAll('#scenario-tabs [role="tab"]').forEach((tab) => {
    const sel = tab.dataset.scenario === activeScenario;
    tab.setAttribute('aria-selected', String(sel));
    tab.tabIndex = sel ? 0 : -1;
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
      : 'v1.0.0';
    hydratedTag = tag;
    renderReleaseLine();
    const ver = tag.replace(/^v/, '');
    const assets = Array.isArray(rel.assets) ? rel.assets : [];

    const headerVer = $('#header-version');
    if (headerVer) {
      headerVer.textContent = ver;
      headerVer.setAttribute('aria-label', `Version ${ver}`);
    }

    const findAsset = (re) => assets.find((a) => typeof a?.name === 'string' && re.test(a.name));
    const winSetup = findAsset(/Setup-x64\.exe$/i);
    const winSha = findAsset(/Setup-x64\.exe\.sha256$/i);
    const winZip = findAsset(/Windows-Portable.*\.zip$/i);
    const macZip = findAsset(/macOS-Universal2.*\.zip$/i);
    const androidApk = findAsset(/Android-arm64.*\.apk$/i);
    const checksums = findAsset(/^SHA256SUMS\.txt$/i);

    const winSetupUrl = safeGitHubReleaseUrl(winSetup?.browser_download_url);
    if (winSetup && winSetupUrl) {
      const mb = (winSetup.size / (1024 * 1024)).toFixed(1);
      $('#dl-win-setup').href = winSetupUrl;
      $('#hero-win-cta').href = winSetupUrl;
      $('#win-version').textContent = `${tag} · ${winSetup.name} (${mb} MB) · x64 + x86 WoW64`;
    }
    const winZipUrl = safeGitHubReleaseUrl(winZip?.browser_download_url);
    if (winZipUrl) $('#dl-win-portable').href = winZipUrl;
    const winShaUrl = safeGitHubReleaseUrl(winSha?.browser_download_url);
    if (winShaUrl) $('#dl-win-sha').href = winShaUrl;
    const macUrl = safeGitHubReleaseUrl(macZip?.browser_download_url);
    if (macZip && macUrl) {
      const mb = (macZip.size / (1024 * 1024)).toFixed(1);
      $('#dl-mac').href = macUrl;
      $('#mac-version').textContent = `${tag} · ${macZip.name} (${mb} MB)`;
    }
    const androidUrl = safeGitHubReleaseUrl(androidApk?.browser_download_url);
    if (androidApk && androidUrl) {
      const mb = (androidApk.size / (1024 * 1024)).toFixed(1);
      $('#dl-android').href = androidUrl;
      $('#android-version').textContent = `${tag} · ${androidApk.name} (${mb} MB) · 16KB Aligned`;
    }
    const checksumsUrl = safeGitHubReleaseUrl(checksums?.browser_download_url);
    const releasePageUrl = safeGitHubReleaseUrl(rel.html_url);
    if (checksumsUrl) {
      $('#dl-checksums').href = checksumsUrl;
    } else if (releasePageUrl) {
      $('#dl-checksums').href = releasePageUrl;
    }
  } catch {
    // Graceful static fallback to GitHub Releases page
    $('#dl-checksums').href = RELEASES_PAGE;
  }
}

$('#language')?.addEventListener('click', () => {
  lang = LANGS[(LANGS.indexOf(lang) + 1) % LANGS.length];
  try { localStorage.setItem('xingyu-site-lang', lang); } catch { /* ignore */ }
  applyLanguage();
});

// Close mobile popover menu on link navigation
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
});

wireTablist('.workflow-tabs [role="tab"]', (tab) => {
  activeFeature = tab.dataset.feature;
  renderWorkflow();
});

applyLanguage();
hydrateLatestRelease();
