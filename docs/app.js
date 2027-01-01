/* 星语输入法 · XingYu IME v1.4.6 — Interactive Site Script
   Zero dependencies · Accessible ARIA tabs · Live GitHub Releases detection
   Copyright (c) 2026 Wanyan Su · Apache-2.0 */

(() => {
  'use strict';

  const FALLBACK_VERSION = 'v1.4.6';
  const REPO = 'swy2018/XingYuIME';

  const state = {
    lang: 'zh',
    heroSample: 0,
    hwTier: 'mid',
    scene: 'ai',
    device: 'desktop',
    skin: 'celadon',
    benchMode: 'summary',
    studioTab: 'common',
  };

  // --- Opening Hero Trilingual Mixed Samples (Universal, Real CN+EN+JA) ---
  const HERO_SAMPLES = [
    {
      raw: 'jin tian wan shang qu shibuya chi ramen ran hou review zhe ge PR',
      output: '今天晚上去渋谷吃ラーメン，然后 review 这个 PR',
      alt: '今天晚上去涩谷吃拉面，然后 review 这个 PR',
      meta: {
        zh: '本地 127.0.0.1 · 约 180 ms',
        en: 'Local 127.0.0.1 · ~180 ms',
        ja: 'ローカル 127.0.0.1 · 約 180 ms',
      },
    },
    {
      raw: 'ming tian shang wu gen tokyo tuan dui sync yi xia Rust core de release ji hua',
      output: '明天上午跟東京チーム sync 一下 Rust core 的 release 计划',
      alt: '明天上午跟东京团队 sync 一下 Rust core 的 release 计划',
      meta: {
        zh: '保留英文与代码词 · 约 210 ms',
        en: 'Preserves code & terms · ~210 ms',
        ja: '専門語そのまま保持 · 約 210 ms',
      },
    },
  ];

  // --- 7 Curated One-Click Desktop Local AI Models ---
  const LOCAL_AI_MODELS = {
    light: [
      {
        name: { zh: '星语专精轻量 0.8B', en: 'XingYu Specialist Light 0.8B', ja: '星語軽量特化 0.8B' },
        meta: '0.61 GB · 80–180 ms',
        desc: {
          zh: '8 GB 内存纯 CPU / 核显即可流畅运行，下载快、占用低。',
          en: 'Runs smoothly on 8 GB RAM CPU or integrated graphics with minimal footprint.',
          ja: '8 GB メモリの CPU / 内蔵 GPU で軽快に動作。',
        },
      },
      {
        name: { zh: '星语专精平衡 2B', en: 'XingYu Specialist Balanced 2B', ja: '星語バランス 2B' },
        meta: '1.31 GB · 120–240 ms',
        desc: {
          zh: '8–16 GB 办公本与 8 GB Apple Silicon Mac 低负载常驻。',
          en: 'Balanced 12-language model for laptops and 8 GB Apple Silicon Macs.',
          ja: '薄型ノートや 8 GB Apple Silicon Mac での常駐に最適。',
        },
      },
    ],
    mid: [
      {
        name: { zh: '多语全能推荐 4B（默认推荐）', en: 'Multilingual Recommended 4B', ja: '多言語推奨 4B（標準）' },
        meta: '2.66 GB · 180–350 ms',
        desc: {
          zh: '中 / 英 / 日多语全能主力，16 GB 内存 + 4 GB 显存或 Apple Silicon 流畅运行。',
          en: 'All-round CN/EN/JP specialist for 16 GB RAM with 4 GB+ GPU or Apple Silicon.',
          ja: '日中英バランス重視の主力モデル（16 GB RAM / 4 GB+ GPU 推奨）。',
        },
      },
      {
        name: { zh: '中英极致专精 4B', en: 'CN-EN Precision 4B', ja: '中英特化 4B' },
        meta: '2.66 GB · 150–260 ms',
        desc: {
          zh: '专攻中文拼音与行内英文、代码及专业术语混输，响应迅捷。',
          en: 'Focused on Chinese + inline English, code identifiers, and URLs.',
          ja: '中国語とコード・英語専門用語の混在入力に最適化。',
        },
      },
      {
        name: { zh: '通用三语混输 Qwen3-4B', en: 'General Trilingual Qwen3-4B', ja: '汎用三言語 Qwen3-4B' },
        meta: '2.44 GB · 200–400 ms',
        desc: {
          zh: '擅长单句内同时夹杂中文、英文与日语的长句改写与语境补全。',
          en: 'General trilingual rewriting and contextual completion in one sentence.',
          ja: '1 文内の日中英同時混在や長文補完に強い汎用モデル。',
        },
      },
    ],
    pro: [
      {
        name: { zh: '通用三语旗舰 Qwen3-8B', en: 'Flagship Trilingual Qwen3-8B', ja: '上位三言語 Qwen3-8B' },
        meta: '4.79 GB · 250–500 ms',
        desc: {
          zh: '8 GB+ 独显或 16–24 GB Mac，擅长复杂专业术语与跨语种敬语。',
          en: 'For 8 GB+ VRAM or 16–24 GB Mac: excels at complex terminology and register.',
          ja: '8 GB+ VRAM / 16–24 GB Mac 向け。複雑な専門用語や敬語に高精度対応。',
        },
      },
      {
        name: { zh: '中英旗舰精度 9B', en: 'Flagship CN-EN 9B', ja: '中英最上位 9B' },
        meta: '5.40 GB · 300–550 ms',
        desc: {
          zh: '面向高性能独显与大内存 Mac，满足专业写作与研发高准确度需求。',
          en: 'Top offline precision for high-VRAM desktops and 24 GB+ Macs.',
          ja: '高性能 GPU・大容量 Mac 向けの最高精度モデル。',
        },
      },
    ],
  };

  // --- 13 Built-in Skins ---
  const SKINS = [
    { id: 'celadon', swatch: '#1a56db', name: { zh: '青瓷浅蓝', en: 'Celadon Blue', ja: '青磁ブルー' }, desc: { zh: '青瓷浅蓝 · 清透亮面与深蓝强调', en: 'Celadon Blue · Crisp light surface with sapphire accent', ja: '青磁ブルー · 澄んだ白とサファイア強調' }, vars: { bg: '#ffffff', panel: '#f2f7ff', ink: '#0f1c33', muted: '#526584', accent: '#1a56db', border: '#cfe0fa', active: '#e6f0ff' } },
    { id: 'frost', swatch: '#2563eb', name: { zh: '雾霭纯白', en: 'Pure Frost', ja: '純白フロスト' }, desc: { zh: '雾霭纯白 · 柔和浅灰边与纯净留白', en: 'Pure Frost · Clean neutral white', ja: '純白フロスト · クリーンな白基調' }, vars: { bg: '#ffffff', panel: '#f8fafc', ink: '#0f172a', muted: '#475569', accent: '#2563eb', border: '#dbe3ee', active: '#eff6ff' } },
    { id: 'minimal', swatch: '#334155', name: { zh: '极简素线', en: 'Minimal Line', ja: 'ミニマルライン' }, desc: { zh: '极简素线 · 低干扰细边框排版', en: 'Minimal Line · Quiet monochrome hairline', ja: 'ミニマルライン · 細線モノクロ' }, vars: { bg: '#ffffff', panel: '#f6f7f9', ink: '#18181b', muted: '#52525b', accent: '#1e293b', border: '#d4d4d8', active: '#eef2f6' } },
    { id: 'classic', swatch: '#0284c7', name: { zh: '经典方正', en: 'Classic Grid', ja: 'クラシック' }, desc: { zh: '经典方正 · 清晰分栏与紧凑间距', en: 'Classic Grid · Crisp structured spacing', ja: 'クラシック · 明確な区切りと視認性' }, vars: { bg: '#fcfdff', panel: '#eef6fc', ink: '#0c1b2a', muted: '#47617a', accent: '#0284c7', border: '#c2ddf2', active: '#e0f2fe' } },
    { id: 'bamboo', swatch: '#0d7a64', name: { zh: '竹影森绿', en: 'Bamboo Green', ja: '竹影グリーン' }, desc: { zh: '竹影森绿 · 清爽低饱和绿调护眼', en: 'Bamboo Green · Calm botanical green', ja: '竹影グリーン · 目に優しい緑調' }, vars: { bg: '#fbfefc', panel: '#eff9f5', ink: '#0d261f', muted: '#45695e', accent: '#0d7a64', border: '#bfe5d7', active: '#dff4ec' } },
    { id: 'ricepaper', swatch: '#b45309', name: { zh: '宣纸朱印', en: 'Rice Paper', ja: '和紙朱印' }, desc: { zh: '宣纸朱印 · 温润纸白配朱红选框', en: 'Rice Paper · Warm paper white with seal accent', ja: '和紙朱印 · 温かみのある紙色と朱色' }, vars: { bg: '#fffdf8', panel: '#f9f3e8', ink: '#2c1f16', muted: '#6e5747', accent: '#b91c1c', border: '#e8d8c2', active: '#fef2f2' } },
    { id: 'sakura', swatch: '#db2777', name: { zh: '樱落粉黛', en: 'Sakura Mist', ja: '桜ミスト' }, desc: { zh: '樱落粉黛 · 淡樱白底与柔和绯红', en: 'Sakura Mist · Soft blossom tint', ja: '桜ミスト · 淡い桜色の明るい配色' }, vars: { bg: '#fffcfd', panel: '#fdf2f8', ink: '#331424', muted: '#7b4963', accent: '#be185d', border: '#f4cde1', active: '#fce7f3' } },
    { id: 'amber', swatch: '#d97706', name: { zh: '落日琥珀', en: 'Sunset Amber', ja: 'サンセット琥珀' }, desc: { zh: '落日琥珀 · 暖调护眼微光', en: 'Sunset Amber · Warm amber reading tone', ja: 'サンセット琥珀 · 温かなアンバー調' }, vars: { bg: '#fffdf7', panel: '#fef8e7', ink: '#291c0b', muted: '#705531', accent: '#b45309', border: '#f0d8a8', active: '#fef3c7' } },
    { id: 'aurora', swatch: '#38bdf8', name: { zh: '极光流霞', en: 'Aurora Dusk', ja: 'オーロラ夜' }, desc: { zh: '极光流霞 · 深海夜幕配冷蓝高光', en: 'Aurora Dusk · Deep slate with sky highlight', ja: 'オーロラ夜 · 深い夜空とアイスブルー' }, vars: { bg: '#101c31', panel: '#0b1426', ink: '#eef4ff', muted: '#9cb3d6', accent: '#38bdf8', border: '#243a61', active: '#172b4d' } },
    { id: 'starry', swatch: '#60a5fa', name: { zh: '星夜深蓝', en: 'Starry Navy', ja: '星夜ネイビー' }, desc: { zh: '星夜深蓝 · 沉稳暗蓝夜间主力', en: 'Starry Navy · Quiet midnight navy', ja: '星夜ネイビー · 落ち着いた夜間ブルー' }, vars: { bg: '#0d1729', panel: '#08101e', ink: '#f0f6ff', muted: '#95adc9', accent: '#60a5fa', border: '#1e3357', active: '#162847' } },
    { id: 'obsidian', swatch: '#94a3b8', name: { zh: '墨曜极黑', en: 'Obsidian', ja: 'オブシディアン' }, desc: { zh: '墨曜极黑 · OLED 纯净深色表面', en: 'Obsidian · Pure dark OLED palette', ja: 'オブシディアン · 純粋なダーク配色' }, vars: { bg: '#121316', panel: '#0b0c0e', ink: '#f4f4f5', muted: '#a1a1aa', accent: '#60a5fa', border: '#27272a', active: '#1e2430' } },
    { id: 'cyber', swatch: '#22d3ee', name: { zh: '赛博夜霓', en: 'Night Cyan', ja: 'ナイトシアン' }, desc: { zh: '赛博夜霓 · 暗色高辨识青蓝边框', en: 'Night Cyan · Crisp cyan on dark slate', ja: 'ナイトシアン · 暗背景に鮮明なシアン' }, vars: { bg: '#0d1421', panel: '#080d17', ink: '#e6faff', muted: '#8ab8c9', accent: '#22d3ee', border: '#1b3a4b', active: '#112a3a' } },
    { id: 'hc', swatch: '#facc15', name: { zh: '高对比护眼', en: 'High Contrast', ja: 'ハイコントラスト' }, desc: { zh: '高对比护眼 · WCAG AAA 级强辨识对比', en: 'High Contrast · WCAG AAA legibility', ja: 'ハイコントラスト · 高い視認性' }, vars: { bg: '#000000', panel: '#0a0a0a', ink: '#ffffff', muted: '#e5e5e5', accent: '#facc15', border: '#facc15', active: '#262000' } },
  ];

  // --- Benchmarks Data (Strictly NO Competitor Brand Names) ---
  const BENCH_SUMMARY = [
    { label: { zh: '中文桌面 · VS 某市占率最高输入法', en: 'Desktop CN · vs Leading Market IME', ja: 'PC 中国語 · 最大手 IME 比較' }, samples: '9,350', xy: 78.28, base: 70.96, delta: '+7.32%', note: { zh: '逐字 90.32% vs 86.63% · 独胜 2.56×', en: 'Char 90.32% vs 86.63% · 2.56× wins', ja: '文字精度 90.32% vs 86.63%' } },
    { label: { zh: '中文移动 · VS 系统原生输入法', en: 'Mobile CN · vs System Native IME', ja: 'モバイル中国語 · OS 標準比較' }, samples: '265', xy: 64.53, base: 36.98, delta: '+27.55%', note: { zh: '逐字 78.51% vs 56.43% · 独胜 7.08×', en: 'Char 78.51% vs 56.43% · 7.08× wins', ja: '文字精度 78.51% vs 56.43%' } },
    { label: { zh: '日语全句 · VS 系统原生日语输入法', en: 'Japanese Sentences · vs System Native', ja: '日本語文変換 · OS 標準比較' }, samples: '523', xy: 75.3, base: 66.9, delta: '+8.4%', note: { zh: '中位延迟 0.11 ms（27.5× 提速）', en: 'p50 0.11 ms (27.5× faster)', ja: 'p50 0.11 ms（27.5 倍高速）' } },
    { label: { zh: '日语日常 · VS 系统原生日语输入法', en: 'Everyday Japanese · vs System Native', ja: '日本語日常文 · OS 標準比較' }, samples: '88', xy: 87.5, base: 75.0, delta: '+12.5%', note: { zh: 'Top-5 96.6% · 敬语与片假名', en: 'Top-5 96.6% · Keigo & Katakana', ja: 'Top-5 96.6% · 敬語・カタカナ' } },
    { label: { zh: '移动英语纠错 · VS 系统原生英语键盘', en: 'Mobile EN Autocorrect · vs System Native', ja: 'モバイル英語補正 · OS 標準比較' }, samples: '128', xy: 99.2, base: 96.1, delta: '+3.1%', note: { zh: 'p50 0.30 ms（6.8× 提速）· 0 误改', en: 'p50 0.30 ms (6.8× faster) · 0% false pos', ja: 'p50 0.30 ms（6.8 倍高速）· 誤補正 0%' } },
    { label: { zh: '移动英语缩略词 · VS 系统原生英语键盘', en: 'Mobile EN Contractions · vs System Native', ja: 'モバイル英語短縮形 · OS 標準比較' }, samples: '39', xy: 100.0, base: 87.2, delta: '+12.8%', note: { zh: '39 / 39 全对 · 语境预测 Top-3 100%', en: '39 / 39 exact · Top-3 next-word 100%', ja: '39 / 39 全問正解 · 次語予測 100%' } },
  ];

  const BENCH_CN12 = [
    { cat: { zh: '网址直通 (URL)', en: 'URLs', ja: 'URL 直通' }, n: 149, xy: '100.00%', base: '77.18%', diff: '+22.82%', char: '100.00% vs 93.25%' },
    { cat: { zh: '中文数词与量词', en: 'Numbers & Classifiers', ja: '数詞・量詞' }, n: 432, xy: '98.84%', base: '65.28%', diff: '+33.56%', char: '99.28% vs 84.53%' },
    { cat: { zh: '邮箱自动识别', en: 'Email Addresses', ja: 'メール自動認識' }, n: 160, xy: '98.75%', base: '47.50%', diff: '+51.25%', char: '99.32% vs 84.44%' },
    { cat: { zh: '缩略与尾声母整句', en: 'Abbreviated Phrases', ja: '省略・頭文字入力' }, n: 600, xy: '95.83%', base: '86.33%', diff: '+9.50%', char: '96.25% vs 92.60%' },
    { cat: { zh: '高频常用词组', en: 'High-Frequency Vocabulary', ja: '高頻度語彙' }, n: 3348, xy: '94.59%', base: '87.28%', diff: '+7.31%', char: '95.93% vs 90.29%' },
    { cat: { zh: '中英混排与品牌词', en: 'CN-EN & Brand Terms', ja: '中英混在・固有名詞' }, n: 602, xy: '88.54%', base: '63.95%', diff: '+24.59%', char: '97.72% vs 89.12%' },
    { cat: { zh: '标点与符号混输', en: 'Mixed Punctuation', ja: '記号混在' }, n: 482, xy: '78.01%', base: '77.18%', diff: '+0.83%', char: '95.98% vs 96.24%' },
    { cat: { zh: '技术字面量与术语', en: 'Technical Literals', ja: '技術用語' }, n: 39, xy: '76.92%', base: '20.51%', diff: '+56.41%', char: '90.13% vs 68.85%' },
    { cat: { zh: '日常口语短句', en: 'Colloquial Short', ja: '日常短文' }, n: 1679, xy: '65.40%', base: '66.23%', diff: '-0.83%', char: '79.24% vs 79.52%' },
    { cat: { zh: '日常口语中句', en: 'Colloquial Medium', ja: '日常中文' }, n: 805, xy: '51.55%', base: '51.80%', diff: '-0.25%', char: '86.87% vs 87.24%' },
    { cat: { zh: '专名实体（基础包）', en: 'Named Entities (Base)', ja: '固有表現（基本辞書）' }, n: 485, xy: '45.36%', base: '51.55%', diff: '-6.19%', char: '63.98% vs 66.93%' },
    { cat: { zh: '日常口语长句', en: 'Colloquial Long', ja: '日常長文' }, n: 569, xy: '30.05%', base: '31.28%', diff: '-1.23%', char: '86.55% vs 86.58%' },
  ];

  // --- Studio Tabs ---
  const STUDIO_VIEWS = {
    common: {
      img: 'assets/studio-common.webp',
      img800: 'assets/studio-common-800w.webp',
      caption: {
        zh: '精简多余底层开关，把全拼/双拼、模糊音、简繁、游戏屏蔽 Emoji、自定义快捷键与主题调节留在触手可及的位置。',
        en: 'Clutter-free settings: Pinyin & 8 Shuangpin schemes, fuzzy tones, game Emoji suppression, custom hotkeys, and appearance.',
        ja: '不要な低層スイッチを整理し、拼音・双拼、曖昧音、ゲーム絵文字抑制、ショートカットを分かりやすく配置。',
      },
    },
    ai: {
      img: 'assets/studio-ai.webp',
      img800: 'assets/studio-ai-800w.webp',
      caption: {
        zh: '基础中/英/日离线语音直接内置、随时试音；桌面端可一键部署 7 款本机 AI 模型与多语方言高级语音，随时释放显存。',
        en: 'Built-in trilingual offline voice with instant mic test, plus 1-click desktop deployment for 7 local AI models and multilingual voice.',
        ja: '内蔵オフライン三言語音声のマイク試聴と、7 種本機 AI・上位音声モデルのワンクリック導入を 1 画面に統合。',
      },
    },
    dict: {
      img: 'assets/studio-dict.webp',
      img800: 'assets/studio-dict-800w.webp',
      caption: {
        zh: '23 套开源专业扩展词库支持批量勾选下载、更新与删除，并支持导入本地词表与管理自学习词条。',
        en: 'Batch-select across 23 open-source specialty dictionaries to download, update, or remove, plus custom lexicon import.',
        ja: '23 種の専門辞書をチェック選択で一括導入・更新・削除。ローカル辞書取り込みにも対応。',
      },
    },
    appearance: {
      img: 'assets/studio-appearance.webp',
      img800: 'assets/studio-appearance-800w.webp',
      caption: {
        zh: '13 套精调视觉主题实时预览，支持浅色、深色、高对比模式以及字号、圆角和候选框方向调节。',
        en: 'Live preview across 13 curated themes with light, dark, and WCAG AAA high-contrast modes plus layout controls.',
        ja: '13 種のテーマをリアルタイムプレビュー。ライト・ダーク・ハイコントラストと表示サイズを自由に調整可能。',
      },
    },
    account: {
      img: 'assets/studio-account.webp',
      img800: 'assets/studio-account-800w.webp',
      caption: {
        zh: '零账号端到端加密同步、每 8 小时本体自动检查更新与每日词库/模型更新开关集中管理。',
        en: 'Zero-account E2EE sync alongside toggleable 8-hour app update checks and daily dictionary/model updates.',
        ja: 'アカウント不要の E2EE 同期と、8 時間ごとの本体更新・毎日辞書モデル更新スイッチを一括管理。',
      },
    },
  };

  function t(obj) {
    return (obj && (obj[state.lang] || obj.zh)) || '';
  }

  function applyI18n() {
    document.documentElement.lang = state.lang === 'en' ? 'en' : state.lang === 'ja' ? 'ja' : 'zh-CN';
    document.querySelectorAll('[data-zh]').forEach((el) => {
      const val = el.getAttribute(`data-${state.lang}`) || el.getAttribute('data-zh');
      if (val === null) return;
      if (val.includes('<br>') || val.includes('<span')) {
        el.innerHTML = val;
      } else {
        el.textContent = val;
      }
    });
    updateThemeLabel();
    renderHeroSample();
    renderLocalAiModels();
    renderSkinButtons();
    renderPlayground();
    renderBenchmarks();
    renderStudioTab();
  }

  function updateThemeLabel() {
    const btn = document.getElementById('theme-toggle');
    if (!btn) return;
    const cur = document.documentElement.getAttribute('data-theme') || 'light';
    const labels = {
      light: { zh: '浅色', en: 'Light', ja: 'ライト' },
      dark: { zh: '深色', en: 'Dark', ja: 'ダーク' },
    };
    btn.textContent = labels[cur][state.lang];
  }

  function renderHeroSample() {
    const s = HERO_SAMPLES[state.heroSample] || HERO_SAMPLES[0];
    const raw = document.getElementById('hero-raw');
    const out = document.getElementById('hero-output');
    const alt = document.getElementById('hero-alt');
    const meta = document.getElementById('hero-meta');
    if (raw) raw.textContent = s.raw;
    if (out) out.textContent = s.output;
    if (alt) alt.textContent = s.alt;
    if (meta) meta.textContent = t(s.meta);
    document.querySelectorAll('[data-hero-sample]').forEach((b) => {
      b.setAttribute('aria-pressed', String(Number(b.dataset.heroSample) === state.heroSample));
    });
  }

  function renderLocalAiModels() {
    const host = document.getElementById('local-ai-list');
    if (!host) return;
    const list = LOCAL_AI_MODELS[state.hwTier] || LOCAL_AI_MODELS.mid;
    host.innerHTML = list.map((m) => `
      <div class="model-item">
        <div class="model-item-top">
          <span class="model-item-name">${t(m.name)}</span>
          <span class="model-item-meta">${m.meta}</span>
        </div>
        <div class="model-item-desc">${t(m.desc)}</div>
      </div>
    `).join('');
    document.querySelectorAll('[data-hw]').forEach((b) => {
      b.setAttribute('aria-pressed', String(b.dataset.hw === state.hwTier));
    });
  }

  function applySkin(skinId) {
    const skin = SKINS.find((s) => s.id === skinId) || SKINS[0];
    state.skin = skin.id;
    const shell = document.getElementById('playground-shell');
    if (shell) {
      shell.style.setProperty('--pg-bg', skin.vars.bg);
      shell.style.setProperty('--pg-panel', skin.vars.panel);
      shell.style.setProperty('--pg-ink', skin.vars.ink);
      shell.style.setProperty('--pg-muted', skin.vars.muted);
      shell.style.setProperty('--pg-accent', skin.vars.accent);
      shell.style.setProperty('--pg-border', skin.vars.border);
      shell.style.setProperty('--pg-cand-active', skin.vars.active);
    }
    const desc = document.getElementById('active-skin-desc');
    if (desc) desc.textContent = t(skin.desc);
    document.querySelectorAll('.skin-btn').forEach((b) => {
      b.setAttribute('aria-pressed', String(b.dataset.skin === skin.id));
    });
  }

  function renderSkinButtons() {
    const grid = document.getElementById('skin-grid');
    if (!grid) return;
    grid.innerHTML = SKINS.map((s) => `
      <button type="button" class="skin-btn" data-skin="${s.id}" aria-pressed="${s.id === state.skin}">
        <span class="skin-swatch" style="background:${s.swatch}"></span>
        <span>${t(s.name)}</span>
      </button>
    `).join('');
    grid.querySelectorAll('.skin-btn').forEach((btn) => {
      btn.addEventListener('click', () => applySkin(btn.dataset.skin));
    });
    applySkin(state.skin);
  }

  function renderPlayground() {
    const panel = document.getElementById('pg-panel');
    if (!panel) return;
    const isMobile = state.device === 'mobile';
    panel.setAttribute('aria-labelledby', `tab-${state.scene}`);

    if (state.scene === 'ai') {
      if (!isMobile) {
        panel.innerHTML = `
          <div class="pg-context-line">
            <span>${t({ zh: '文档编辑：', en: 'Editor:', ja: '編集中：' })}</span>
            <span class="pg-preedit">jin tian wan shang qu shibuya chi ramen ran hou review zhe ge PR</span>
          </div>
          <div class="pg-ime-box">
            <div class="pg-ime-header">
              <span>${t({ zh: '按需 AI 三语混输 · Tab 触发', en: 'On-Demand AI Trilingual · Tab', ja: 'オンデマンド AI 三言語混在 · Tab' })}</span>
              <span>127.0.0.1 · 180 ms</span>
            </div>
            <div class="pg-ime-cands">
              <span class="pg-cand is-first"><span class="pg-cand-num">1</span>今天晚上去渋谷吃ラーメン，然后 review 这个 PR</span>
              <span class="pg-cand"><span class="pg-cand-num">2</span>今天晚上去涩谷吃拉面，然后 review 这个 PR</span>
            </div>
          </div>
          <p class="pg-note">${t({ zh: '默认纯离线，仅在按下 Tab 时调用您部署的本机 AI 或自托管接口，代码、路径与网址完整保留。', en: 'Purely offline by default; invokes local or self-hosted AI only when you press Tab, preserving code and URLs.', ja: '普段はオフライン動作。Tab キー押下時のみローカル AI または自ホスト API を呼び出します。' })}</p>
        `;
      } else {
        panel.innerHTML = `
          <div class="pg-mobile-frame">
            <div class="pg-context-line"><span class="pg-preedit">ming tian gen tokyo team sync release</span></div>
            <div class="pg-mobile-slots">
              <span class="pg-slot is-primary">明天跟東京チーム sync release</span>
              <span class="pg-slot">明天跟东京团队 sync release</span>
              <span class="pg-slot">AI</span>
            </div>
            <p class="pg-note">${t({ zh: '移动端不下载本地大模型，点击键盘 AI 键经由局域网桌面或自托管 HTTPS 接口完成脱敏改写。', en: 'Mobile keeps storage light — tap AI to route scrubbed input through your LAN desktop or HTTPS API.', ja: 'モバイルは重いモデルを持たず、AI キーで LAN または HTTPS API へ安全に接続します。' })}</p>
          </div>
        `;
      }
      return;
    }

    if (state.scene === 'voice') {
      if (!isMobile) {
        panel.innerHTML = `
          <div class="pg-context-line">
            <span>${t({ zh: '桌面候选窗内嵌听写（快捷键可自定义）', en: 'Desktop inline candidate-bar dictation (custom hotkey)', ja: 'PC 候補窓一体型音声入力（ショートカット対応）' })}</span>
          </div>
          <div class="pg-ime-box">
            <div class="pg-voice-bar">
              <div style="display:flex;align-items:center;gap:10px;">
                <span class="pg-wave" aria-hidden="true"><i style="height:8px"></i><i style="height:18px"></i><i style="height:12px"></i><i style="height:20px"></i><i style="height:10px"></i></span>
                <strong>${t({ zh: '内置离线中文语音 · 正在听写 00:04', en: 'Built-in Offline Voice · Listening 00:04', ja: '内蔵オフライン音声 · 認識中 00:04' })}</strong>
              </div>
              <span style="font-size:13px;color:var(--pg-muted)">${t({ zh: '自动标点 · 简繁自适应', en: 'Auto-punctuation · CN/TW aware', ja: '自動句読点 · 簡繁切替' })}</span>
            </div>
            <div class="pg-ime-cands">
              <span class="pg-cand is-first"><span class="pg-cand-num">↵</span>请把下周二的评审会议改到下午三点，谢谢。</span>
            </div>
          </div>
          <p class="pg-note">${t({ zh: '基础中/英/日离线语音直接内置，随当前语言自动启用；桌面端可额外按需安装 AI 多语与 22 种中文方言模型。', en: 'CN, EN, and JP offline voice models ship built in; desktop can optionally add AI multilingual & 22-dialect voice.', ja: '日中英オフライン音声を標準内蔵。PC では多言語・22 方言対応の上位モデルも追加できます。' })}</p>
        `;
      } else {
        panel.innerHTML = `
          <div class="pg-mobile-frame">
            <div class="pg-voice-bar">
              <span class="pg-wave" aria-hidden="true"><i style="height:7px"></i><i style="height:16px"></i><i style="height:11px"></i><i style="height:18px"></i></span>
              <strong>${t({ zh: '键盘区域原位听写 · 无悬浮气泡', en: 'In-Place Keyboard Dictation · No Overlay', ja: 'キーボード内音声入力・フローティングなし' })}</strong>
            </div>
            <div class="pg-ime-cands">
              <span class="pg-cand is-first">下午三点会议室见，资料已经发到群里了。</span>
            </div>
            <p class="pg-note">${t({ zh: 'Android 应用内按需下载轻量基础三语离线语音（保持 ~50 MB 精简安装包），横竖屏原位展开零跳动；并配备单行系统底栏、纯内存剪贴板与 Android 11+ 系统自动填充内联。', en: 'Android downloads lightweight trilingual offline voice on demand (keeping the APK ~50 MB) with in-place dictation, a single-row system chin, in-memory clipboard, and Android 11+ Inline Autofill.', ja: 'Android は軽量三言語オフライン音声をアプリ内から必要に応じて導入（約 50 MB の軽量 APK を維持）。1 行ボトムバー、メモリ内クリップボード、Android 11+ Inline Autofill にも対応します。' })}</p>
          </div>
        `;
      }
      return;
    }

    if (state.scene === 'ja') {
      if (!isMobile) {
        panel.innerHTML = `
          <div class="pg-context-line">
            <span>${t({ zh: '72.8 万词形态学文节切分：', en: '728k Morphological Bunsetsu:', ja: '72.8 万語形態素・文節変換：' })}</span>
            <span class="pg-preedit">kyouha|shibuyade|ra-menwo|tabemasu</span>
          </div>
          <div class="pg-ime-box">
            <div class="pg-ime-header">
              <span>← / → ${t({ zh: '切换文节 · Shift+←/→ 伸缩 · F6–F10 假名/英数', en: 'move segment · Shift+←/→ resize · F6–F10 kana/latin', ja: '文節移動 · Shift+←/→ 伸縮 · F6–F10 仮名/英数' })}</span>
              <span>0.11 ms</span>
            </div>
            <div class="pg-ime-cands">
              <span class="pg-cand is-first"><span class="pg-cand-num">1</span>今日は渋谷でラーメンを食べます</span>
              <span class="pg-cand"><span class="pg-cand-num">2</span>今日は渋谷でらーめんを食べます</span>
              <span class="pg-cand"><span class="pg-cand-num">3</span>きょうは渋谷でラーメンを食べます</span>
            </div>
          </div>
          <p class="pg-note">${t({ zh: '纯离线日语全句转换精度领先系统原生 +8.4%（日常用语 +12.5%），中位响应仅 0.11 ms。', en: 'Leads native Japanese conversion by +8.4% (+12.5% everyday phrases) at 0.11 ms median latency.', ja: 'システム標準を +8.4%（日常文 +12.5%）上回る変換精度を中央値 0.11 ms で実現。' })}</p>
        `;
      } else {
        panel.innerHTML = `
          <div class="pg-mobile-frame">
            <div class="pg-mobile-slots">
              <span class="pg-slot is-primary">渋谷でラーメン</span>
              <span class="pg-slot">渋谷でらーめん</span>
              <span class="pg-slot">しぶやで</span>
            </div>
            <div class="pg-flick-grid" aria-label="12 键日语滑行键盘示例">
              <div class="pg-flick-key">あ<span class="pg-flick-sub">い う え お</span></div>
              <div class="pg-flick-key">か<span class="pg-flick-sub">き く け こ</span></div>
              <div class="pg-flick-key is-focus">さ<span class="pg-flick-sub">し す せ そ</span></div>
              <div class="pg-flick-key">た<span class="pg-flick-sub">ち つ て と</span></div>
              <div class="pg-flick-key">な<span class="pg-flick-sub">に ぬ ね の</span></div>
              <div class="pg-flick-key">は<span class="pg-flick-sub">ひ ふ へ ほ</span></div>
              <div class="pg-flick-key">ま<span class="pg-flick-sub">み む め も</span></div>
              <div class="pg-flick-key">や<span class="pg-flick-sub">ゆ よ</span></div>
              <div class="pg-flick-key">ら<span class="pg-flick-sub">り る れ ろ</span></div>
              <div class="pg-flick-key">゛゜小</div>
              <div class="pg-flick-key">わ<span class="pg-flick-sub">を ん ー</span></div>
              <div class="pg-flick-key">、。？！</div>
            </div>
            <p class="pg-note">${t({ zh: '原生 12 键假名滑行（フリック入力）与罗马字全键盘一键切换，支持浊音与小假名循环。', en: 'Authentic 12-Key Kana Flick with dakuten/small-kana cycling and 1-tap Romaji QWERTY toggle.', ja: '本格的な 12 キー・フリック入力（濁点・小文字循環対応）とローマ字配列をワンタップ切替。' })}</p>
          </div>
        `;
      }
      return;
    }

    if (state.scene === 'en') {
      panel.innerHTML = `
        <div class="pg-mobile-frame">
          <div class="pg-context-line">
            <span>${t({ zh: '移动端 12 万词英语三栏引擎：', en: 'Mobile 120k 3-Slot English Engine:', ja: 'モバイル 12 万語 3 枠英語エンジン：' })}</span>
            <span class="pg-preedit">definately</span>
          </div>
          <div class="pg-mobile-slots">
            <span class="pg-slot">"definately"</span>
            <span class="pg-slot is-primary">definitely</span>
            <span class="pg-slot">definite</span>
          </div>
          <p class="pg-note">${t({ zh: '左栏原文锁定、中栏智能纠错（99.2% 纠错率 · 100% 缩略词自动补全）、右栏次选补全；空格纠错后按退格即时撤回，配套动态 26 键隐形触控热区。桌面英文保持原生直通，完美适配 IDE 与终端。', en: 'Literal lock / smart autocorrect (99.2% accuracy, 100% contractions) / completion, with instant Backspace undo and adaptive 26-key hitboxes. Desktop English stays direct pass-through for IDEs and terminals.', ja: '原文保持・自動補正（99.2% 精度・短縮形 100%）・候補補完の 3 枠構成。スペース補正後のバックスペース即戻しと動的熱区に対応。' })}</p>
        </div>
      `;
      return;
    }

    // cn scene
    panel.innerHTML = `
      <div class="pg-context-line">
        <span>${t({ zh: '全拼 / 8 套双拼 + 11.17 MB 神经重排：', en: 'Quanpin / 8 Shuangpin + 11.17 MB Neural Reranker:', ja: '全拼・8 種双拼 ＋ 11.17 MB 神経再順位：' })}</span>
        <span class="pg-preedit">xing yu shu ru fa chun li xian ye hen zhun</span>
      </div>
      <div class="pg-ime-box">
        <div class="pg-ime-header">
          <span>${t({ zh: '简体 / 台湾正体 (Ctrl+Shift+F) · 拆字 (Shift+U) · 人名 (Ctrl+Shift+R)', en: 'Simplified / TW Traditional · Radical Lookup · Name Mode', ja: '簡体 / 台湾正体 · 部首逆引き · 人名モード' })}</span>
          <span>4.91 MB RSS</span>
        </div>
        <div class="pg-ime-cands">
          <span class="pg-cand is-first"><span class="pg-cand-num">1</span>星语输入法纯离线也很准</span>
          <span class="pg-cand"><span class="pg-cand-num">2</span>星语输入法纯离线</span>
          <span class="pg-cand"><span class="pg-cand-num">3</span>星语</span>
          <span class="pg-cand"><span class="pg-cand-num">4</span>星宇</span>
        </div>
      </div>
      <p class="pg-note">${t({ zh: '44 万+ 开源词库叠加 107 万+ 统计模型与端侧神经重排，支持网址/邮箱/小键盘数字直通补全与 23 套扩展专业词库。', en: '440k+ lexicon, 1.07M+ n-grams, and on-device neural reranking with URL/email completion and 23 specialty dictionaries.', ja: '44 万語辞書・107 万 N-gram・端末内神経再順位を搭載。URL・メール補完と 23 種の専門辞書に対応。' })}</p>
    `;
  }

  function renderBenchmarks() {
    const barsHost = document.getElementById('bench-bars');
    const tableHost = document.getElementById('bench-table-wrap');
    if (!barsHost || !tableHost) return;

    document.querySelectorAll('[data-bench]').forEach((b) => {
      b.setAttribute('aria-pressed', String(b.dataset.bench === state.benchMode));
    });

    const xyLbl = t({ zh: '星语离线', en: 'XingYu', ja: '星語' });
    const baseLbl = t({ zh: '对照基线', en: 'Baseline', ja: '比較基準' });

    if (state.benchMode === 'summary') {
      barsHost.style.display = 'grid';
      barsHost.innerHTML = BENCH_SUMMARY.map((item) => `
        <article class="bbar-card">
          <div class="bbar-top">
            <span class="bbar-title">${t(item.label)}</span>
            <span class="bbar-delta">${item.delta}</span>
          </div>
          <div class="bbar-track-group">
            <div class="bbar-row">
              <span>${xyLbl}</span>
              <div class="bbar-track"><div class="bbar-fill" style="width:${item.xy}%"></div></div>
              <span class="bbar-val">${item.xy}%</span>
            </div>
            <div class="bbar-row">
              <span>${baseLbl}</span>
              <div class="bbar-track"><div class="bbar-fill is-base" style="width:${item.base}%"></div></div>
              <span class="bbar-val">${item.base}%</span>
            </div>
          </div>
          <div style="font-size:13px;color:var(--ink-muted)">n = ${item.samples} · ${t(item.note)}</div>
        </article>
      `).join('');

      tableHost.innerHTML = `
        <table class="bench-table">
          <thead>
            <tr>
              <th>${t({ zh: '评测维度与基线', en: 'Benchmark & Baseline', ja: '評価項目と比較基準' })}</th>
              <th class="num">${t({ zh: '样本量', en: 'Samples', ja: '件数' })}</th>
              <th class="num">${t({ zh: '星语（纯离线）', en: 'XingYu (Offline)', ja: '星語（オフライン）' })}</th>
              <th class="num">${t({ zh: '对照基线', en: 'Baseline', ja: '比較基準' })}</th>
              <th class="num">${t({ zh: '差值', en: 'Delta', ja: '差分' })}</th>
              <th>${t({ zh: '关键指标', en: 'Highlights', ja: '主な指標' })}</th>
            </tr>
          </thead>
          <tbody>
            ${BENCH_SUMMARY.map((item) => `
              <tr>
                <td><strong>${t(item.label)}</strong></td>
                <td class="num">${item.samples}</td>
                <td class="num"><strong>${item.xy}%</strong></td>
                <td class="num">${item.base}%</td>
                <td class="num bench-pos">${item.delta}</td>
                <td>${t(item.note)}</td>
              </tr>
            `).join('')}
          </tbody>
        </table>
      `;
    } else {
      barsHost.style.display = 'none';
      tableHost.innerHTML = `
        <table class="bench-table">
          <thead>
            <tr>
              <th>${t({ zh: '中文场景分类（VS 某市占率最高输入法）', en: 'Chinese Category (vs Leading Market IME)', ja: '中国語カテゴリ（最大手 IME 比較）' })}</th>
              <th class="num">${t({ zh: '样本数', en: 'Samples', ja: '件数' })}</th>
              <th class="num">${t({ zh: '星语 Top-1', en: 'XingYu Top-1', ja: '星語 Top-1' })}</th>
              <th class="num">${t({ zh: '基线 Top-1', en: 'Baseline Top-1', ja: '基準 Top-1' })}</th>
              <th class="num">${t({ zh: '差值', en: 'Delta', ja: '差分' })}</th>
              <th class="num">${t({ zh: '逐字准确率', en: 'Char Accuracy', ja: '文字精度' })}</th>
            </tr>
          </thead>
          <tbody>
            ${BENCH_CN12.map((r) => `
              <tr>
                <td><strong>${t(r.cat)}</strong></td>
                <td class="num">${r.n.toLocaleString()}</td>
                <td class="num"><strong>${r.xy}</strong></td>
                <td class="num">${r.base}</td>
                <td class="num ${r.diff.startsWith('+') ? 'bench-pos' : ''}">${r.diff}</td>
                <td class="num">${r.char}</td>
              </tr>
            `).join('')}
          </tbody>
        </table>
      `;
    }
  }

  function renderStudioTab() {
    const view = STUDIO_VIEWS[state.studioTab] || STUDIO_VIEWS.common;
    const img = document.getElementById('studio-img');
    const cap = document.getElementById('studio-caption');
    if (img) {
      img.src = view.img;
      img.srcset = `${view.img800} 800w, ${view.img} 1440w`;
    }
    if (cap) cap.textContent = t(view.caption);
    document.querySelectorAll('[data-studio]').forEach((b) => {
      const sel = b.dataset.studio === state.studioTab;
      b.setAttribute('aria-selected', String(sel));
      b.tabIndex = sel ? 0 : -1;
    });
  }

  function highlightCurrentPlatform() {
    const ua = navigator.userAgent || '';
    let os = 'windows';
    if (/iPhone|iPad|iPod/i.test(ua)) os = 'ios';
    else if (/Android/i.test(ua)) os = 'android';
    else if (/Macintosh|Mac OS X/i.test(ua)) os = 'macos';
    document.querySelectorAll('.dl-row').forEach((row) => {
      row.classList.toggle('is-current-os', row.dataset.platform === os);
    });
    const cta = document.getElementById('hero-primary-cta');
    if (cta) cta.href = `#download-${os}`;
  }

  function compareSemver(a, b) {
    const pa = String(a || '').replace(/^v/i, '').split('.').map((x) => parseInt(x, 10) || 0);
    const pb = String(b || '').replace(/^v/i, '').split('.').map((x) => parseInt(x, 10) || 0);
    for (let i = 0; i < 3; i += 1) {
      if ((pa[i] || 0) !== (pb[i] || 0)) return (pa[i] || 0) - (pb[i] || 0);
    }
    return 0;
  }

  async function hydrateLatestRelease() {
    const verEl = document.getElementById('header-version');
    if (verEl) verEl.textContent = FALLBACK_VERSION;
    if (location.protocol === 'file:') return;
    try {
      const res = await fetch(`https://api.github.com/repos/${REPO}/releases/latest`, {
        headers: { Accept: 'application/vnd.github+json' },
      });
      if (!res.ok) return;
      const rel = await res.json();
      if (!rel.tag_name || compareSemver(rel.tag_name, FALLBACK_VERSION) < 0) return;
      if (verEl) verEl.textContent = rel.tag_name;
      const assets = Array.isArray(rel.assets) ? rel.assets : [];
      const findUrl = (re) => {
        const hit = assets.find((a) => re.test(a.name || '') && !String(a.name).endsWith('.sha256'));
        return hit ? hit.browser_download_url : null;
      };
      const map = [
        ['dl-win-setup', /Setup-x64\.exe$/i],
        ['dl-win-portable', /Windows-Portable.*\.zip$/i],
        ['dl-mac-dmg', /macOS-Universal2-signed-notarized\.dmg$/i],
        ['dl-android-apk', /Android-arm64\.apk$/i],
      ];
      map.forEach(([id, re]) => {
        const url = findUrl(re);
        const el = document.getElementById(id);
        if (url && el) el.href = url;
      });
    } catch (_) {
      // Static GitHub Releases fallback remains active offline.
    }
  }

  function wireTablistKeyboard(selector, onSelect) {
    const tabs = Array.from(document.querySelectorAll(selector));
    tabs.forEach((tab, idx) => {
      tab.addEventListener('click', () => onSelect(tab));
      tab.addEventListener('keydown', (e) => {
        let next = -1;
        if (e.key === 'ArrowRight') next = (idx + 1) % tabs.length;
        else if (e.key === 'ArrowLeft') next = (idx - 1 + tabs.length) % tabs.length;
        else if (e.key === 'Home') next = 0;
        else if (e.key === 'End') next = tabs.length - 1;
        if (next >= 0) {
          e.preventDefault();
          tabs[next].focus();
          onSelect(tabs[next]);
        }
      });
    });
  }

  function init() {
    try {
      const savedLang = localStorage.getItem('xingyu-site-lang');
      if (savedLang === 'zh' || savedLang === 'en' || savedLang === 'ja') state.lang = savedLang;
    } catch (_) {}

    const langBtn = document.getElementById('language');
    if (langBtn) {
      langBtn.addEventListener('click', () => {
        const order = ['zh', 'en', 'ja'];
        state.lang = order[(order.indexOf(state.lang) + 1) % order.length];
        try { localStorage.setItem('xingyu-site-lang', state.lang); } catch (_) {}
        applyI18n();
      });
    }

    const themeBtn = document.getElementById('theme-toggle');
    if (themeBtn) {
      themeBtn.addEventListener('click', () => {
        const cur = document.documentElement.getAttribute('data-theme') || 'light';
        const next = cur === 'dark' ? 'light' : 'dark';
        document.documentElement.setAttribute('data-theme', next);
        try { localStorage.setItem('xingyu-site-theme', next); } catch (_) {}
        updateThemeLabel();
      });
    }

    document.querySelectorAll('[data-hero-sample]').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.heroSample = Number(btn.dataset.heroSample) || 0;
        renderHeroSample();
      });
    });

    document.querySelectorAll('[data-hw]').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.hwTier = btn.dataset.hw || 'mid';
        renderLocalAiModels();
      });
    });

    wireTablistKeyboard('.pg-tablist [role="tab"]', (tab) => {
      state.scene = tab.dataset.scene || 'ai';
      document.querySelectorAll('.pg-tablist [role="tab"]').forEach((tEl) => {
        const sel = tEl === tab;
        tEl.setAttribute('aria-selected', String(sel));
        tEl.tabIndex = sel ? 0 : -1;
      });
      renderPlayground();
    });

    document.querySelectorAll('[data-device]').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.device = btn.dataset.device || 'desktop';
        document.querySelectorAll('[data-device]').forEach((b) => {
          b.setAttribute('aria-pressed', String(b.dataset.device === state.device));
        });
        renderPlayground();
      });
    });

    document.querySelectorAll('[data-bench]').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.benchMode = btn.dataset.bench || 'summary';
        renderBenchmarks();
      });
    });

    wireTablistKeyboard('.studio-tabs [role="tab"]', (tab) => {
      state.studioTab = tab.dataset.studio || 'common';
      renderStudioTab();
    });

    highlightCurrentPlatform();
    applyI18n();
    hydrateLatestRelease();
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
