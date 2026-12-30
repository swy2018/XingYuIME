use xingyu_core::XingYuCore;

fn feed_and_get(core: &mut XingYuCore, input: &str) -> (String, Vec<String>) {
    core.clear_composition_and_history();
    for ch in input.chars() {
        let _ = core.process_key_mapped(ch as i32, 0);
    }
    let (_, snap) = core.snapshot_atomic();
    match snap {
        Some(s) => (
            s.preedit,
            s.candidates.into_iter().map(|c| c.text).collect(),
        ),
        None => (String::new(), Vec::new()),
    }
}

#[test]
fn real_world_shuangpin_and_quanpin_candidate_quality() {
    let dir = std::env::temp_dir().join(format!("xy_cand_quality_{}", uuid::Uuid::new_v4()));
    let mut core = XingYuCore::open(&dir).unwrap();
    core.settings.input.page_size = 9;
    core.settings.input.input_mode = "shuangpin".into();
    core.settings.input.shuangpin_scheme = "xiaohe".into();
    core.settings.input.last_initial_enabled = true;
    core.settings.input.full_pinyin_preedit = false;
    core.apply_runtime_options(Some(false));

    let sp_checks: &[(&str, &str)] = &[
        ("womkt", "我明天"),
        ("womktm", "我明天"),
        ("womktmq", "我明天去"),
        ("jbtmw", "今天我"),
        ("jbtmwju", "今天晚上"),
        ("woxlq", "我想去"),
        ("sjbderui", "三百二十"),
        ("sjbderuiwu", "三百二十五"),
        ("sjbdqiuiwu", "三百七十五"),
        ("sjbdjquiba", "三百九十八"),
        ("yiqmlkbaui", "一千零八十"),
        ("llwjwuqmsjbd", "两万五千三百"),
        ("womdlesjbderuige", "我买了三百二十个"),
        ("erui", "而是"),
        ("qiui", "其实"),
        ("jqui", "就是"),
        ("yiqm", "以前"),
        ("nihcm", "你好吗"),
        ("wobuu", "我不是"),
        ("wobuv", "我不知"),
        ("xpxpn", "谢谢你"),
        ("ufmeu", "什么是"),
        ("ufmeuih", "什么时候"),
        ("womfq", "我们去"),
        ("womfyiqiq", "我们一起去"),
        ("wozdj", "我在家"),
        ("woyij", "我已经"),
        ("vsgor", "中国人"),
        ("kdyrr", "开源人"),
        ("grjmc", "关键词"),
        ("ybw", "因为"),
        ("ulp", "双拼"),
        ("qkk", "情况"),
        ("woq", "我去"),
        ("wov", "我这"),
        ("wou", "我是"),
        ("woi", "我吃"),
        ("wom", "我们"),
        ("wox", "我想"),
        ("jbt", "今天"),
        ("mkt", "明天"),
        ("zot", "昨天"),
        ("daj", "大家"),
        ("womkxz", "我名"),
        ("github", "GitHub"),
        ("vscode", "VS Code"),
        ("qwerty", "qwerty"),
    ];

    println!("=== BUILTIN ENGINE: XIAOHE SHUANGPIN ===");
    for &(inp, expect) in sp_checks {
        let (pre, cands) = feed_and_get(&mut core, inp);
        let top: Vec<&str> = cands.iter().take(7).map(|s| s.as_str()).collect();
        println!("{inp:<12} ({expect:<10}) | pre={pre:<18} | {:?}", top);
        assert!(
            !cands.is_empty(),
            "Xiaohe '{inp}' produced empty candidate box!"
        );
        assert!(
            cands.iter().take(6).any(|c| c == expect),
            "Xiaohe '{inp}' expected '{expect}' in top-6, got {:?}",
            top
        );
    }
    // Check prefix retention on `womkt` (like iOS native: 我明天 + 我明/我名 + 我) & `womktmq` (我明天去 + 我明天)
    let (_, womkt_cands) = feed_and_get(&mut core, "womkt");
    assert_eq!(womkt_cands[0], "我明天");
    assert!(womkt_cands.iter().any(|c| c == "我明" || c == "我名"));
    assert!(womkt_cands.iter().any(|c| c == "我"));
    let (_, womktmq_cands) = feed_and_get(&mut core, "womktmq");
    assert_eq!(womktmq_cands[0], "我明天去");
    assert!(womktmq_cands.iter().any(|c| c == "我明天"));
    // Zero emoji Frankenstein sentences (`👋吗`, `🇨🇳人`, `→我是`)
    let (_, nihcm_cands) = feed_and_get(&mut core, "nihcm");
    assert!(!nihcm_cands.iter().any(|c| c.contains("👋吗")), "emoji glued: {nihcm_cands:?}");
    let (_, vsgor_cands) = feed_and_get(&mut core, "vsgor");
    assert!(!vsgor_cands.iter().any(|c| c.contains("🇨🇳人")), "flag glued: {vsgor_cands:?}");
    // Strict Shuangpin z/c/s vs zh/ch/sh separation (positive CJK 2-char + negative assertions for wos/woz/woc & single keys!)
    let (_, wos_cands) = feed_and_get(&mut core, "wos");
    assert!(!wos_cands.iter().any(|c| c == "我是"), "Shuangpin 'wos' leaked '我是': {wos_cands:?}");
    assert!(
        wos_cands.iter().any(|c| c.starts_with('我') && c.chars().count() == 2 && c.chars().all(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch))),
        "Shuangpin 'wos' must produce real 2-char s-initial CJK completion: {wos_cands:?}"
    );
    let (_, woz_cands) = feed_and_get(&mut core, "woz");
    assert!(!woz_cands.iter().any(|c| c == "我这" || c == "我知"), "Shuangpin 'woz' leaked zh-: {woz_cands:?}");
    assert!(
        woz_cands.iter().any(|c| matches!(c.as_str(), "我在" | "我自" | "我做" | "我总" | "我最" | "我再")),
        "Shuangpin 'woz' must produce real flat-tongue 2-char completion: {woz_cands:?}"
    );
    let (_, woc_cands) = feed_and_get(&mut core, "woc");
    assert!(!woc_cands.iter().any(|c| c == "我吃" || c == "我出"), "Shuangpin 'woc' leaked ch-: {woc_cands:?}");
    assert!(
        woc_cands.iter().any(|c| c.starts_with('我') && c.chars().count() == 2 && c.chars().all(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch))),
        "Shuangpin 'woc' must produce real flat-tongue 2-char CJK completion: {woc_cands:?}"
    );

    // R22 + R24: Single-key Shuangpin z/c/s strictly returns real flat-tongue CJK chars while v/i/u returns zh/ch/sh
    let (_, sp_s) = feed_and_get(&mut core, "s");
    assert!(sp_s.iter().any(|c| c == "四" || c == "所"), "Shuangpin 's' missing flat-tongue CJK: {sp_s:?}");
    assert!(!sp_s.iter().any(|c| c == "是" || c == "上" || c == "说"), "Shuangpin 's' leaked sh-: {sp_s:?}");
    let (_, sp_z) = feed_and_get(&mut core, "z");
    assert!(sp_z.iter().any(|c| c == "在" || c == "自"), "Shuangpin 'z' missing flat-tongue CJK: {sp_z:?}");
    assert!(!sp_z.iter().any(|c| c == "中" || c == "这" || c == "之"), "Shuangpin 'z' leaked zh-: {sp_z:?}");
    let (_, sp_c) = feed_and_get(&mut core, "c");
    assert!(sp_c.iter().any(|c| c == "从" || c == "次"), "Shuangpin 'c' missing flat-tongue CJK: {sp_c:?}");
    assert!(!sp_c.iter().any(|c| c == "出" || c == "成" || c == "长"), "Shuangpin 'c' leaked ch-: {sp_c:?}");
    let (_, sp_u) = feed_and_get(&mut core, "u");
    assert!(sp_u.iter().any(|c| c == "是"), "Shuangpin 'u' (sh) should include '是': {sp_u:?}");
    let (_, sp_v) = feed_and_get(&mut core, "v");
    assert!(sp_v.iter().any(|c| c == "这"), "Shuangpin 'v' (zh) should include '这': {sp_v:?}");
    let (_, sp_i) = feed_and_get(&mut core, "i");
    assert!(sp_i.iter().any(|c| c == "出"), "Shuangpin 'i' (ch) should include '出': {sp_i:?}");

    // R08 + R09 + R09a + R09c: URL, email (incl. _, +, and >64-byte RFC 5321 emails!)
    let long_email = "very.long_user+tag_1234567890_abcdefghijklmnopqrstuvwxyz@sub.example.com";
    for addr in [
        "http://1",
        "www.baidu.com",
        "abc@example.com",
        "user@163.com",
        "a_b@example.com",
        "a+b@example.com",
        long_email,
    ] {
        // Note: '.' before '@' requires page_comma_period=false; verify both default ('_', '+') and non-paging ('.', '-')!
        if addr == long_email {
            core.settings.hotkeys.page_comma_period = false;
        }
        let (addr_pre, addr_cands) = feed_and_get(&mut core, addr);
        assert_eq!(addr_pre, addr, "{addr} preedit corrupted: {addr_pre}");
        assert_eq!(addr_cands, vec![addr.to_string()], "{addr} candidates: {addr_cands:?}");
        let (_, addr_commit) = core.process_key_mapped(0x20, 0);
        assert_eq!(addr_commit.as_deref(), Some(addr));
        assert!(
            !core.snapshot_atomic().1.map(|s| s.is_composing).unwrap_or(false),
            "{addr} left residual composition after Space commit"
        );
    }
    // Also verify a.b@example.com and a-b@example.com cleanly when ./- paging hotkeys are off
    core.settings.hotkeys.page_comma_period = false;
    core.settings.hotkeys.page_minus_equal = false;
    for addr in ["a.b@example.com", "a-b@example.com"] {
        let (addr_pre, addr_cands) = feed_and_get(&mut core, addr);
        assert_eq!(addr_pre, addr, "{addr} preedit corrupted: {addr_pre}");
        assert_eq!(addr_cands, vec![addr.to_string()], "{addr} candidates: {addr_cands:?}");
        let (_, addr_commit) = core.process_key_mapped(0x20, 0);
        assert_eq!(addr_commit.as_deref(), Some(addr));
    }
    core.settings.hotkeys.page_comma_period = true;
    core.settings.hotkeys.page_minus_equal = true;

    // RAW01 + RAW01-T: Continuous typing (WITHOUT clear_composition_and_history!) + positive control:
    // 1. Positive control proves bigram learning actually works (`wo ` -> `nihc ` -> `wo ` surfaces "你好")
    // 2. Negative privacy check proves URL with secrets (`https://a.cn/?token=abc123`) is NEVER learned!
    let type_commit = |c: &mut XingYuCore, code: &str| -> Option<String> {
        for ch in code.chars() {
            let _ = c.process_key_mapped(ch as i32, 0);
        }
        c.process_key_mapped(0x20, 0).1
    };
    core.clear_composition_and_history();
    assert_eq!(type_commit(&mut core, "wo").as_deref(), Some("我"));
    assert_eq!(type_commit(&mut core, "mc").as_deref(), Some("毛"));
    assert_eq!(type_commit(&mut core, "wo").as_deref(), Some("我"));
    let pos_preds = core
        .snapshot_atomic()
        .1
        .map(|s| s.next_word_predictions)
        .unwrap_or_default();
    assert!(
        pos_preds.iter().any(|p| p == "毛"),
        "RAW01-T positive control failed (single-char bigram learning not triggered): {pos_preds:?}"
    );

    assert_eq!(
        type_commit(&mut core, "https://a.cn/?token=abc123").as_deref(),
        Some("https://a.cn/?token=abc123")
    );
    assert_eq!(type_commit(&mut core, "wo").as_deref(), Some("我"));
    let preds_after_url = core
        .snapshot_atomic()
        .1
        .map(|s| s.next_word_predictions)
        .unwrap_or_default();
    assert!(
        !preds_after_url
            .iter()
            .any(|p| p.contains("token=abc123") || p.contains("https://")),
        "RAW01 leaked URL/token into next_word_predictions: {preds_after_url:?}"
    );
    // T01: Non-vacuous persistence check — verify flushed user freq & bigrams recorded positive control `我 -> 毛`
    // and recorded ZERO URL/token entries even underneath single-char prediction filtering!
    core.builtin.flush_user_freq().expect("flush_user_freq must succeed");
    let freq_disk = std::fs::read_to_string(dir.join("builtin_user_freq.json"))
        .expect("builtin_user_freq.json must exist after positive commits");
    let bigram_disk = std::fs::read_to_string(dir.join("builtin_user_bigrams.json"))
        .expect("builtin_user_bigrams.json must exist after positive commits");
    assert!(
        bigram_disk.contains("cn\\t我\\t毛"),
        "RAW01-T positive control missing from builtin_user_bigrams.json: {bigram_disk}"
    );
    assert!(
        !freq_disk.contains("https://") && !freq_disk.contains("token=abc123"),
        "RAW01 leaked URL/token into builtin_user_freq.json: {freq_disk}"
    );
    assert!(
        !bigram_disk.contains("https://") && !bigram_disk.contains("token=abc123"),
        "RAW01 leaked URL/token into builtin_user_bigrams.json: {bigram_disk}"
    );

    // R23: >24-syllable greedy fallback trailing-initial completion (both single-char & multi-syllable tail!)
    let long_sp = format!("{}q", "ni".repeat(24));
    let (_, long_cands) = feed_and_get(&mut core, &long_sp);
    assert!(
        long_cands.first().map(|s| s.ends_with('去') && s.chars().count() == 25).unwrap_or(false),
        "25-syllable trailing initial failed: {:?}",
        long_cands.iter().take(3).collect::<Vec<_>>()
    );
    let long_multi = format!("{}jbt", "ni".repeat(23));
    let (_, long_multi_cands) = feed_and_get(&mut core, &long_multi);
    assert!(
        long_multi_cands.first().map(|s| s.ends_with("今天") && s.chars().count() == 25).unwrap_or(false),
        "25-syllable multi-syl trailing initial (ni*23+jbt) failed: {:?}",
        long_multi_cands.iter().take(3).collect::<Vec<_>>()
    );

    // R21: Japanese F9 fullwidth override must sync cursor_pos to UTF-8 byte length of updated preedit
    let _ = core.toggle_mode(2); // enter Japanese mode
    let _ = feed_and_get(&mut core, "ga");
    let _ = core.process_key_mapped(0xFFC6, 0); // F9 -> fullwidth Latin `ｇａ` (6 UTF-8 bytes)
    let (_, ja_snap) = core.snapshot_atomic();
    let ja_snap = ja_snap.expect("expected active Japanese composition after F9");
    assert_eq!(ja_snap.preedit, "ｇａ");
    assert_eq!(ja_snap.cursor_pos as usize, ja_snap.preedit.len());
    core.clear_composition_and_history();
    let _ = core.toggle_mode(2); // exit Japanese mode

    // Quanpin checks
    core.settings.input.input_mode = "quanpin".into();
    core.settings.input.super_jianpin = true;
    core.apply_runtime_options(Some(false));

    let qp_checks: &[(&str, &str)] = &[
        ("womingt", "我明天"),
        ("womingtianq", "我明天去"),
        ("jintianw", "今天我"),
        ("jintianws", "今天晚上"),
        ("nihaom", "你好吗"),
        ("woxiangq", "我想去"),
        ("wobush", "我不是"),
        ("shenmesh", "什么是"),
        ("zhongguor", "中国人"),
        ("wozaij", "我在家"),
        ("woyij", "我已经"),
        ("wm", "我们"),
        ("zgr", "中国人"),
        ("jtws", "今天晚上"),
        ("smsh", "什么时候"),
        ("bhys", "不好意思"),
        ("zhegeu", "这个"),
        ("qwerty", "qwerty"),
    ];

    println!("\n=== BUILTIN ENGINE: QUANPIN ===");
    for &(inp, expect) in qp_checks {
        let (pre, cands) = feed_and_get(&mut core, inp);
        let top: Vec<&str> = cands.iter().take(7).map(|s| s.as_str()).collect();
        println!("{inp:<12} ({expect:<10}) | pre={pre:<18} | {:?}", top);
        assert!(
            !cands.is_empty(),
            "Quanpin '{inp}' produced empty candidate box!"
        );
        assert!(
            cands.iter().take(7).any(|c| c == expect),
            "Quanpin '{inp}' expected '{expect}' in top-7, got {:?}",
            top
        );
    }
    let (_, jtws_cands) = feed_and_get(&mut core, "jtws");
    assert!(
        jtws_cands.iter().take(3).any(|c| c == "今天晚上"),
        "jtws should rank 今天晚上 in top-3: {jtws_cands:?}"
    );
    let (_, smsh_cands) = feed_and_get(&mut core, "smsh");
    assert_eq!(smsh_cands[0], "什么时候", "smsh should rank 什么时候 #1: {smsh_cands:?}");

    // Toggle punct (3) and full/half shape (5) during Name Mode (6) & Radical Mode (7)
    // must preserve the active special overlay session and typed input!
    core.clear_composition_and_history();
    core.toggle_mode(6);
    for ch in "li".chars() {
        let _ = core.process_key_mapped(ch as i32, 0);
    }
    let before_nm = core.snapshot().expect("snapshot in Name Mode");
    assert_eq!(before_nm.mode_badge, "名");
    assert_eq!(before_nm.raw_input, "li");
    let before_punct = before_nm.is_ascii_punct;
    let before_full = before_nm.is_full_shape;
    core.toggle_mode(3);
    core.toggle_mode(5);
    let after_nm = core.snapshot().expect("snapshot after toggle 3/5 in Name Mode");
    assert_eq!(after_nm.mode_badge, "名", "toggle_mode(3/5) must preserve Name Mode");
    assert_eq!(after_nm.raw_input, "li", "toggle_mode(3/5) must preserve Name Mode input");
    assert_ne!(after_nm.is_ascii_punct, before_punct);
    assert_ne!(after_nm.is_full_shape, before_full);
    core.toggle_mode(3);
    core.toggle_mode(5);
    core.toggle_mode(6);

    core.toggle_mode(7);
    for ch in "mu".chars() {
        let _ = core.process_key_mapped(ch as i32, 0);
    }
    core.toggle_mode(3);
    core.toggle_mode(5);
    let after_rad = core.snapshot().expect("snapshot after toggle 3/5 in Radical Mode");
    assert_eq!(after_rad.mode_badge, "拆", "toggle_mode(3/5) must preserve Radical Mode");
    assert_eq!(after_rad.raw_input, "mu", "toggle_mode(3/5) must preserve Radical Mode input (no spurious U prefix on menu toggle_mode(7))");
    core.toggle_mode(7);
    let _ = core.process_key_mapped(b'U' as i32, 1 << 0);
    for ch in "mu".chars() {
        let _ = core.process_key_mapped(ch as i32, 0);
    }
    let after_shift_u = core.snapshot().expect("snapshot after Shift+U Radical Mode");
    assert_eq!(after_shift_u.mode_badge, "拆");
    assert_eq!(after_shift_u.raw_input, "Umu", "Shift+U entry preserves U prefix");

    // Contextual post-input predictions allow BOTH natural phrases/words AND single chars using FULL preceding context
    // (while zero-input empty editor stays empty so mobile clients display strictly single-char starters!)
    let fresh_dir = std::env::temp_dir().join(format!("xy_pred_ctx_{}", uuid::Uuid::new_v4()));
    let mut fresh_core = XingYuCore::open(&fresh_dir).unwrap();
    // 1. Learned phrase bigram (`我` -> `明天`) survives naturally in post-input predictions
    fresh_core.builtin.record_external_commit("我", true, true);
    fresh_core.builtin.record_external_commit("明天", true, true);
    fresh_core.builtin.record_external_commit("我", true, true);
    let wo_preds = fresh_core
        .snapshot()
        .expect("idle snapshot after 我")
        .next_word_predictions;
    assert!(wo_preds.len() >= 8, "expected >=8 contextual predictions after 我, got {wo_preds:?}");
    assert!(
        wo_preds.iter().any(|p| p == "明天") && wo_preds.iter().any(|p| p == "的") && wo_preds.iter().any(|p| p == "们"),
        "post-input predictions after 我 should allow both learned/curated words & single chars: {wo_preds:?}"
    );
    // 2. Full-clause address context (`三区11号楼二` -> `楼`, `单元`, `号`, `层`, `会议室`, NOT just bare `二`)
    assert!(fresh_core.builtin.set_editor_context("三区11号楼二"));
    let addr_preds = fresh_core
        .snapshot()
        .expect("snapshot after 三区11号楼二")
        .next_word_predictions;
    assert!(
        addr_preds.iter().any(|p| p == "楼")
            && addr_preds.iter().any(|p| p == "单元")
            && addr_preds.iter().any(|p| p == "号")
            && addr_preds.iter().any(|p| p == "层")
            && addr_preds.iter().any(|p| p == "会议室"),
        "contextual predictions for `三区11号楼二` missed building words: {addr_preds:?}"
    );
    // 3. Lexicon 2-char phrase prefix completion (`人工` -> `智能`)
    assert!(fresh_core.builtin.set_editor_context("人工智能的发展，人工"));
    let ai_ctx_preds = fresh_core
        .snapshot()
        .expect("snapshot after 人工")
        .next_word_predictions;
    assert!(
        ai_ctx_preds.iter().any(|p| p == "智能"),
        "2-char lexicon prefix completion `人工` missed `智能`: {ai_ctx_preds:?}"
    );
    // 4. Sentence-ending punctuation clears context -> empty (so mobile shows zero-input single-char starters!)
    assert!(fresh_core.builtin.set_editor_context("好的。"));
    assert!(
        fresh_core
            .snapshot()
            .expect("snapshot after sentence end")
            .next_word_predictions
            .is_empty(),
        "sentence-ending punctuation must reset to zero-input state"
    );
    // L02: CJK Extension A (`㐀`, U+3400) single-char learned bigram must be accepted
    fresh_core.builtin.record_external_commit("我", true, true);
    fresh_core.builtin.record_external_commit("㐀", true, true);
    fresh_core.builtin.record_external_commit("我", true, true);
    let ext_a_preds = fresh_core
        .snapshot()
        .expect("idle snapshot after Ext-A bigram")
        .next_word_predictions;
    assert!(
        ext_a_preds.iter().any(|p| p == "㐀"),
        "L02 dropped CJK Extension A single-char prediction '㐀': {ext_a_preds:?}"
    );
    // L01: Traditional Chinese compound-context conversion (`所以`+`干脆` -> `乾脆`, `三區11號樓二` -> `單元`/`會議室`)
    fresh_core.toggle_mode(1); // enable TW Traditional
    fresh_core.builtin.record_external_commit("所以", true, true);
    fresh_core.builtin.record_external_commit("干脆", true, true);
    fresh_core.builtin.record_external_commit("所以", true, true);
    let tw_gan_preds = fresh_core
        .snapshot()
        .expect("TW idle snapshot after 所以")
        .next_word_predictions;
    assert!(
        tw_gan_preds.iter().any(|p| p == "乾脆") && !tw_gan_preds.iter().any(|p| p.contains('干')),
        "L01 failed compound-context TW phrase conversion (所以+干脆 -> 乾脆): {tw_gan_preds:?}"
    );
    assert!(fresh_core.builtin.set_editor_context("三區11號樓二"));
    let tw_addr_preds = fresh_core
        .snapshot()
        .expect("TW snapshot after 三區11號樓二")
        .next_word_predictions;
    assert!(
        tw_addr_preds.iter().any(|p| p == "單元") && tw_addr_preds.iter().any(|p| p == "會議室"),
        "TW contextual predictions for `三區11號樓二` missed `單元`/`會議室`: {tw_addr_preds:?}"
    );
    drop(fresh_core);
    let _ = std::fs::remove_dir_all(&fresh_dir);

    // Track A & C regression tests: mixed CN+EN, tech literals, V-Magic, Kaomoji, PUNC02 auto-commit, PII scrubber
    core.settings.input.input_mode = "shuangpin".into();
    core.settings.input.shuangpin_scheme = "xiaohe".into();
    core.settings.hotkeys.page_comma_period = false;
    core.apply_runtime_options(Some(false));

    for (inp, expect) in [
        ("Docker", "Docker"),
        ("RTX5080", "RTX5080"),
        ("zdDockerliujirivi", "在Docker里"),
        ("tnuiMacBookbcco", "调试MacBook报错"),
        ("mdletdMacheiPad", "买了台Mac和iPad"),
    ] {
        let (_, cands) = feed_and_get(&mut core, inp);
        assert!(
            cands.first().map(|s| s.contains(expect)).unwrap_or(false),
            "mixed/tech '{inp}' expected '{expect}', got {:?}",
            cands.iter().take(4).collect::<Vec<_>>()
        );
    }

    // PUNC02 smart punctuation auto-commit while composing
    core.clear_composition_and_history();
    for ch in "nihc".chars() {
        let _ = core.process_key_mapped(ch as i32, 0);
    }
    let (handled_comma, commit_comma) = core.process_key_mapped(b',' as i32, 0);
    assert!(handled_comma);
    assert_eq!(commit_comma.as_deref(), Some("你好，"));

    // F03: Common Chinese pinyin words (`you`, `name`, `mama`) must NOT be hijacked into URL passthrough on `.` or `-`
    core.settings.input.input_mode = "quanpin".into();
    core.apply_runtime_options(Some(false));
    core.clear_composition_and_history();
    for ch in "you".chars() {
        let _ = core.process_key_mapped(ch as i32, 0);
    }
    let (h_dot, c_dot) = core.process_key_mapped(b'.' as i32, 0);
    assert!(h_dot);
    assert_eq!(c_dot.as_deref(), Some("有。"), "F03: you. must auto-commit Chinese, not raw URL");

    core.clear_composition_and_history();
    for ch in "name".chars() {
        let _ = core.process_key_mapped(ch as i32, 0);
    }
    let (h_ndot, c_ndot) = core.process_key_mapped(b'.' as i32, 0);
    assert!(h_ndot);
    assert_eq!(c_ndot.as_deref(), Some("那么。"), "F03: name. must auto-commit Chinese, not raw URL");

    // F04: Mid-sentence lower-camel brands in Quanpin (`mailetaiMacheiPad`, `gengxiniPadbanben`)
    let (_, qp_mac) = feed_and_get(&mut core, "mailetaiMacheiPad");
    assert_eq!(
        qp_mac.first().map(|s| s.as_str()),
        Some("买了台Mac和iPad"),
        "F04 Quanpin lower-camel brand failed: {qp_mac:?}"
    );
    let (_, qp_ipad) = feed_and_get(&mut core, "gengxiniPadbanben");
    assert_eq!(
        qp_ipad.first().map(|s| s.as_str()),
        Some("更新iPad版本"),
        "F04 Quanpin gengxiniPadbanben failed: {qp_ipad:?}"
    );

    // F05 + R02: Mixed CN+EN containing tech tokens (`woysC++xpddma`, `uiyskkjpjmControl+c`) must NOT
    // trigger `is_raw_passthrough` or swallow `.` / `1`!
    core.settings.input.input_mode = "shuangpin".into();
    core.settings.input.shuangpin_scheme = "xiaohe".into();
    core.apply_runtime_options(Some(false));
    let (_, cpp_mix) = feed_and_get(&mut core, "woysC++xpddma");
    assert_eq!(
        cpp_mix.first().map(|s| s.as_str()),
        Some("我用C++写代码"),
        "F05 mixed C++ short-circuited to raw_url: {cpp_mix:?}"
    );
    assert!(
        !core.snapshot().unwrap().is_raw_passthrough,
        "R02: woysC++xpddma must NOT set is_raw_passthrough=true"
    );
    let (h_cpp_dot, c_cpp_dot) = core.process_key_mapped(b'.' as i32, 0);
    assert!(h_cpp_dot);
    assert_eq!(c_cpp_dot.as_deref(), Some("我用C++写代码。"), "R02: . after mixed C++ must auto-commit Chinese+。");

    let (_, ctrl_mix) = feed_and_get(&mut core, "uiyskkjpjmControl+c");
    assert_eq!(
        ctrl_mix.first().map(|s| s.as_str()),
        Some("使用快捷键Control+c"),
        "F05 mixed Control+c failed: {ctrl_mix:?}"
    );
    assert!(
        !core.snapshot().unwrap().is_raw_passthrough,
        "R02: uiyskkjpjmControl+c must NOT set is_raw_passthrough=true"
    );
    let (h_ctrl_1, c_ctrl_1) = core.process_key_mapped(b'1' as i32, 0);
    assert!(h_ctrl_1);
    assert_eq!(c_ctrl_1.as_deref(), Some("使用快捷键Control+c"), "R02: digit 1 must select candidate #1");

    // R01: Mobile editor_context must clear immediately in ephemeral/password fields
    core.clear_composition_and_history();
    let _ = core.builtin.set_editor_context("三区11号楼二");
    assert!(!core.snapshot().unwrap().next_word_predictions.is_empty());
    core.set_ephemeral_no_learn(true);
    assert!(
        core.snapshot().unwrap().next_word_predictions.is_empty(),
        "R01: ephemeral/password field must NEVER leak editor_context predictions"
    );
    core.set_ephemeral_no_learn(false);

    // R05: Kaomoji ASCII pinyin/keyword filtering works (`kaixin`, `shrug`)
    core.clear_composition_and_history();
    core.toggle_mode(9);
    for ch in "kaixin".chars() {
        let _ = core.process_key_mapped(ch as i32, 0);
    }
    let kao_kx = core.snapshot().unwrap();
    assert!(!kao_kx.candidates.is_empty(), "R05: Kaomoji ASCII filter 'kaixin' returned empty");
    core.toggle_mode(9);

    // V-Magic mode (Quanpin idle `v` -> RMB / math / date)
    core.settings.input.input_mode = "quanpin".into();
    core.apply_runtime_options(Some(false));
    core.clear_composition_and_history();
    let (_, vcands) = feed_and_get(&mut core, "v123");
    assert!(
        vcands.iter().any(|c| c.contains("壹佰贰拾叁")),
        "V-Magic v123 missing RMB uppercase: {vcands:?}"
    );
    let (_, vmath) = feed_and_get(&mut core, "v2+3*4");
    assert!(
        vmath.iter().any(|c| c == "14"),
        "V-Magic v2+3*4 missing 14: {vmath:?}"
    );
    // Kaomoji mode via toggle_mode(9)
    core.clear_composition_and_history();
    core.toggle_mode(9);
    let kao_snap = core.snapshot().expect("snapshot in Kaomoji mode");
    assert_eq!(kao_snap.mode_badge, "颜");
    assert!(!kao_snap.candidates.is_empty());
    core.toggle_mode(9);

    // PII / secret scrubber before AI upload (F09: keys + 11-digit mobile + email)
    assert!(xingyu_core::ai_client::contains_sensitive_secret("sk-1234567890abcdef12345678"));
    assert!(xingyu_core::ai_client::contains_sensitive_secret("ghp_abcdefghijklmnopqrstuvwxyz123456"));
    assert!(xingyu_core::ai_client::contains_sensitive_secret("联系我 13812345678"));
    assert!(xingyu_core::ai_client::contains_sensitive_secret("mail user@example.com"));
    assert!(!xingyu_core::ai_client::contains_sensitive_secret("womingtianqubeijing"));
    assert!(!xingyu_core::ai_client::contains_sensitive_secret("RTX5080和2026年"));

    drop(core);
    let _ = std::fs::remove_dir_all(&dir);
}
