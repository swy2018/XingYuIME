import AppKit
import Carbon
import SwiftUI
import UniformTypeIdentifiers

private struct CustomPhraseRow: Identifiable, Equatable {
    let id = UUID()
    var abbr: String
    var rank: Int
    var text: String
    var enabled: Bool
}

struct MacSettingsView: View {
    let engine: XingYuEngine

    @State private var selectedTab: Int = 0
    // 1. Input settings (1:1 parity with Windows Studio)
    @State private var schemaId: String = "wanxiang_pro"
    @State private var inputMode: String = "quanpin"
    @State private var shuangpinScheme: String = "xiaohe"
    @State private var initialChinese: Bool = true
    @State private var asciiPunctDefault: Bool = false
    @State private var fullShapeDefault: Bool = false
    @State private var pageSize: Int = 9
    @State private var xiaoheAuxEnabled: Bool = true
    @State private var chaifenDefaultOn: Bool = false
    @State private var fullPinyinPreedit: Bool = true
    @State private var superJianpin: Bool = true
    @State private var lastInitial: Bool = true
    @State private var emojiEnabled: Bool = true
    @State private var learnFreq: Bool = true
    @State private var learnNewWord: Bool = true
    @State private var brandCaseAutocorrect: Bool = true
    @State private var smartPunct: Bool = true
    @State private var pairCompletion: Bool = false
    @State private var urlEmailCompletion: Bool = true
    @State private var partialCommitBrackets: Bool = true
    @State private var fuzzyEnabled: Bool = false
    @State private var fuzzyGroups: [String: Bool] = [:]

    // 2. Hotkey settings (1:1 parity with Windows Studio KeysPage)
    @State private var cnEnSwitch: String = "shift"
    @State private var shiftCommitAscii: Bool = true
    @State private var enterKeyBehavior: String = "commit_raw"
    @State private var secondThirdCandKey: String = "none"
    @State private var pageCommaPeriod: Bool = false
    @State private var pageMinusEqual: Bool = true
    @State private var pageBrackets: Bool = false
    @State private var pageMouseWheel: Bool = true
    @State private var customHotkeys: [String: String] = [
        "ai_trigger": "Tab",
        "toggle_tw": "Ctrl+Shift+F",
        "toggle_ja": "Ctrl+Shift+J",
        "accent_picker": "Ctrl+Shift+'",
        "toggle_name_mode": "Ctrl+Shift+R",
        "toggle_radical": "Shift+U",
        "kaomoji": "Ctrl+Shift+E",
        "toggle_chaifen": "Ctrl+C",
    ]
    @State private var recordingHotkeyKey: String? = nil
    @State private var hotkeyError: String = ""
    @State private var hotkeyMonitor: Any? = nil

    // 3. Appearance & Skins (fixes Dark Mode light-skin lockout + full layout controls)
    @State private var themeId: String = "porcelain_slate_light"
    @State private var darkThemeId: String = "porcelain_slate_dark"
    @State private var followSystemTheme: Bool = true
    @State private var orientation: String = "horizontal"
    @State private var fontSize: Double = 14.5
    @State private var candidateSpacing: Double = 12.0
    @State private var cornerRadius: Double = 10.0
    @State private var hoverToolbarEnabled: Bool = true
    @State private var hoverDelayMs: Double = 140
    @State private var showCommentBadges: Bool = false

    // 4. Dicts, Custom Phrases, Prefs & Personal Backup
    @State private var useExtendedDicts: Bool = true
    @State private var enabledExtraDicts: [String] = []
    @State private var extraDicts: [[String: Any]] = []
    @State private var dictBusyId: String? = nil
    @State private var dictStatus: String = ""
    @State private var customPhrases: [CustomPhraseRow] = []
    @State private var newPhraseAbbr: String = ""
    @State private var newPhraseText: String = ""
    @State private var newPhraseRank: Int = 1
    @State private var activePrefs: [[String: Any]] = []
    @State private var newPrefCode: String = ""
    @State private var newPrefWord: String = ""
    @State private var backupStatus: String = ""
    @State private var e2eeMode: String = "off"
    @State private var e2eePassphrase: String = ""
    @State private var e2eeFolderPath: String = ""
    @State private var e2eeWebdavUrl: String = ""
    @State private var e2eeWebdavUser: String = ""
    @State private var e2eeWebdavPass: String = ""
    @State private var savedWebdavOrigin: String = ""
    @State private var e2eeLanPeerUrl: String = ""
    @State private var e2eeAllowLanHttp: Bool = false
    @State private var e2eeAllowWebdavLanHttp: Bool = false
    @State private var syncSettings: Bool = true
    @State private var syncPrefs: Bool = true
    @State private var syncUserdb: Bool = true
    @State private var e2eeBusy: Bool = false
    @State private var e2eeStatus: String = ""
    @State private var evoStats: [String: Any] = [:]
    @State private var forgetWordInput: String = ""
    @State private var evoStatus: String = ""

    // 5. AI & Per-App Compatibility
    @State private var aiEnabled: Bool = false
    @State private var aiTimeoutMs: Double = 8000
    @State private var aiModelName: String = ""
    @State private var aiSendContext: Bool = false
    @State private var draftAiUrl: String = ""
    @State private var draftAiToken: String = ""
    @State private var lastNormalizedDraftToken: String = ""
    @State private var draftTokenBoundOrigin: String = ""
    @State private var committedAiUrl: String = ""
    @State private var committedAiToken: String = ""
    @State private var savedAiOrigin: String = ""
    @State private var aiSaveSeq: UInt64 = 0
    @State private var aiDraftEditGen: UInt64 = 0
    @State private var aiBusy: Bool = false
    @State private var aiHealthText: String = ""
    @State private var localAiStatus: [String: Any] = [:]
    @State private var localAiDeployingId: String? = nil
    @State private var localAiMutating: Bool = false
    @State private var localAiMirrorMode: String = "auto"
    @State private var localAiGpuMode: String = "auto"
    @State private var localAiNotice: String = ""
    @State private var localAiSample: String = "jintian de demo yijing fa gei tokyo team le otsukaresamadeshita"
    @State private var localAiTestText: String = ""
    @State private var localAiTestBusy: Bool = false
    @State private var localAiPollGen: UInt64 = 0
    @State private var perAppStateMemory: Bool = true
    @State private var englishDefaultApps: [String] = []
    @State private var newEnglishApp: String = ""

    // 6. State & Updater
    @State private var isLoading: Bool = false
    @State private var backupBusy: Bool = false
    @State private var resetStatus: String = ""
    // R5-06 + R6-07: Track the immediately preceding enqueued UI snapshot so rapid A->B->A toggles
    // diff against adjacent enqueued snapshots (and recalibrate from disk on save failure)!
    @State private var loadedSettingsBaseline: [String: Any] = [:]
    @State private var saveEnqueueGen: UInt64 = 0
    @State private var loadViewGen: UInt64 = 0
    @StateObject private var updater = MacUpdater()

    // MAC01: Dedicated background serial queue serializing ALL settings.json mutations without blocking UI.
    // R7-03 + R7-09: Queue-owned committed settings baseline (mutated ONLY on `settingsTxQueue`
    // immediately after every authoritative disk write or load!) so rapid toggles, failed revocations
    // with queued follow-ups, and URL A->B->A fail-then-retest NEVER diverge from actual disk state!
    private final class TxBaselineBox {
        var committed: [String: Any] = [:]
    }
    private static let txBaseline = TxBaselineBox()
    private static let settingsTxQueue = DispatchQueue(label: "com.xingyuime.macos.settings.tx", qos: .userInitiated)
    // R4-03: Separate network queue for slow E2EE network I/O so revoking consent on `settingsTxQueue` is never blocked!
    private static let e2eeNetQueue = DispatchQueue(label: "com.xingyuime.macos.e2ee.net", qos: .userInitiated)

    private let skins: [SkinPresetItem] = XingYuEngine.builtinSkins()
    private let shuangpinOptions: [(String, String)] = [
        ("xiaohe", "小鹤双拼"), ("ziranma", "自然码"), ("sogou", "搜狗双拼"), ("ms", "微软双拼"),
        ("abc", "智能 ABC"), ("ziguang", "紫光双拼"), ("pyjj", "拼音加加"), ("gb", "国标双拼"),
    ]
    private let fuzzySpecs: [(String, String)] = [
        ("z_zh", "z ↔ zh"), ("c_ch", "c ↔ ch"), ("s_sh", "s ↔ sh"),
        ("l_n", "l ↔ n"), ("f_h", "f ↔ h"), ("r_l", "r ↔ l"),
        ("an_ang", "an ↔ ang"), ("en_eng", "en ↔ eng"), ("in_ing", "in ↔ ing"),
        ("ian_iang", "ian ↔ iang"), ("uan_uang", "uan ↔ uang"),
    ]

    private let customizableHotkeySpecs: [(key: String, def: String, scope: String, title: String, desc: String)] = [
        ("ai_trigger", "Tab", "composing", "AI 混输改写", "组词中按需触发（需先在「AI 与应用」页启用）"),
        ("toggle_tw", "Ctrl+Shift+F", "global", "切换台湾正体中文", "不切系统输入法直出台湾正体字形"),
        ("toggle_ja", "Ctrl+Shift+J", "global", "切换完整日语模式", "组词时支持 F6–F10 假名与全半角转换"),
        ("accent_picker", "Ctrl+Shift+'", "global", "呼出欧洲变音字母选择器", "é / è / ç / ñ / ü 等变音字母"),
        ("toggle_name_mode", "Ctrl+Shift+R", "global", "智能人名模式", "百家姓+人名用字，全拼/双拼通用，选定自动记忆"),
        ("toggle_radical", "Shift+U", "idle_cn", "拆字与五笔画反查", "中文空闲时触发（默认 Shift+U，连打 USB/UI 自动直出英文）"),
        ("kaomoji", "Ctrl+Shift+E", "global", "颜文字与快捷表情选择器", "按需呼出颜文字面板，日常打字零干扰"),
        ("toggle_chaifen", "Ctrl+C", "composing", "组词中展开/收起拆字提示", "仅在中文组词中生效，平时不干扰复制"),
    ]

    private let sidebarItems: [(id: Int, title: String, icon: String)] = [
        (0, "输入方案", "keyboard"),
        (1, "快捷键", "command"),
        (2, "外观皮肤", "paintbrush"),
        (3, "词库与数据", "books.vertical"),
        (4, "AI 与应用", "sparkles"),
        (5, "语音听写", "waveform.circle"),
        (6, "更新与关于", "arrow.triangle.2.circlepath.circle"),
    ]

    var body: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    Text("星")
                        .font(.system(size: 13, weight: .bold))
                        .foregroundColor(.white)
                        .frame(width: 24, height: 24)
                        .background(Color.accentColor)
                        .cornerRadius(6)
                    VStack(alignment: .leading, spacing: 1) {
                        Text("星语输入法")
                            .font(.system(size: 13.5, weight: .semibold))
                        Text("偏好设置")
                            .font(.system(size: 10.5))
                            .foregroundColor(.secondary)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.top, 14)
                .padding(.bottom, 10)

                ForEach(sidebarItems, id: \.id) { item in
                    let active = selectedTab == item.id
                    Button {
                        selectedTab = item.id
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: item.icon)
                                .font(.system(size: 13, weight: .medium))
                                .frame(width: 18)
                            Text(item.title)
                                .font(.system(size: 13, weight: active ? .semibold : .regular))
                            Spacer()
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 7)
                        .foregroundColor(active ? .white : .primary)
                        .background(active ? Color.accentColor : Color.clear)
                        .cornerRadius(7)
                    }
                    .buttonStyle(.plain)
                    .padding(.horizontal, 8)
                }
                Spacer()
            }
            .frame(width: 168)
            .background(Color(nsColor: .controlBackgroundColor))

            Divider()

            Group {
                switch selectedTab {
                case 0: inputTab
                case 1: hotkeysTab.onDisappear { stopHotkeyRecording() }
                case 2: skinsTab
                case 3: dictsTab
                case 4: aiTab
                case 5: MacVoiceSettingsView(engine: engine)
                default: privacyTab
                }
            }
            .disabled(isLoading || backupBusy)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .onAppear { loadFromEngine() }
        .onDisappear { stopHotkeyRecording() }
        .onChange(of: selectedTab) { _ in stopHotkeyRecording() }
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.willCloseNotification)) { _ in
            stopHotkeyRecording()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didResignKeyNotification)) { _ in
            stopHotkeyRecording()
        }
        .onReceive(NotificationCenter.default.publisher(for: .xingYuSettingsWindowDidOpen)) { _ in
            if !backupBusy { loadFromEngine() }
        }
    }

    // MARK: - Tab 1: Input Scheme & Fuzzy Pinyin (PC Parity)

    private var inputTab: some View {
        Form {
            Section("拼音输入方案与初始状态") {
                Picker("输入模式", selection: $inputMode) {
                    Text("全拼模式").tag("quanpin")
                    Text("双拼模式").tag("shuangpin")
                }
                .pickerStyle(.segmented)
                .onChange(of: inputMode) { _ in persistSettings() }

                if inputMode == "shuangpin" {
                    Picker("双拼方案", selection: $shuangpinScheme) {
                        ForEach(shuangpinOptions, id: \.0) { id, label in
                            Text(label).tag(id)
                        }
                    }
                    .onChange(of: shuangpinScheme) { _ in persistSettings() }
                    Toggle("双拼预输入展开全拼提示 [wo'shi]", isOn: $fullPinyinPreedit)
                        .onChange(of: fullPinyinPreedit) { _ in persistSettings() }
                    if shuangpinScheme == "xiaohe" {
                        Toggle("启用小鹤双拼辅码筛选（大写或 / 触发）", isOn: $xiaoheAuxEnabled)
                            .onChange(of: xiaoheAuxEnabled) { _ in persistSettings() }
                    }
                } else {
                    Toggle("全拼超级简拼（如 rwkk → 让我看看）", isOn: $superJianpin)
                        .onChange(of: superJianpin) { _ in persistSettings() }
                }

                Picker("每页候选词个数", selection: $pageSize) {
                    Text("5 个").tag(5)
                    Text("7 个").tag(7)
                    Text("9 个（默认）").tag(9)
                }
                .pickerStyle(.segmented)
                .onChange(of: pageSize) { _ in persistSettings() }

                Picker("默认语言方案", selection: $schemaId) {
                    Text("简体中文（默认）").tag("wanxiang_pro")
                    Text("台湾正体中文").tag("wanxiang_pro_tw")
                    Text("完整日语输入法").tag("jaroomaji")
                }
                .onChange(of: schemaId) { _ in persistSettings() }

                Toggle("启动时默认中文状态", isOn: $initialChinese)
                    .onChange(of: initialChinese) { _ in persistSettings() }
                Toggle("默认使用英文半角标点", isOn: $asciiPunctDefault)
                    .onChange(of: asciiPunctDefault) { _ in persistSettings() }
                Toggle("默认全角字符", isOn: $fullShapeDefault)
                    .onChange(of: fullShapeDefault) { _ in persistSettings() }
            }

            Section("智能输入、词频学习与标点") {
                Toggle("末字首字母匹配（如 bir → 比如）", isOn: $lastInitial)
                    .onChange(of: lastInitial) { _ in persistSettings() }
                Toggle("默认展开小鹤拆字提示（平时可按 Ctrl+C 临时开关）", isOn: $chaifenDefaultOn)
                    .onChange(of: chaifenDefaultOn) { _ in persistSettings() }
                Toggle("自动记忆个人词频", isOn: $learnFreq)
                    .onChange(of: learnFreq) { _ in persistSettings() }
                Toggle("自动学习新词与二元联想", isOn: $learnNewWord)
                    .onChange(of: learnNewWord) { _ in persistSettings() }
                Toggle("品牌与专业词大小写规范（如 iPhone / GitHub）", isOn: $brandCaseAutocorrect)
                    .onChange(of: brandCaseAutocorrect) { _ in persistSettings() }
                Toggle("展示 Emoji 候选", isOn: $emojiEnabled)
                    .onChange(of: emojiEnabled) { _ in persistSettings() }
                Toggle("数字后智能半角标点（如 3.14 / 12:30）", isOn: $smartPunct)
                    .onChange(of: smartPunct) { _ in persistSettings() }
                Toggle("中文括号/引号成对自动补全", isOn: $pairCompletion)
                    .onChange(of: pairCompletion) { _ in persistSettings() }
                Toggle("网址与邮箱续打识别（www. / https:// / @）", isOn: $urlEmailCompletion)
                    .onChange(of: urlEmailCompletion) { _ in persistSettings() }
            }

            Section("模糊音容错（11 组独立勾选）") {
                Toggle("启用模糊音总开关", isOn: $fuzzyEnabled)
                    .onChange(of: fuzzyEnabled) { _ in persistSettings() }
                if fuzzyEnabled {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 120), spacing: 8)], alignment: .leading, spacing: 6) {
                        ForEach(fuzzySpecs, id: \.0) { key, label in
                            Toggle(label, isOn: Binding(
                                get: { fuzzyGroups[key] ?? false },
                                set: { val in
                                    fuzzyGroups[key] = val
                                    persistSettings()
                                }
                            ))
                            .toggleStyle(.checkbox)
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        }
        .formStyle(.grouped)
    }

    // MARK: - Tab 2: Hotkeys (PC KeysPage Parity)

    private var hotkeysTab: some View {
        Form {
            Section("中英文切换与回车行为") {
                Picker("中英文切换键", selection: $cnEnSwitch) {
                    Text("Shift（默认）").tag("shift")
                    Text("仅左 Shift").tag("lshift")
                    Text("仅右 Shift").tag("rshift")
                    Text("Control 轻触").tag("ctrl")
                    Text("无（仅系统切换）").tag("none")
                }
                .onChange(of: cnEnSwitch) { _ in persistSettings() }

                Toggle("按 Shift 切英文时自动将已输入编码上屏", isOn: $shiftCommitAscii)
                    .onChange(of: shiftCommitAscii) { _ in persistSettings() }

                Picker("输入编码时按 Enter 回车键", selection: $enterKeyBehavior) {
                    Text("直接上屏英文编码（默认）").tag("commit_raw")
                    Text("上屏第一候选词").tag("commit_first")
                    Text("清空当前编码").tag("clear")
                }
                .onChange(of: enterKeyBehavior) { _ in persistSettings() }
            }

            Section("翻页、以词定字与二三候选") {
                Toggle("逗号 / 句号（, .）翻页", isOn: $pageCommaPeriod)
                    .onChange(of: pageCommaPeriod) { _ in persistSettings() }
                Toggle("减号 / 等号（- =）翻页", isOn: $pageMinusEqual)
                    .onChange(of: pageMinusEqual) { _ in persistSettings() }
                Toggle("方括号（[ ]）以词定字（取首字 / 尾字）", isOn: $partialCommitBrackets)
                    .onChange(of: partialCommitBrackets) { _ in persistSettings() }
                Toggle("方括号（[ ]）翻页（需关闭上方「以词定字」）", isOn: $pageBrackets)
                    .disabled(partialCommitBrackets)
                    .onChange(of: pageBrackets) { _ in persistSettings() }
                Toggle("候选窗鼠标滚轮翻页", isOn: $pageMouseWheel)
                    .onChange(of: pageMouseWheel) { _ in persistSettings() }

                Picker("第二、三候选词快捷键", selection: $secondThirdCandKey) {
                    Text("无（仅数字键 1–9）").tag("none")
                    Text("分号 ; 选第 2 候选 · 单引号 ' 选第 3 候选").tag("semicolon_quote")
                }
                .onChange(of: secondThirdCandKey) { _ in persistSettings() }
            }

            Section {
                if !hotkeyError.isEmpty {
                    Text(hotkeyError)
                        .font(.callout)
                        .foregroundColor(.red)
                }
                ForEach(customizableHotkeySpecs, id: \.key) { spec in
                    customizableShortcutRow(spec: spec)
                }
                HStack {
                    Text("v + 数字/算式（全拼空闲时）：V 模式万能输入（人民币大写、算式求值、日期、罗马数字）")
                        .font(.caption)
                        .foregroundColor(.secondary)
                    Spacer()
                    Button("恢复默认快捷键") {
                        stopHotkeyRecording()
                        if let voiceMap = engine.settingsDict()["voice"] as? [String: Any] {
                            let vbCanon = MacVoiceHotkeyMapper.canonicalSpec((voiceMap["base_hotkey"] as? String) ?? "Ctrl+Alt+S", scope: .global)
                            let vaCanon = MacVoiceHotkeyMapper.canonicalSpec((voiceMap["ai_hotkey"] as? String) ?? "Ctrl+Alt+V", scope: .global)
                            for spec in customizableHotkeySpecs {
                                guard let defCanon = MacVoiceHotkeyMapper.canonicalSpec(spec.def, scope: .from(spec.scope)) else { continue }
                                if let vb = vbCanon, vb == defCanon {
                                    hotkeyError = "无法恢复默认：\(spec.def)（\(spec.title)）与「基础单语语音听写」冲突"
                                    return
                                }
                                if let va = vaCanon, va == defCanon {
                                    hotkeyError = "无法恢复默认：\(spec.def)（\(spec.title)）与「AI 多语混输语音听写」冲突"
                                    return
                                }
                            }
                        }
                        for spec in customizableHotkeySpecs {
                            customHotkeys[spec.key] = spec.def
                        }
                        hotkeyError = ""
                        persistSettings()
                    }
                    .controlSize(.small)
                }
            } header: {
                Text("自定义功能快捷键（点击按钮后按新组合键；Backspace 清空禁用，Esc 取消）")
            }
        }
        .formStyle(.grouped)
    }

    private func customizableShortcutRow(spec: (key: String, def: String, scope: String, title: String, desc: String)) -> some View {
        let isRec = (recordingHotkeyKey == spec.key)
        let current = (customHotkeys[spec.key] ?? spec.def).trimmingCharacters(in: .whitespacesAndNewlines)
        return HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(spec.title).font(.system(size: 13, weight: .medium))
                Text(spec.desc).font(.caption).foregroundColor(.secondary)
            }
            Spacer()
            Button {
                if isRec {
                    stopHotkeyRecording()
                } else {
                    startHotkeyRecording(for: spec)
                }
            } label: {
                Text(isRec ? "请按键…" : (current.isEmpty ? "已禁用" : current))
                    .font(.system(size: 12, weight: .semibold, design: .monospaced))
                    .frame(minWidth: 112)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(isRec ? Color.accentColor : Color.accentColor.opacity(0.12))
                    .foregroundColor(isRec ? .white : .primary)
                    .cornerRadius(6)
            }
            .buttonStyle(.plain)

            if !current.isEmpty && !isRec {
                Button {
                    customHotkeys[spec.key] = ""
                    hotkeyError = ""
                    persistSettings()
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundColor(.secondary)
                }
                .buttonStyle(.plain)
                .help("清空并禁用此快捷键")
            }
        }
    }

    private func stopHotkeyRecording() {
        if let mon = hotkeyMonitor {
            NSEvent.removeMonitor(mon)
            hotkeyMonitor = nil
        }
        recordingHotkeyKey = nil
    }

    private static func mapMacKeyCodeToToken(_ keyCode: Int) -> String? {
        switch keyCode {
        case kVK_Tab: return "Tab"
        case kVK_Space: return "Space"
        case kVK_F1: return "F1"; case kVK_F2: return "F2"; case kVK_F3: return "F3"
        case kVK_F4: return "F4"; case kVK_F5: return "F5"; case kVK_F6: return "F6"
        case kVK_F7: return "F7"; case kVK_F8: return "F8"; case kVK_F9: return "F9"
        case kVK_F10: return "F10"; case kVK_F11: return "F11"; case kVK_F12: return "F12"
        case kVK_ANSI_A: return "A"; case kVK_ANSI_B: return "B"; case kVK_ANSI_C: return "C"
        case kVK_ANSI_D: return "D"; case kVK_ANSI_E: return "E"; case kVK_ANSI_F: return "F"
        case kVK_ANSI_G: return "G"; case kVK_ANSI_H: return "H"; case kVK_ANSI_I: return "I"
        case kVK_ANSI_J: return "J"; case kVK_ANSI_K: return "K"; case kVK_ANSI_L: return "L"
        case kVK_ANSI_M: return "M"; case kVK_ANSI_N: return "N"; case kVK_ANSI_O: return "O"
        case kVK_ANSI_P: return "P"; case kVK_ANSI_Q: return "Q"; case kVK_ANSI_R: return "R"
        case kVK_ANSI_S: return "S"; case kVK_ANSI_T: return "T"; case kVK_ANSI_U: return "U"
        case kVK_ANSI_V: return "V"; case kVK_ANSI_W: return "W"; case kVK_ANSI_X: return "X"
        case kVK_ANSI_Y: return "Y"; case kVK_ANSI_Z: return "Z"
        case kVK_ANSI_0: return "0"; case kVK_ANSI_1: return "1"; case kVK_ANSI_2: return "2"
        case kVK_ANSI_3: return "3"; case kVK_ANSI_4: return "4"; case kVK_ANSI_5: return "5"
        case kVK_ANSI_6: return "6"; case kVK_ANSI_7: return "7"; case kVK_ANSI_8: return "8"
        case kVK_ANSI_9: return "9"
        case kVK_ANSI_Quote: return "'"; case kVK_ANSI_Semicolon: return ";"
        case kVK_ANSI_Comma: return ","; case kVK_ANSI_Period: return "."
        case kVK_ANSI_Slash: return "/"; case kVK_ANSI_Minus: return "-"
        case kVK_ANSI_Equal: return "="; case kVK_ANSI_LeftBracket: return "["
        case kVK_ANSI_RightBracket: return "]"; case kVK_ANSI_Backslash: return "\\"
        case kVK_ANSI_Grave: return "`"
        default: return nil
        }
    }

    private func startHotkeyRecording(for spec: (key: String, def: String, scope: String, title: String, desc: String)) {
        stopHotkeyRecording()
        hotkeyError = ""
        recordingHotkeyKey = spec.key
        hotkeyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            let kc = Int(event.keyCode)
            let ctrl = flags.contains(.control)
            let shift = flags.contains(.shift)
            let alt = flags.contains(.option)
            let cmd = flags.contains(.command)

            if kc == kVK_Escape && !ctrl && !shift && !alt && !cmd {
                stopHotkeyRecording()
                return nil
            }
            if (kc == kVK_Delete || kc == kVK_ForwardDelete) && !ctrl && !shift && !alt && !cmd {
                customHotkeys[spec.key] = ""
                hotkeyError = ""
                stopHotkeyRecording()
                persistSettings()
                return nil
            }
            if cmd {
                hotkeyError = "不支持 Command (⌘) 作为输入法快捷键，请使用 Control / Option / Shift 组合"
                return nil
            }
            guard let tok = Self.mapMacKeyCodeToToken(kc) else {
                hotkeyError = "暂不支持该按键，请使用字母、数字、常用符号、Tab、Space 或 F1–F12"
                return nil
            }
            let isFn = tok.hasPrefix("F") && tok.count >= 2 && Int(tok.dropFirst()) != nil
            let isAlpha = tok.count == 1 && tok.first!.isLetter
            let hasCA = ctrl || alt
            if alt && !ctrl && !shift && (tok == "Tab" || tok == "F4") {
                hotkeyError = "不可占用系统保留快捷键（Option+Tab / Option+F4）"
                return nil
            }
            if spec.scope == "global" && !hasCA && !isFn {
                hotkeyError = "全局快捷键需包含 Control / Option 组合键，或使用 F1–F12"
                return nil
            }
            if spec.scope == "composing" && !hasCA && !isFn && tok != "Tab" {
                hotkeyError = "组词快捷键支持 Tab、F1–F12 或包含 Control / Option 的组合键"
                return nil
            }
            if spec.scope == "idle_cn" && !hasCA && !isFn && !(shift && !ctrl && !alt && isAlpha) {
                hotkeyError = "反查快捷键支持 Shift+字母、F1–F12 或包含 Control / Option 的组合键"
                return nil
            }
            var parts: [String] = []
            if ctrl { parts.append("Ctrl") }
            if alt { parts.append("Alt") }
            if shift { parts.append("Shift") }
            parts.append(tok)
            let formatted = parts.joined(separator: "+")
            let formattedCanon = MacVoiceHotkeyMapper.canonicalSpec(formatted, scope: .from(spec.scope))

            if let fc = formattedCanon,
               let dup = customizableHotkeySpecs.first(where: {
                   $0.key != spec.key &&
                   MacVoiceHotkeyMapper.canonicalSpec(customHotkeys[$0.key] ?? $0.def, scope: .from($0.scope)) == fc
               }) {
                hotkeyError = "快捷键 \(formatted) 与「\(dup.title)」冲突，请换一个组合键"
                return nil
            }
            if let fc = formattedCanon,
               let voiceMap = engine.settingsDict()["voice"] as? [String: Any] {
                let vbCanon = MacVoiceHotkeyMapper.canonicalSpec((voiceMap["base_hotkey"] as? String) ?? "Ctrl+Alt+S", scope: .global)
                let vaCanon = MacVoiceHotkeyMapper.canonicalSpec((voiceMap["ai_hotkey"] as? String) ?? "Ctrl+Alt+V", scope: .global)
                if vbCanon == fc {
                    hotkeyError = "快捷键 \(formatted) 与「基础单语语音听写」冲突，请换一个组合键"
                    return nil
                }
                if vaCanon == fc {
                    hotkeyError = "快捷键 \(formatted) 与「AI 多语混输语音听写」冲突，请换一个组合键"
                    return nil
                }
            }
            customHotkeys[spec.key] = formatted
            hotkeyError = ""
            stopHotkeyRecording()
            persistSettings()
            return nil
        }
    }

    // MARK: - Tab 3: Appearance & 13 Skins (Fixes Dark Mode Light-Skin Lockout!)

    private var skinsTab: some View {
        let darkSkins = skins.filter { HexColor.luminance(of: $0.panelBg) < 0.45 }
        return ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                GroupBox("主题模式与布局（与 Windows 设置中心一致）") {
                    VStack(alignment: .leading, spacing: 10) {
                        Toggle("跟随 macOS 系统浅色 / 深色自动切换皮肤", isOn: $followSystemTheme)
                            .onChange(of: followSystemTheme) { _ in persistSettings() }
                        if followSystemTheme {
                            Picker("系统深色模式时使用的皮肤", selection: $darkThemeId) {
                                ForEach(darkSkins) { s in
                                    Text(s.name).tag(s.id)
                                }
                            }
                            .onChange(of: darkThemeId) { _ in persistSettings() }
                        }
                        HStack(spacing: 16) {
                            Picker("候选栏排列", selection: $orientation) {
                                Text("横排").tag("horizontal")
                                Text("竖排").tag("vertical")
                            }
                            .pickerStyle(.segmented)
                            .frame(maxWidth: 200)
                            .onChange(of: orientation) { _ in persistSettings() }

                            Spacer()
                            Toggle("悬停微操作条", isOn: $hoverToolbarEnabled)
                                .onChange(of: hoverToolbarEnabled) { _ in persistSettings() }
                            Toggle("显示注释角标", isOn: $showCommentBadges)
                                .onChange(of: showCommentBadges) { _ in persistSettings() }
                        }
                        HStack(spacing: 16) {
                            HStack {
                                Text("字号 \(String(format: "%.1f", fontSize))pt").frame(width: 82, alignment: .leading)
                                Slider(value: $fontSize, in: 11...24, step: 0.5)
                                    .onChange(of: fontSize) { _ in persistSettings() }
                            }
                            HStack {
                                Text("间距 \(Int(candidateSpacing))px").frame(width: 68, alignment: .leading)
                                Slider(value: $candidateSpacing, in: 4...24, step: 1)
                                    .onChange(of: candidateSpacing) { _ in persistSettings() }
                            }
                            HStack {
                                Text("圆角 \(Int(cornerRadius))px").frame(width: 68, alignment: .leading)
                                Slider(value: $cornerRadius, in: 0...18, step: 1)
                                    .onChange(of: cornerRadius) { _ in persistSettings() }
                            }
                        }
                        if hoverToolbarEnabled {
                            HStack {
                                Text("悬停弹出延迟 \(Int(hoverDelayMs))ms").frame(width: 148, alignment: .leading)
                                Slider(value: $hoverDelayMs, in: 0...400, step: 20)
                                    .onChange(of: hoverDelayMs) { _ in persistSettings() }
                            }
                        }
                    }
                    .padding(8)
                }

                Text(followSystemTheme
                     ? "13 套全端统一皮肤（提示：当前已开启深色自动跟随，点击浅色皮肤将自动关闭跟随以便立即生效）"
                     : "13 套全端统一皮肤")
                    .font(.headline)

                LazyVGrid(columns: [GridItem(.adaptive(minimum: 220), spacing: 12)], spacing: 12) {
                    ForEach(skins) { skin in
                        let isLightSkin = HexColor.luminance(of: skin.panelBg) >= 0.45
                        let active = followSystemTheme && AppDelegate.isSystemDarkMode()
                            ? (skin.id == darkThemeId)
                            : (skin.id == themeId)
                        Button {
                            if isLightSkin {
                                themeId = skin.id
                                // P0-3: If user explicitly picks a light skin while macOS is in Dark Mode,
                                // disable follow_system_theme so the chosen light skin takes effect immediately!
                                if followSystemTheme && AppDelegate.isSystemDarkMode() {
                                    followSystemTheme = false
                                }
                            } else {
                                // Codex B13: When following system dark mode, preserve daytime `themeId`!
                                if followSystemTheme && AppDelegate.isSystemDarkMode() {
                                    darkThemeId = skin.id
                                } else {
                                    themeId = skin.id
                                    darkThemeId = skin.id
                                }
                            }
                            persistSettings()
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 3) {
                                    Text(active ? "✓ \(skin.name)" : skin.name)
                                        .font(.system(size: 14, weight: .semibold))
                                        .foregroundColor(HexColor.swiftUI(skin.textColor))
                                    Text(skin.tagline)
                                        .font(.system(size: 11.5))
                                        .foregroundColor(HexColor.swiftUI(skin.textColor, opacityMultiplier: 0.72))
                                }
                                Spacer()
                                Text("1.星语")
                                    .font(.system(size: 12, weight: .medium))
                                    .foregroundColor(HexColor.swiftUI(skin.hiliteText))
                                    .padding(.horizontal, 8)
                                    .padding(.vertical, 4)
                                    .background(HexColor.swiftUI(skin.hiliteBg))
                                    .cornerRadius(6)
                            }
                            .padding(12)
                            .background(HexColor.swiftUI(skin.panelBg))
                            .overlay(
                                RoundedRectangle(cornerRadius: 10)
                                    .stroke(HexColor.swiftUI(active ? skin.accentColor : skin.panelBorder), lineWidth: active ? 2 : 1)
                            )
                            .cornerRadius(10)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .padding(6)
        }
    }

    // MARK: - Tab 4: Dicts, Custom Phrases, Prefs & Personal Backup (PC DictPage Parity)

    private var dictsTab: some View {
        let customItems = extraDicts.filter { ($0["is_custom"] as? Bool) == true || ($0["source"] as? String) == "custom" }
        let wanxiangItems = extraDicts.filter { ($0["source"] as? String ?? "wanxiang") == "wanxiang" }
        let zhwikiItems = extraDicts.filter { ($0["source"] as? String) == "zhwiki" }
        let thuoclItems = extraDicts.filter { ($0["source"] as? String) == "thuocl" }

        return Form {
            Section("跨端零账号端到端加密同步（E2EE · 手动双向同步 · 文件夹 / WebDAV / 局域网）") {
                Picker("同步方式", selection: $e2eeMode) {
                    Text("关闭").tag("off")
                    Text("同步文件夹 (iCloud / OneDrive)").tag("folder")
                    Text("WebDAV (坚果云 / NAS)").tag("webdav")
                    Text("局域网直连").tag("lan")
                }
                .pickerStyle(.segmented)
                .disabled(e2eeBusy || backupBusy || isLoading)
                .onChange(of: e2eeMode) { _ in persistSettings() }

                if e2eeMode != "off" {
                    SecureField("端到端加密口令（各设备填写相同口令，仅存本机）", text: $e2eePassphrase)
                    if e2eeMode == "folder" {
                        HStack(spacing: 8) {
                            TextField("iCloud Drive / OneDrive 本地同步文件夹路径", text: $e2eeFolderPath)
                            Button("选择文件夹") {
                                let panel = NSOpenPanel()
                                panel.canChooseDirectories = true
                                panel.canChooseFiles = false
                                panel.canCreateDirectories = true
                                if panel.runModal() == .OK, let u = panel.url {
                                    e2eeFolderPath = u.path
                                    persistSettings()
                                }
                            }
                        }
                    } else if e2eeMode == "webdav" {
                        TextField("WebDAV 目录地址（如 https://dav.jianguoyun.com/dav/XingYu）", text: $e2eeWebdavUrl)
                            .onChange(of: e2eeWebdavUrl) { newVal in
                                guard !isLoading else { return }
                                XingYuEngine.bumpE2eeAuthRev()
                                let nextOrigin = Self.endpointOrigin(newVal)
                                // R3-01: Clear credentials when URL becomes empty/invalid OR origin changes!
                                if (nextOrigin.isEmpty || (!savedWebdavOrigin.isEmpty && nextOrigin != savedWebdavOrigin))
                                    && (!e2eeWebdavPass.isEmpty || !e2eeWebdavUser.isEmpty) {
                                    e2eeWebdavPass = ""
                                    e2eeWebdavUser = ""
                                    e2eeStatus = nextOrigin.isEmpty
                                        ? "⚠️ WebDAV 地址已清空，已自动清除旧账号密码以防误绑定新站点"
                                        : "⚠️ WebDAV 站点已变更，已自动清空旧密码以防凭证泄露，请重新输入新站点凭据"
                                }
                                savedWebdavOrigin = nextOrigin
                            }
                        HStack(spacing: 8) {
                            TextField("WebDAV 用户名", text: $e2eeWebdavUser)
                            SecureField("应用专用密码（含凭据时强制 HTTPS）", text: $e2eeWebdavPass)
                        }
                        Toggle("允许私网匿名 HTTP WebDAV（带账号密码时仍强制 HTTPS）", isOn: $e2eeAllowWebdavLanHttp)
                            .onChange(of: e2eeAllowWebdavLanHttp) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    } else if e2eeMode == "lan" {
                        TextField("局域网对端中继地址（如 http://192.168.1.10:37890）", text: $e2eeLanPeerUrl)
                        Toggle("允许局域网 HTTP 密文传输", isOn: $e2eeAllowLanHttp)
                            .onChange(of: e2eeAllowLanHttp) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    }
                    Toggle("同步输入方案与外观设置（自动剔除 AI 密钥）", isOn: $syncSettings)
                        .onChange(of: syncSettings) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    Toggle("同步置顶 / 删词偏好与自定义短语", isOn: $syncPrefs)
                        .onChange(of: syncPrefs) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    Toggle("同步学习词频、二元记忆与自进化词库", isOn: $syncUserdb)
                        .onChange(of: syncUserdb) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    HStack(spacing: 10) {
                        Button(e2eeBusy ? "加密同步中…" : "保存并立即 E2EE 手动同步") {
                            runMacE2eeSync()
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(e2eeBusy || backupBusy || isLoading)
                        if e2eeMode == "webdav" {
                            Button("检测连通性") {
                                testMacE2eeWebdav()
                            }
                            .disabled(e2eeBusy || backupBusy || isLoading)
                        }
                    }
                    if !e2eeStatus.isEmpty {
                        Text(e2eeStatus).font(.footnote).foregroundColor(.secondary)
                    }
                }
                Text("默认关闭；首次开启时三类默认勾选且均可独立开关。点击按钮手动触发 Argon2id + AES-256-GCM 本地加密双向同步，无需注册账号，AI 密钥与同步凭据绝不离开本机。")
                    .font(.caption)
                    .foregroundColor(.secondary)
            }

            Section("跨设备个人数据手动备份与导入（PC / Mac / Android / iOS 通用）") {
                HStack(spacing: 10) {
                    Button("导出个人备份 (.json)") { exportPersonalBackup() }
                        .buttonStyle(.borderedProminent)
                        .disabled(backupBusy)
                    Button("导入个人备份 (.json)") { importPersonalBackup(replaceSettings: true) }
                        .disabled(backupBusy)
                    Button("导入 ~/Library/Rime 旧词频") { importLegacyMacRime() }
                        .disabled(backupBusy)
                    Spacer()
                    Button("在 Finder 中打开数据目录") {
                        NSWorkspace.shared.open(XingYuSharedStorage.hostPrimaryDirectory())
                    }
                }
                if !backupStatus.isEmpty {
                    Text(backupStatus)
                        .font(.footnote)
                        .foregroundColor(.secondary)
                }
                Text("导出文件包含您的输入设置、自定义短语、置顶/删词偏好、个人词频与二元联想（纯本地文件，无需登录账号）。")
                    .font(.caption)
                    .foregroundColor(.secondary)
            }

            Section("自定义短语（支持 $year / $month / $day / $hour / $minute / $weekday）") {
                HStack(spacing: 8) {
                    TextField("触发码（如 rq）", text: $newPhraseAbbr)
                        .frame(width: 110)
                    TextField("短语内容（如 $year-$month-$day）", text: $newPhraseText)
                    Stepper("位次 \(newPhraseRank)", value: $newPhraseRank, in: 1...9)
                        .frame(width: 110)
                    Button("添加") {
                        let a = newPhraseAbbr.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                        let t = newPhraseText.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !a.isEmpty, !t.isEmpty else { return }
                        customPhrases.removeAll { $0.abbr == a && $0.text == t }
                        customPhrases.insert(CustomPhraseRow(abbr: a, rank: newPhraseRank, text: t, enabled: true), at: 0)
                        newPhraseAbbr = ""
                        newPhraseText = ""
                        persistSettingsAsync(overrideAi: nil, writeCustomPhrases: true, completion: nil)
                    }
                }
                if customPhrases.isEmpty {
                    Text("尚未添加自定义短语。").font(.caption).foregroundColor(.secondary)
                } else {
                    ForEach(customPhrases) { row in
                        HStack {
                            Text(row.abbr)
                                .font(.system(size: 12, weight: .semibold, design: .monospaced))
                                .frame(width: 80, alignment: .leading)
                            Text(row.text).lineLimit(1)
                            Spacer()
                            Text("#\(row.rank)").font(.caption).foregroundColor(.secondary)
                            Button("删除") {
                                customPhrases.removeAll { $0.id == row.id }
                                persistSettingsAsync(overrideAi: nil, writeCustomPhrases: true, completion: nil)
                            }
                            .buttonStyle(.borderless)
                            .foregroundColor(.red)
                        }
                    }
                }
            }

            Section("候选词置顶与删词偏好（已保存 \(activePrefs.count) 条）") {
                HStack(spacing: 8) {
                    TextField("编码（如 nihao）", text: $newPrefCode).frame(width: 120)
                    TextField("词条（如 你好）", text: $newPrefWord)
                    Button("固定首位") { applyManualPref(action: "pin") }
                    Button("屏蔽删词") { applyManualPref(action: "delete") }
                }
                if activePrefs.isEmpty {
                    Text("暂无手动置顶或删词记录（打字时悬停候选词也可一键操作）。")
                        .font(.caption)
                        .foregroundColor(.secondary)
                } else {
                    ForEach(Array(activePrefs.enumerated()), id: \.offset) { _, rec in
                        let sc = (rec["schema_id"] as? String) ?? "wanxiang_pro"
                        let code = (rec["code"] as? String) ?? ""
                        let word = (rec["word"] as? String) ?? ""
                        let opDict = rec["op"] as? [String: Any]
                        let kind = (opDict?["kind"] as? String) ?? ""
                        HStack {
                            Text(kind == "Delete" ? "已删" : "置顶")
                                .font(.caption2.bold())
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background((kind == "Delete" ? Color.red : Color.accentColor).opacity(0.14))
                                .cornerRadius(4)
                            Text(code).font(.system(size: 12, design: .monospaced))
                            Text("→ \(word)")
                            Spacer()
                            Button("恢复") {
                                guard !backupBusy else { return }
                                Self.settingsTxQueue.async {
                                    _ = engine.candidateAction(action: "clear_word", schemaId: sc, code: code, word: word, fromPos: 1)
                                    let fresh = engine.activePrefsList()
                                    DispatchQueue.main.async { activePrefs = fresh }
                                }
                            }
                            .buttonStyle(.borderless)
                        }
                    }
                }
            }

            Section("本地自进化词库（100% 离线学习 · 隐私安全）") {
                let lw = (evoStats["learned_words"] as? Int) ?? 0
                let lb = (evoStats["learned_bigrams"] as? Int) ?? 0
                let sp = (evoStats["synthesized_phrases"] as? Int) ?? 0
                let cr = (evoStats["correction_rules"] as? Int) ?? 0
                let aa = (evoStats["adapted_apps"] as? Int) ?? 0
                Text("已学习词频 \(lw) · 二元联想 \(lb) · 自造词组 \(sp) · 纠错降权 \(cr) · 适配应用 \(aa)")
                    .font(.subheadline)
                Text("自动记录您的多段组词、人名、撤回重打纠错与分应用词频（严格过滤密码/数字/网址/英文凭据，仅存本机，随备份互通）。")
                    .font(.caption)
                    .foregroundColor(.secondary)
                HStack(spacing: 8) {
                    TextField("输入要遗忘的词条（如误打词）", text: $forgetWordInput)
                    Button("遗忘该词") {
                        let w = forgetWordInput.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !w.isEmpty else { return }
                        Self.settingsTxQueue.async {
                            let ok = engine.forgetLearnedWord(w)
                            let fresh = engine.selfEvolutionStatsDict()
                            DispatchQueue.main.async {
                                evoStats = fresh
                                forgetWordInput = ""
                                evoStatus = ok ? "✅ 已从本机学习词库遗忘「\(w)」" : "❌ 遗忘失败"
                            }
                        }
                    }
                    Button("清空学习记录") {
                        Self.settingsTxQueue.async {
                            let ok = engine.clearLearnedData()
                            let fresh = engine.selfEvolutionStatsDict()
                            DispatchQueue.main.async {
                                evoStats = fresh
                                evoStatus = ok ? "✅ 已清空本机所有动态学习与自进化记录" : "❌ 清空失败"
                            }
                        }
                    }
                    .foregroundColor(.red)
                }
                if !evoStatus.isEmpty {
                    Text(evoStatus).font(.footnote).foregroundColor(.secondary)
                }
            }

            Section("专业扩展词库与本地自定义导入") {
                Toggle("启用扩展专业词库总开关", isOn: $useExtendedDicts)
                    .onChange(of: useExtendedDicts) { _ in
                        persistSettingsAsync(overrideAi: nil) { _, _ in
                            refreshExtraDicts()
                        }
                    }
                HStack {
                    Button("导入本地词库 (.dict.yaml / .txt / .tsv)") { pickAndImportCustomDict() }
                        .disabled(dictBusyId != nil)
                    Spacer()
                    Text("已导入 \(customItems.count) 套").font(.caption).foregroundColor(.secondary)
                }
                if !dictStatus.isEmpty {
                    Text(dictStatus).font(.footnote).foregroundColor(.secondary)
                }
                ForEach(Array(customItems.enumerated()), id: \.offset) { _, item in extraDictRow(item) }
            }

            Section("开源专业词库（\(wanxiangItems.count) 套 · CC-BY-4.0）") {
                ForEach(Array(wanxiangItems.enumerated()), id: \.offset) { _, item in extraDictRow(item) }
            }
            Section("维基百科与维基词典（3 套 · Unlicense）") {
                ForEach(Array(zhwikiItems.enumerated()), id: \.offset) { _, item in extraDictRow(item) }
            }
            Section("清华开放中文词库 THUOCL（\(thuoclItems.count) 套 · MIT）") {
                ForEach(Array(thuoclItems.enumerated()), id: \.offset) { _, item in extraDictRow(item) }
            }
        }
        .formStyle(.grouped)
    }

    @ViewBuilder
    private func extraDictRow(_ item: [String: Any]) -> some View {
        let id = (item["id"] as? String) ?? ""
        let name = (item["name"] as? String) ?? id
        let desc = (item["description"] as? String) ?? ""
        let approx = (item["approx_size"] as? String) ?? ""
        let license = (item["license"] as? String) ?? "CC-BY-4.0"
        let isCustom = (item["is_custom"] as? Bool) ?? false
        let installed = (item["installed"] as? Bool) ?? false
        let enabled = (item["enabled"] as? Bool) ?? false
        let count = (item["entry_count"] as? Int) ?? 0

        HStack(alignment: .center, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(name).font(.system(size: 13.5, weight: .semibold))
                    if installed {
                        Text(enabled ? "\(license) · 已启用 \(count) 词" : "\(license) · 已下载(未启用)")
                            .font(.caption)
                            .foregroundColor(enabled ? .green : .orange)
                    } else {
                        Text("\(license) · \(approx)")
                            .font(.caption)
                            .foregroundColor(.secondary)
                    }
                }
                Text(desc).font(.caption).foregroundColor(.secondary)
            }
            Spacer()
            if dictBusyId == id {
                ProgressView().controlSize(.small)
            } else if installed {
                Button(enabled ? "停用" : "启用") {
                    toggleExtraDictEnabled(id: id, name: name, nextEnabled: !enabled)
                }
                .disabled(dictBusyId != nil)
                Button(isCustom ? "删除" : "卸载") {
                    removeExtraDict(id: id, name: name)
                }
                .foregroundColor(.red)
                .disabled(dictBusyId != nil)
            } else {
                Button("下载安装") {
                    installExtraDict(id: id, name: name)
                }
                .disabled(dictBusyId != nil)
            }
        }
        .padding(.vertical, 2)
    }

    // MARK: - Tab 5: AI & Per-App Compatibility

    private func fmtBytes(_ n: Int64) -> String {
        if n <= 0 { return "0 MB" }
        let gb = Double(n) / (1024.0 * 1024.0 * 1024.0)
        if gb >= 1.0 { return String(format: "%.2f GB", gb) }
        return String(format: "%.1f MB", Double(n) / (1024.0 * 1024.0))
    }

    private func fmtSpeed(_ bps: Int64) -> String {
        if bps <= 0 { return "" }
        let mb = Double(bps) / (1024.0 * 1024.0)
        if mb >= 1.0 { return String(format: "%.1f MB/s", mb) }
        return String(format: "%.0f KB/s", Double(bps) / 1024.0)
    }

    private func refreshLocalAiStatus() {
        let eng = engine
        DispatchQueue.global(qos: .userInitiated).async {
            let st = eng.localAiStatus()
            DispatchQueue.main.async {
                localAiStatus = st
            }
        }
    }

    private func startLocalAiPolling(gen: UInt64) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.65) {
            guard localAiPollGen == gen else { return }
            let eng = engine
            DispatchQueue.global(qos: .utility).async {
                let st = eng.localAiStatus()
                let busy = ((st["task"] as? [String: Any])?["busy"] as? Bool) ?? false
                DispatchQueue.main.async {
                    guard localAiPollGen == gen else { return }
                    localAiStatus = st
                    if localAiDeployingId != nil || busy {
                        startLocalAiPolling(gen: gen)
                    }
                }
            }
        }
    }

    private func deployLocalAiModel(_ modelId: String) {
        guard localAiDeployingId == nil else { return }
        localAiNotice = ""
        localAiTestText = ""
        localAiDeployingId = modelId
        localAiPollGen &+= 1
        let gen = localAiPollGen
        startLocalAiPolling(gen: gen)
        let eng = engine
        let mir = localAiMirrorMode
        let gpu = localAiGpuMode
        // Drain any already-queued settings writes on settingsTxQueue before starting deploy
        Self.settingsTxQueue.async {
            DispatchQueue.global(qos: .userInitiated).async {
                let res = eng.localAiDeploy(modelId: modelId, mirrorMode: mir, gpuMode: gpu)
                let fresh = eng.localAiStatus()
                DispatchQueue.main.async {
                    localAiPollGen &+= 1
                    localAiDeployingId = nil
                    localAiStatus = fresh
                    if (res["ok"] as? Bool) == true {
                        let out = (res["outcome"] as? [String: Any]) ?? [:]
                        let name = (out["model_name"] as? String) ?? modelId
                        let backend = (out["backend"] as? String) ?? "本机加速"
                        let port = (out["port"] as? NSNumber)?.intValue ?? 18791
                        let applied = (res["settings_applied"] as? Bool) ?? true
                        let warning = (res["settings_warning"] as? String) ?? ""
                        if !applied {
                            localAiNotice = "⚠️ \(warning.isEmpty ? "本机 AI 已启动于 127.0.0.1:\(port)，但部署期间 AI 网关已变动，未覆盖新配置" : warning)"
                        } else {
                            localAiNotice = "✅ 已部署并启用「\(name)」（\(backend) · 127.0.0.1:\(port)），按 Tab 即可实时混输"
                            loadFromEngine()
                            NotificationCenter.default.post(
                                name: .xingYuSettingsDidChange,
                                object: nil,
                                userInfo: ["needsDiskReload": true]
                            )
                        }
                    } else {
                        let err = (res["error"] as? String) ?? "未知错误"
                        localAiNotice = err.contains("取消") ? "已取消下载（断点进度已保留，下次点击可续传）" : "❌ 部署失败：\(err)"
                        loadFromEngine()
                        NotificationCenter.default.post(
                            name: .xingYuSettingsDidChange,
                            object: nil,
                            userInfo: ["needsDiskReload": true]
                        )
                    }
                }
            }
        }
    }

    private var aiTab: some View {
        let hw = (localAiStatus["hardware"] as? [String: Any]) ?? [:]
        let task = (localAiStatus["task"] as? [String: Any]) ?? [:]
        let models = (localAiStatus["models"] as? [[String: Any]]) ?? []
        let serverRunning = (localAiStatus["server_running"] as? Bool) ?? false
        let serverHealthy = (localAiStatus["server_healthy"] as? Bool) ?? false
        let serverBackend = (localAiStatus["server_backend"] as? String) ?? ""
        let activeModelId = (localAiStatus["active_model_id"] as? String) ?? ""
        let runtimeInstalled = (localAiStatus["runtime_installed"] as? Bool) ?? false
        let runtimeSupported = (hw["runtime_supported"] as? Bool) ?? true
        let totalDisk = (localAiStatus["total_disk_bytes"] as? NSNumber)?.int64Value ?? 0
        let taskBusy = (localAiDeployingId != nil) || localAiMutating || ((task["busy"] as? Bool) ?? false)
        let taskId = (task["task_id"] as? NSNumber)?.uint64Value ?? 0
        let taskMsg = (task["message"] as? String) ?? ""
        let taskPct = (task["percent"] as? NSNumber)?.doubleValue ?? 0
        let taskDl = (task["downloaded_bytes"] as? NSNumber)?.int64Value ?? 0
        let taskTot = (task["total_bytes"] as? NSNumber)?.int64Value ?? 0
        let taskSpd = (task["speed_bps"] as? NSNumber)?.int64Value ?? 0
        let ramGb = (hw["total_ram_gb"] as? NSNumber)?.doubleValue ?? 0
        let gpuName = (hw["gpu_name"] as? String) ?? "检测中..."
        let runtimeNote = (hw["runtime_note"] as? String) ?? ""

        return Form {
            Section("一键下载并部署本机 AI（100% 离线 · 免装 Ollama · SHA-256 校验）") {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(ramGb > 0
                             ? "本机配置：内存 \(String(format: "%.1f", ramGb)) GB · \(gpuName)"
                             : "正在检测本机硬件配置...")
                            .font(.subheadline.weight(.semibold))
                        Text("引擎状态：\(runtimeInstalled ? "llama.cpp 已就绪" : "首次部署自动下载") · 已占空间 \(fmtBytes(totalDisk)) · 服务：\(serverRunning && serverHealthy ? "运行中 (\(serverBackend))" : "未运行")")
                            .font(.caption)
                            .foregroundColor(.secondary)
                    }
                    Spacer()
                    Button("刷新") { refreshLocalAiStatus() }
                        .disabled(taskBusy)
                }

                Picker("下载源", selection: $localAiMirrorMode) {
                    Text("自动加速镜像（中国大陆直连优先，失败回退 HF）").tag("auto")
                    Text("HuggingFace 官方直连").tag("hf")
                }
                .disabled(taskBusy)

                Picker("推理加速", selection: $localAiGpuMode) {
                    Text("自动 Metal GPU 加速（异常自动回退 CPU）").tag("auto")
                    Text("仅使用 CPU 运行").tag("cpu")
                }
                .disabled(taskBusy)

                if taskBusy && !taskMsg.isEmpty {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(taskMsg).font(.caption.weight(.medium))
                            Spacer()
                            if taskTot > 0 {
                                Text("\(fmtBytes(taskDl)) / \(fmtBytes(taskTot)) \(fmtSpeed(taskSpd))")
                                    .font(.caption2.monospacedDigit())
                                    .foregroundColor(.secondary)
                            }
                            if taskId > 0 {
                                Button("取消") { engine.localAiCancel() }
                                    .controlSize(.small)
                            }
                        }
                        ProgressView(value: max(0.0, min(100.0, taskPct)), total: 100.0)
                    }
                    .padding(.vertical, 4)
                }

                if !localAiNotice.isEmpty {
                    Text(localAiNotice)
                        .font(.footnote)
                        .foregroundColor(localAiNotice.hasPrefix("❌") ? .red : .secondary)
                }

                if serverRunning || runtimeInstalled {
                    HStack(spacing: 10) {
                        if serverRunning {
                            Button("停止本机 AI") {
                                guard !aiBusy, !localAiMutating else { return }
                                localAiMutating = true
                                let eng = engine
                                Self.settingsTxQueue.async {
                                    DispatchQueue.global(qos: .userInitiated).async {
                                        let res = eng.localAiStop()
                                        let st = eng.localAiStatus()
                                        DispatchQueue.main.async {
                                            localAiMutating = false
                                            localAiStatus = st
                                            if (res["ok"] as? Bool) == true {
                                                let dis = (res["settings_disabled"] as? Bool) ?? false
                                                localAiNotice = dis
                                                    ? "已停止本机 AI 服务并自动停用本机网关配置（内存已释放）"
                                                    : "已停止本机 AI 服务（内存已释放）"
                                                if dis {
                                                    loadFromEngine()
                                                    NotificationCenter.default.post(
                                                        name: .xingYuSettingsDidChange,
                                                        object: nil,
                                                        userInfo: ["needsDiskReload": true]
                                                    )
                                                }
                                            } else {
                                                localAiNotice = "❌ 停止失败：\((res["error"] as? String) ?? "未知错误")"
                                            }
                                        }
                                    }
                                }
                            }
                            .disabled(taskBusy || aiBusy)
                        }
                        if runtimeInstalled {
                            Button("卸载推理引擎") {
                                guard !aiBusy, !localAiMutating else { return }
                                localAiMutating = true
                                let eng = engine
                                Self.settingsTxQueue.async {
                                    DispatchQueue.global(qos: .userInitiated).async {
                                        let res = eng.localAiUninstallRuntime()
                                        let st = eng.localAiStatus()
                                        let freed = (res["freed_bytes"] as? NSNumber)?.int64Value ?? 0
                                        DispatchQueue.main.async {
                                            localAiMutating = false
                                            localAiStatus = st
                                            if (res["ok"] as? Bool) == true {
                                                let dis = (res["settings_disabled"] as? Bool) ?? false
                                                localAiNotice = "已卸载推理引擎（释放 \(fmtBytes(freed))，已下载模型已保留\(dis ? "，关联本机网关已停用" : "")）"
                                                if dis {
                                                    loadFromEngine()
                                                    NotificationCenter.default.post(
                                                        name: .xingYuSettingsDidChange,
                                                        object: nil,
                                                        userInfo: ["needsDiskReload": true]
                                                    )
                                                }
                                            } else {
                                                localAiNotice = "❌ 卸载失败：\((res["error"] as? String) ?? "未知错误")"
                                            }
                                        }
                                    }
                                }
                            }
                            .disabled(taskBusy || aiBusy)
                        }
                    }
                }

                if serverRunning && serverHealthy {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("实时本机混输测试（当前模型：\(activeModelId)）")
                            .font(.caption.weight(.semibold))
                        HStack {
                            TextField("输入中英日混输拼音或罗马音", text: $localAiSample)
                            Button(localAiTestBusy ? "推理中..." : "实测转换") {
                                localAiTestBusy = true
                                localAiTestText = ""
                                let sample = localAiSample
                                let eng = engine
                                DispatchQueue.global(qos: .userInitiated).async {
                                    let res = eng.localAiQuickTest(sample)
                                    DispatchQueue.main.async {
                                        localAiTestBusy = false
                                        if (res["ok"] as? Bool) == true {
                                            let txt = (res["text"] as? String) ?? ""
                                            let ms = (res["latency_ms"] as? NSNumber)?.intValue ?? 0
                                            localAiTestText = "✅ [\(ms) ms] \(txt)"
                                        } else {
                                            localAiTestText = "❌ \((res["error"] as? String) ?? "推理失败")"
                                        }
                                    }
                                }
                            }
                            .disabled(localAiTestBusy)
                        }
                        if !localAiTestText.isEmpty {
                            Text(localAiTestText).font(.callout)
                        }
                    }
                    .padding(.vertical, 4)
                }

                ForEach(Array(models.enumerated()), id: \.offset) { _, m in
                    let mid = (m["id"] as? String) ?? ""
                    let name = (m["name"] as? String) ?? mid
                    let params = (m["params_label"] as? String) ?? ""
                    let quant = (m["quant_label"] as? String) ?? ""
                    let langs = (m["languages"] as? String) ?? ""
                    let hwSum = (m["hardware_summary"] as? String) ?? ""
                    let diskSum = (m["disk_summary"] as? String) ?? ""
                    let speedHint = (m["speed_hint"] as? String) ?? ""
                    let summary = (m["summary"] as? String) ?? ""
                    let fitLabel = (m["fit_label"] as? String) ?? ""
                    let installed = (m["installed"] as? Bool) ?? false
                    let active = (m["active"] as? Bool) ?? false
                    let sizeBytes = (m["size_bytes"] as? NSNumber)?.int64Value ?? 0
                    let ramMin = (m["runtime_ram_min_gb"] as? NSNumber)?.doubleValue ?? 0
                    let ramRec = (m["runtime_ram_rec_gb"] as? NSNumber)?.doubleValue ?? 0

                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("\(name)  [\(params) · \(quant)] · \(fitLabel)\(active ? " · 运行中" : (installed ? " · 已下载" : ""))")
                                    .font(.subheadline.weight(.semibold))
                                Text(summary)
                                    .font(.caption)
                                    .foregroundColor(.secondary)
                            }
                            Spacer()
                            if installed {
                                Button("删除") {
                                    guard !aiBusy, !localAiMutating else { return }
                                    localAiMutating = true
                                    let eng = engine
                                    Self.settingsTxQueue.async {
                                        DispatchQueue.global(qos: .userInitiated).async {
                                            let res = eng.localAiDeleteModel(mid)
                                            let st = eng.localAiStatus()
                                            let freed = (res["freed_bytes"] as? NSNumber)?.int64Value ?? 0
                                            DispatchQueue.main.async {
                                                localAiMutating = false
                                                localAiStatus = st
                                                if (res["ok"] as? Bool) == true {
                                                    let dis = (res["settings_disabled"] as? Bool) ?? false
                                                    localAiNotice = "已删除「\(name)」，释放 \(fmtBytes(freed))\(dis ? "（关联本机网关已停用）" : "")"
                                                    if dis {
                                                        loadFromEngine()
                                                        NotificationCenter.default.post(
                                                            name: .xingYuSettingsDidChange,
                                                            object: nil,
                                                            userInfo: ["needsDiskReload": true]
                                                        )
                                                    }
                                                } else {
                                                    localAiNotice = "❌ 删除失败：\((res["error"] as? String) ?? "未知错误")"
                                                }
                                            }
                                        }
                                    }
                                }
                                .foregroundColor(.red)
                                .disabled(taskBusy || aiBusy)
                            }
                            Button(active ? "已部署" : (installed ? "一键启动" : "下载并部署 (\(fmtBytes(sizeBytes)))")) {
                                guard !aiBusy else { return }
                                deployLocalAiModel(mid)
                            }
                            .disabled(taskBusy || aiBusy || active || !runtimeSupported)
                        }
                        Text("语种：\(langs) ｜ 所需配置：\(hwSum)")
                            .font(.caption2)
                            .foregroundColor(.secondary)
                        Text("占用空间：\(diskSum) ｜ 运行内存：约 \(String(format: "%.1f–%.1f", ramMin, ramRec)) GB · \(speedHint)")
                            .font(.caption2)
                            .foregroundColor(.secondary)
                    }
                    .padding(.vertical, 4)
                }

                if !runtimeNote.isEmpty {
                    Text(runtimeNote)
                        .font(.caption2)
                        .foregroundColor(.secondary)
                }
            }
            .onAppear {
                if localAiStatus.isEmpty {
                    refreshLocalAiStatus()
                }
            }

            Section("自定义中·英·日 AI 混输网关（按需 Tab 触发 · 默认关闭零联网）") {
                Toggle("启用 Tab 键触发 AI 混输", isOn: $aiEnabled)
                    .disabled(aiBusy || taskBusy)
                    .onChange(of: aiEnabled) { _ in persistSettings() }
                TextField("推理接口地址（支持 /v1/convert · OpenAI /chat/completions · Ollama）", text: $draftAiUrl)
                    .disabled(aiBusy || taskBusy)
                    .onChange(of: draftAiUrl) { _ in
                        if !isLoading { aiDraftEditGen &+= 1 }
                    }
                TextField("模型名称（OpenAI / Ollama 协议必填，如 qwen2.5:7b / gpt-4o-mini）", text: $aiModelName)
                    .disabled(aiBusy || taskBusy)
                    .onChange(of: aiModelName) { _ in persistSettings() }
                SecureField("API Token（仅本地保存）", text: $draftAiToken)
                    .disabled(aiBusy || taskBusy)
                    .onChange(of: draftAiToken) { newVal in
                        if !isLoading {
                            aiDraftEditGen &+= 1
                            let norm = newVal.trimmingCharacters(in: .whitespacesAndNewlines)
                            if !norm.isEmpty && norm != lastNormalizedDraftToken {
                                lastNormalizedDraftToken = norm
                                draftTokenBoundOrigin = Self.bindableOrigin(draftAiUrl)
                            } else if norm.isEmpty {
                                lastNormalizedDraftToken = ""
                            }
                        }
                    }
                Toggle("发送近 32 字本机已上屏上文提升 AI 语义准确度（默认关，本地脱敏）", isOn: $aiSendContext)
                    .disabled(aiBusy || taskBusy)
                    .onChange(of: aiSendContext) { _ in persistSettings() }
                HStack {
                    Text("请求超时 \(Int(aiTimeoutMs)) ms").frame(width: 130, alignment: .leading)
                    Slider(value: $aiTimeoutMs, in: 1500...20000, step: 500)
                        .disabled(aiBusy || taskBusy)
                        .onChange(of: aiTimeoutMs) { _ in persistSettings() }
                }
                HStack {
                    Button("保存配置") {
                        saveAiDraftWithOriginGuard(holdBusyOnSuccess: false) { ok, msg in
                            aiHealthText = msg ?? (ok ? "✅ 已保存" : "❌ 保存配置失败")
                        }
                    }
                    .disabled(aiBusy || taskBusy)
                    Button("检测连通性") {
                        saveAiDraftWithOriginGuard(holdBusyOnSuccess: true) { ok, msg in
                            guard ok else {
                                aiBusy = false
                                aiHealthText = msg ?? "❌ 保存配置失败，已中止检测"
                                return
                            }
                            aiHealthText = "检测中..."
                            DispatchQueue.global(qos: .userInitiated).async {
                                let rep = engine.aiHealth()
                                let reachable = (rep["reachable"] as? Bool) ?? false
                                let ms = (rep["latency_ms"] as? Int) ?? 0
                                let detail = (rep["detail"] as? String) ?? ""
                                DispatchQueue.main.async {
                                    aiBusy = false
                                    aiHealthText = reachable ? "✅ 接口在线 · \(ms) ms" : "❌ 未连通：\(detail)"
                                }
                            }
                        }
                    }
                    .disabled(aiBusy || taskBusy)
                    if !aiHealthText.isEmpty {
                        Text(aiHealthText).font(.footnote).foregroundColor(.secondary)
                    }
                }
            }

            Section("分应用输入状态记忆与默认英文 App") {
                Toggle("按应用分别记忆中/英文状态", isOn: $perAppStateMemory)
                    .onChange(of: perAppStateMemory) { _ in persistSettings() }
                HStack {
                    TextField("输入 Bundle ID（如 com.apple.Terminal）", text: $newEnglishApp)
                    Button("添加") {
                        let bid = newEnglishApp.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !bid.isEmpty, !englishDefaultApps.contains(bid) else { return }
                        englishDefaultApps.append(bid)
                        newEnglishApp = ""
                        persistSettings()
                    }
                }
                ForEach(englishDefaultApps, id: \.self) { app in
                    HStack {
                        Text(app).font(.system(size: 12, design: .monospaced))
                        Spacer()
                        Button("移除") {
                            englishDefaultApps.removeAll { $0 == app }
                            persistSettings()
                        }
                        .buttonStyle(.borderless)
                        .foregroundColor(.red)
                    }
                }
            }
        }
        .formStyle(.grouped)
    }

    // MARK: - Tab 6: Updates, Reset & About

    private var studioCreditLabel: String {
        let lang = (Locale.preferredLanguages.first ?? "zh-Hans").lowercased()
        if lang.hasPrefix("zh-hant") || lang.hasPrefix("zh-tw") || lang.hasPrefix("zh-hk") || lang.hasPrefix("zh-mo") {
            return "蘇晚顏軟體工作室出品"
        }
        if lang.hasPrefix("ja") {
            return "Su Wanyan Software Studio 制作"
        }
        if lang.hasPrefix("zh") {
            return "苏晚颜软件工作室出品"
        }
        return "Created by Su Wanyan Software Studio"
    }

    private var privacyTab: some View {
        Form {
            Section("版本与应用内安全自更新") {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text("星语输入法 · macOS Universal2 (Apple Silicon & Intel)")
                            .font(.headline)
                        Text("\(studioCreditLabel) · 当前版本：v\(updater.currentVersion) · 更新前强制校验 SHA-256 与 Apple Developer ID 签名")
                            .font(.caption)
                            .foregroundColor(.secondary)
                    }
                    Spacer()
                    Button(updater.isBusy ? "处理中…" : "检查更新") {
                        updater.checkForUpdates()
                    }
                    .disabled(updater.isBusy)
                }

                if let info = updater.updateInfo, info.hasUpdate {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 10) {
                            Text("新版本 v\(info.latestVersion)").font(.subheadline.bold())
                            Button("校验并一键安装更新") { updater.downloadAndInstallUpdate() }
                                .buttonStyle(.borderedProminent)
                                .disabled(updater.isBusy)
                            if let url = URL(string: info.releaseUrl) {
                                Link("查看发布说明", destination: url).font(.caption)
                            }
                        }
                        if !info.releaseNotes.isEmpty {
                            Text(info.releaseNotes).font(.caption).foregroundColor(.secondary).lineLimit(5)
                        }
                    }
                }

                if let progress = updater.downloadProgress {
                    HStack(spacing: 8) {
                        ProgressView(value: progress)
                        Text("\(Int((progress * 100.0).rounded()))%")
                            .font(.caption.monospacedDigit())
                            .foregroundColor(.secondary)
                            .frame(minWidth: 36, alignment: .trailing)
                    }
                } else if updater.isBusy {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        if !updater.statusText.isEmpty {
                            Text(updater.statusText).font(.footnote).foregroundColor(.secondary)
                        }
                    }
                }
                if !(updater.isBusy && updater.downloadProgress == nil) && !updater.statusText.isEmpty {
                    Text(updater.statusText).font(.footnote).foregroundColor(.secondary)
                }
            }

            Section("恢复默认与本机诊断") {
                HStack {
                    Text("数据目录：\(XingYuSharedStorage.hostPrimaryDirectory().path)")
                        .font(.caption)
                        .foregroundColor(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer()
                    Button("打开目录") {
                        NSWorkspace.shared.open(XingYuSharedStorage.hostPrimaryDirectory())
                    }
                    Button("恢复默认设置") {
                        resetToSafeDefaults()
                    }
                    .foregroundColor(.red)
                }
                if !resetStatus.isEmpty {
                    Text(resetStatus).font(.footnote).foregroundColor(.secondary)
                }
            }

            Section("隐私保护与开源许可") {
                Text("• 出品与版权：\(studioCreditLabel) · Copyright © 2026 Wanyan Su。\n• 零遥测、零广告、完全离线优先：全拼、8 套双拼、离线 Viterbi 整句、人名模式、Shift+U 拆字/笔画、完整日语、台湾正体、欧洲变音字母和本地词频记忆 100% 本机完成。\n• 个人数据纯本地存储：支持一键导出/导入 `.json` 备份与 Windows / Android / iOS 互通。\n• 密码栏自动隔离：检测到 macOS Secure Event Input 时立即完全旁路。\n• Apache-2.0 永久开源（详见 LICENSE、PRIVACY.md 与 THIRD_PARTY_NOTICES.md）。")
                    .font(.body)
                    .foregroundColor(.secondary)
            }
        }
        .formStyle(.grouped)
    }

    // MARK: - Actions & Persistence

    private func loadFromEngine(clearBackupBusy: Bool = false) {
        isLoading = true
        loadViewGen &+= 1
        let myLoadGen = loadViewGen
        let eng = engine
        // R8-08: Read authoritative settings & calibrate `txBaseline.committed` strictly INSIDE `settingsTxQueue`
        // so reopening Settings can NEVER place an older pre-write snapshot after a newer queued write!
        Self.settingsTxQueue.async {
            let s = eng.settingsDict()
            Self.txBaseline.committed = s
            DispatchQueue.main.async {
                guard myLoadGen == loadViewGen else { return }
                applyLoadedSettingsDict(s, clearBackupBusy: clearBackupBusy)
            }
        }
    }

    private func applyLoadedSettingsDict(_ s: [String: Any], clearBackupBusy: Bool) {
        if let inp = s["input"] as? [String: Any] {
            schemaId = (inp["schema_id"] as? String) ?? "wanxiang_pro"
            inputMode = (inp["input_mode"] as? String) ?? "quanpin"
            shuangpinScheme = (inp["shuangpin_scheme"] as? String) ?? "xiaohe"
            initialChinese = (inp["initial_chinese"] as? Bool) ?? true
            asciiPunctDefault = (inp["ascii_punct_default"] as? Bool) ?? false
            fullShapeDefault = (inp["full_shape_default"] as? Bool) ?? false
            pageSize = (inp["page_size"] as? Int) ?? 9
            xiaoheAuxEnabled = (inp["xiaohe_aux_enabled"] as? Bool) ?? true
            chaifenDefaultOn = (inp["chaifen_default_on"] as? Bool) ?? false
            fullPinyinPreedit = (inp["full_pinyin_preedit"] as? Bool) ?? true
            superJianpin = (inp["super_jianpin"] as? Bool) ?? true
            lastInitial = (inp["last_initial_enabled"] as? Bool) ?? true
            emojiEnabled = (inp["emoji_enabled"] as? Bool) ?? true
            learnFreq = (inp["learn_freq"] as? Bool) ?? true
            learnNewWord = (inp["learn_new_word"] as? Bool) ?? true
            brandCaseAutocorrect = (inp["brand_case_autocorrect"] as? Bool) ?? true
            smartPunct = (inp["smart_punct_after_number"] as? Bool) ?? true
            pairCompletion = (inp["symbol_pair_completion"] as? Bool) ?? false
            urlEmailCompletion = (inp["url_email_completion"] as? Bool) ?? true
            partialCommitBrackets = (inp["partial_commit_brackets"] as? Bool) ?? true
            if let fz = inp["fuzzy"] as? [String: Any] {
                fuzzyEnabled = (fz["enabled"] as? Bool) ?? false
                var map: [String: Bool] = [:]
                for (k, _) in fuzzySpecs { map[k] = (fz[k] as? Bool) ?? false }
                fuzzyGroups = map
            }
        }
        if let hk = s["hotkeys"] as? [String: Any] {
            cnEnSwitch = (hk["cn_en_switch"] as? String) ?? "shift"
            shiftCommitAscii = (hk["shift_commit_ascii"] as? Bool) ?? true
            enterKeyBehavior = (hk["enter_key_behavior"] as? String) ?? "commit_raw"
            secondThirdCandKey = (hk["second_third_cand_key"] as? String) ?? "none"
            pageCommaPeriod = (hk["page_comma_period"] as? Bool) ?? false
            pageMinusEqual = (hk["page_minus_equal"] as? Bool) ?? true
            pageBrackets = (hk["page_brackets"] as? Bool) ?? false
            pageMouseWheel = (hk["page_mouse_wheel"] as? Bool) ?? true
            var loadedHk: [String: String] = [:]
            for spec in customizableHotkeySpecs {
                loadedHk[spec.key] = (hk[spec.key] as? String) ?? spec.def
            }
            customHotkeys = loadedHk
        }
        if let ap = s["appearance"] as? [String: Any] {
            themeId = (ap["theme"] as? String) ?? "porcelain_slate_light"
            darkThemeId = (ap["dark_theme"] as? String) ?? "porcelain_slate_dark"
            followSystemTheme = (ap["follow_system_theme"] as? Bool) ?? true
            orientation = (ap["orientation"] as? String) ?? "horizontal"
            fontSize = (ap["font_size"] as? Double) ?? 14.5
            candidateSpacing = (ap["candidate_spacing"] as? Double) ?? 12.0
            cornerRadius = (ap["corner_radius"] as? Double) ?? 10.0
            hoverToolbarEnabled = (ap["hover_toolbar_enabled"] as? Bool) ?? true
            hoverDelayMs = Double((ap["hover_delay_ms"] as? Int) ?? 140)
            showCommentBadges = (ap["show_comment_badges"] as? Bool) ?? false
        }
        if let dict = s["dict"] as? [String: Any] {
            useExtendedDicts = (dict["use_extended_dicts"] as? Bool) ?? true
            enabledExtraDicts = (dict["enabled_extra_dicts"] as? [String]) ?? []
            if let arr = dict["custom_phrases"] as? [[String: Any]] {
                customPhrases = arr.compactMap { item in
                    guard let a = item["abbr"] as? String, let t = item["text"] as? String else { return nil }
                    return CustomPhraseRow(
                        abbr: a,
                        rank: (item["rank"] as? Int) ?? 1,
                        text: t,
                        enabled: (item["enabled"] as? Bool) ?? true
                    )
                }
            } else {
                customPhrases = []
            }
        }
        if let ai = s["ai"] as? [String: Any] {
            aiEnabled = (ai["enabled"] as? Bool) ?? false
            aiTimeoutMs = Double((ai["timeout_ms"] as? Int) ?? 8000)
            aiModelName = (ai["model_name"] as? String) ?? ""
            aiSendContext = (ai["send_context"] as? Bool) ?? false
            let url = (ai["endpoint_url"] as? String) ?? ""
            let tok = (ai["api_token"] as? String) ?? ""
            committedAiUrl = url
            committedAiToken = tok
            draftAiUrl = url
            draftAiToken = tok
            lastNormalizedDraftToken = tok.trimmingCharacters(in: .whitespacesAndNewlines)
            savedAiOrigin = Self.endpointOrigin(url)
            draftTokenBoundOrigin = Self.bindableOrigin(url)
        }
        if let sy = s["sync"] as? [String: Any] {
            // R3-04: Read independent E2EE consent fields (`e2ee_sync_*`).
            syncSettings = (sy["e2ee_sync_settings"] as? Bool) ?? true
            syncPrefs = (sy["e2ee_sync_prefs"] as? Bool) ?? true
            syncUserdb = (sy["e2ee_sync_userdb"] as? Bool) ?? true
            e2eeMode = (sy["e2ee_mode"] as? String) ?? "off"
            e2eePassphrase = (sy["e2ee_passphrase"] as? String) ?? ""
            e2eeFolderPath = (sy["e2ee_folder_path"] as? String) ?? ""
            e2eeWebdavUrl = (sy["e2ee_webdav_url"] as? String) ?? ""
            savedWebdavOrigin = Self.endpointOrigin(e2eeWebdavUrl)
            e2eeWebdavUser = (sy["e2ee_webdav_username"] as? String) ?? ""
            e2eeWebdavPass = (sy["e2ee_webdav_password"] as? String) ?? ""
            e2eeLanPeerUrl = (sy["e2ee_lan_peer_url"] as? String) ?? ""
            e2eeAllowLanHttp = (sy["allow_lan_http"] as? Bool) ?? false
            e2eeAllowWebdavLanHttp = (sy["allow_webdav_lan_http"] as? Bool) ?? false
            let st = (sy["e2ee_last_status"] as? String) ?? ""
            if !st.isEmpty && e2eeStatus.isEmpty { e2eeStatus = st }
        }
        if let compat = s["app_compat"] as? [String: Any] {
            perAppStateMemory = (compat["per_app_state_memory"] as? Bool) ?? true
            englishDefaultApps = (compat["english_default_apps"] as? [String]) ?? []
        }
        loadedSettingsBaseline = s
        DispatchQueue.main.async {
            isLoading = false
            if clearBackupBusy { backupBusy = false }
        }
        refreshExtraDicts()
        refreshActivePrefs()
        refreshEvolutionStats()
    }

    private func refreshEvolutionStats() {
        DispatchQueue.global(qos: .userInitiated).async {
            let stats = engine.selfEvolutionStatsDict()
            DispatchQueue.main.async { evoStats = stats }
        }
    }

    private func refreshExtraDicts() {
        DispatchQueue.global(qos: .userInitiated).async {
            let list = engine.listExtraDicts()
            DispatchQueue.main.async { extraDicts = list }
        }
    }

    private func refreshActivePrefs() {
        DispatchQueue.global(qos: .userInitiated).async {
            let list = engine.activePrefsList()
            DispatchQueue.main.async { activePrefs = list }
        }
    }

    private func applyManualPref(action: String) {
        let code = newPrefCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let word = newPrefWord.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !code.isEmpty, !word.isEmpty else { return }
        _ = engine.candidateAction(action: action, schemaId: schemaId, code: code, word: word, fromPos: 1)
        newPrefCode = ""
        newPrefWord = ""
        refreshActivePrefs()
    }

    private func runMacE2eeSync() {
        guard !e2eeBusy, !isLoading, !backupBusy else { return }
        e2eeBusy = true
        e2eeStatus = "正在执行端到端加密双向同步…"
        // R5-06: Strict 3-phase E2EE split: save delta-only `sync` fields + Phase 1 prepare on `settingsTxQueue`,
        // run slow Argon2id + network I/O on `e2eeNetQueue`, and re-enter `settingsTxQueue` for Phase 3 commit!
        let snapE2eeMode = e2eeMode
        let snapE2eePass = e2eePassphrase
        let snapE2eeFolder = e2eeFolderPath.trimmingCharacters(in: .whitespacesAndNewlines)
        let snapE2eeDavUrl = e2eeWebdavUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let snapE2eeDavUser = e2eeWebdavUser.trimmingCharacters(in: .whitespacesAndNewlines)
        let snapE2eeDavPass = e2eeWebdavPass
        let snapE2eeLanUrl = e2eeLanPeerUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let snapE2eeLanHttp = e2eeAllowLanHttp
        let snapE2eeDavLanHttp = e2eeAllowWebdavLanHttp
        let snapSyncSettings = syncSettings
        let snapSyncPrefs = syncPrefs
        let snapSyncUserdb = syncUserdb
        let enqueueAuthRev = XingYuEngine.currentE2eeAuthRev()
        let eng = engine

        Self.settingsTxQueue.async {
            // R6-02: Abort BEFORE saving snapped sync fields if auth/consent changed while queued!
            guard XingYuEngine.currentE2eeAuthRev() == enqueueAuthRev else {
                DispatchQueue.main.async {
                    e2eeBusy = false
                    e2eeStatus = "❌ 同步授权已变更，已中止旧同步请求"
                }
                return
            }
            var s = eng.settingsDict()
            var sy = (s["sync"] as? [String: Any]) ?? [:]
            sy["e2ee_sync_settings"] = snapSyncSettings
            sy["e2ee_sync_prefs"] = snapSyncPrefs
            sy["e2ee_sync_userdb"] = snapSyncUserdb
            sy["e2ee_mode"] = snapE2eeMode
            sy["e2ee_passphrase"] = snapE2eePass
            sy["e2ee_folder_path"] = snapE2eeFolder
            sy["e2ee_webdav_url"] = snapE2eeDavUrl
            sy["e2ee_webdav_username"] = snapE2eeDavUser
            sy["e2ee_webdav_password"] = snapE2eeDavPass
            sy["e2ee_lan_peer_url"] = snapE2eeLanUrl
            sy["allow_lan_http"] = snapE2eeLanHttp
            sy["allow_webdav_lan_http"] = snapE2eeDavLanHttp
            s["sync"] = sy
            guard eng.updateSettingsDict(s) else {
                let authSnap = eng.settingsDict()
                Self.txBaseline.committed = authSnap
                DispatchQueue.main.async {
                    loadedSettingsBaseline = authSnap
                    e2eeBusy = false
                    e2eeStatus = "❌ 保存同步配置失败，已取消同步"
                }
                return
            }
            // R7-03: Immediately recalibrate queue-owned committed baseline after EVERY successful disk write
            // (even if e2eeSyncPrepare fails next!) so a subsequent A->B->A edit never skips writing URL A!
            let postSaveSnap = eng.settingsDict()
            Self.txBaseline.committed = postSaveSnap
            DispatchQueue.main.async {
                loadedSettingsBaseline = postSaveSnap
            }
            let prep = eng.e2eeSyncPrepare(platform: "macos", expectedManualRev: enqueueAuthRev)
            guard (prep["ok"] as? Bool) == true, let tokNum = prep["token"] as? NSNumber else {
                let err = (prep["error"] as? String) ?? "准备 E2EE 同步失败"
                DispatchQueue.main.async {
                    e2eeBusy = false
                    e2eeStatus = "❌ \(err)"
                }
                return
            }
            let stageToken = tokNum.uint64Value
            Self.e2eeNetQueue.async {
                let execRes = eng.e2eeSyncExecute(token: stageToken)
                guard (execRes["ok"] as? Bool) == true else {
                    eng.e2eeSyncAbort(token: stageToken)
                    let err = (execRes["error"] as? String) ?? "同步传输失败"
                    DispatchQueue.main.async {
                        e2eeBusy = false
                        e2eeStatus = "❌ \(err)"
                    }
                    return
                }
                Self.settingsTxQueue.async {
                    let res = eng.e2eeSyncCommit(token: stageToken)
                    let ok = (res["ok"] as? Bool) == true
                    let committed = (res["committed"] as? Bool) ?? ok
                    let msg = (res["message"] as? String) ?? (res["error"] as? String) ?? (ok ? "同步完成" : "同步失败")
                    let errDetail = (res["error"] as? String) ?? msg
                    DispatchQueue.main.async {
                        e2eeBusy = false
                        e2eeStatus = ok ? "✅ \(msg)" : (committed ? "⚠️ \(errDetail)" : "❌ \(errDetail)")
                        if committed {
                            loadFromEngine()
                            refreshActivePrefs()
                            refreshExtraDicts()
                            NotificationCenter.default.post(
                                name: .xingYuSettingsDidChange,
                                object: nil,
                                userInfo: ["needsDiskReload": false]
                            )
                        }
                    }
                }
            }
        }
    }

    private func testMacE2eeWebdav() {
        guard !e2eeBusy, !isLoading, !backupBusy else { return }
        e2eeBusy = true
        e2eeStatus = "正在检测 WebDAV 连通性…"
        let expectedUrl = e2eeWebdavUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let enqueueAuthRev = XingYuEngine.currentE2eeAuthRev()
        let eng = engine
        // R7-03: Force atomic write of complete sync tuple (URL + credentials + HTTP consent) and verify
        // live disk URL matches `expectedUrl` before dispatching OPTIONS so creds NEVER leak to a stale URL!
        persistSettingsAsync(forceWriteSync: true, completion: { saved, _ in
            guard saved else {
                DispatchQueue.main.async {
                    e2eeBusy = false
                    e2eeStatus = "❌ 保存 WebDAV 配置失败，已取消检测"
                }
                return
            }
            Self.settingsTxQueue.async {
                let liveSync = (eng.settingsDict()["sync"] as? [String: Any]) ?? [:]
                let liveUrl = ((liveSync["e2ee_webdav_url"] as? String) ?? "")
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                let liveMode = ((liveSync["e2ee_mode"] as? String) ?? "")
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                    .lowercased()
                guard liveMode == "webdav", liveUrl == expectedUrl else {
                    DispatchQueue.main.async {
                        e2eeBusy = false
                        e2eeStatus = "❌ 检测目标地址已变更，已取消 WebDAV 连通性测试"
                    }
                    return
                }
                Self.e2eeNetQueue.async {
                    let res = eng.testE2eeWebdav(expectedManualRev: enqueueAuthRev)
                    let ok = (res["ok"] as? Bool) == true
                    let msg = (res["message"] as? String) ?? (res["error"] as? String) ?? ""
                    DispatchQueue.main.async {
                        e2eeBusy = false
                        e2eeStatus = ok ? "✅ \(msg)" : "❌ \(msg)"
                    }
                }
            }
        })
    }

    private func exportPersonalBackup() {
        guard !backupBusy else { return }
        let panel = NSSavePanel()
        panel.title = "导出星语输入法个人数据备份"
        panel.nameFieldStringValue = "xingyu-personal-backup.json"
        panel.allowedContentTypes = [.json]
        panel.canCreateDirectories = true
        guard panel.runModal() == .OK, let dst = panel.url else { return }
        backupBusy = true
        backupStatus = "正在导出…"
        Self.settingsTxQueue.async {
            guard let json = engine.exportPersonalBackupJson(platform: "macos"),
                  json.contains("\"backup_version\""),
                  let data = json.data(using: .utf8) else {
                DispatchQueue.main.async {
                    backupBusy = false
                    backupStatus = "❌ 导出失败"
                }
                return
            }
            do {
                try data.write(to: dst, options: .atomic)
                DispatchQueue.main.async {
                    backupBusy = false
                    backupStatus = "✅ 已导出个人备份至 \(dst.lastPathComponent)（可直接导入 PC / Android / iOS）"
                }
            } catch {
                DispatchQueue.main.async {
                    backupBusy = false
                    backupStatus = "❌ 写入失败：\(error.localizedDescription)"
                }
            }
        }
    }

    private func importPersonalBackup(replaceSettings: Bool) {
        guard !backupBusy else { return }
        let panel = NSOpenPanel()
        panel.title = "选择星语个人数据备份 (.json)"
        panel.allowedContentTypes = [.json]
        panel.allowsMultipleSelection = false
        guard panel.runModal() == .OK, let src = panel.url else { return }
        // Codex B06: Lock editing & block persistSettingsAsync until import AND loadFromEngine finish!
        backupBusy = true
        backupStatus = "正在导入…"
        Self.settingsTxQueue.async {
            do {
                let attrs = try FileManager.default.attributesOfItem(atPath: src.path)
                if let fsize = (attrs[.size] as? NSNumber)?.int64Value, fsize > 16 * 1024 * 1024 {
                    DispatchQueue.main.async {
                        backupBusy = false
                        backupStatus = "❌ 备份文件超过 16 MB 限制"
                    }
                    return
                }
                let raw = try String(contentsOf: src, encoding: .utf8)
                let res = engine.importPersonalBackupJson(raw, replaceSettings: replaceSettings)
                let ok = (res["ok"] as? Bool) == true
                DispatchQueue.main.async {
                    if ok {
                        let p = (res["prefs_applied"] as? Int) ?? 0
                        let f = (res["freq_entries"] as? Int) ?? 0
                        let ph = (res["phrases_total"] as? Int) ?? 0
                        let missing = (res["missing_extra_dicts"] as? [String]) ?? []
                        let note = missing.isEmpty ? "" : "（另有 \(missing.count) 套专业词库需点击下载）"
                        backupStatus = "✅ 导入成功：合并 \(p) 条偏好、\(f) 条词频、\(ph) 条短语\(note)"
                        NotificationCenter.default.post(name: .xingYuSettingsDidChange, object: nil, userInfo: ["needsDiskReload": false])
                        loadFromEngine(clearBackupBusy: true)
                    } else {
                        backupBusy = false
                        backupStatus = "❌ 导入失败：\((res["error"] as? String) ?? "未知错误")"
                    }
                }
            } catch {
                DispatchQueue.main.async {
                    backupBusy = false
                    backupStatus = "❌ 读取失败：\(error.localizedDescription)"
                }
            }
        }
    }

    private func importLegacyMacRime() {
        guard !backupBusy else { return }
        let rimeDir = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Rime")
        guard FileManager.default.fileExists(atPath: rimeDir.path) else {
            backupStatus = "未在本机找到 ~/Library/Rime 目录"
            return
        }
        backupBusy = true
        Self.settingsTxQueue.async {
            let count = engine.importLegacyRimePrefs(dir: rimeDir.path)
            DispatchQueue.main.async {
                backupBusy = false
                if count >= 0 {
                    backupStatus = "✅ 已从 ~/Library/Rime 导入 \(count) 条词频与偏好"
                    refreshActivePrefs()
                } else {
                    backupStatus = "❌ 导入 ~/Library/Rime 失败"
                }
            }
        }
    }

    private func toggleExtraDictEnabled(id: String, name: String, nextEnabled: Bool) {
        var list = enabledExtraDicts.filter { $0 != id }
        if nextEnabled {
            list.append(id)
            useExtendedDicts = true
        }
        enabledExtraDicts = list
        dictStatus = nextEnabled ? "✅ 已启用「\(name)」" : "已停用「\(name)」"
        persistSettingsAsync(overrideAi: nil, writeExtraDicts: true) { _, _ in
            refreshExtraDicts()
        }
    }

    private func installExtraDict(id: String, name: String) {
        dictBusyId = id
        dictStatus = "正在下载「\(name)」…"
        Self.settingsTxQueue.async {
            let res = engine.installExtraDict(id)
            let ok = (res["ok"] as? Bool) == true
            let freshList = engine.listExtraDicts()
            DispatchQueue.main.async {
                dictBusyId = nil
                extraDicts = freshList
                if ok {
                    dictStatus = "✅ 已安装并启用「\(name)」"
                    loadFromEngine()
                } else {
                    dictStatus = "❌ 安装失败：\((res["error"] as? String) ?? "未知错误")"
                }
            }
        }
    }

    private func removeExtraDict(id: String, name: String) {
        dictBusyId = id
        dictStatus = "正在移除「\(name)」…"
        Self.settingsTxQueue.async {
            let res = engine.removeExtraDict(id)
            let ok = (res["ok"] as? Bool) == true
            let freshList = engine.listExtraDicts()
            DispatchQueue.main.async {
                dictBusyId = nil
                extraDicts = freshList
                if ok {
                    dictStatus = "✅ 已移除「\(name)」"
                    loadFromEngine()
                } else {
                    dictStatus = "❌ 移除失败：\((res["error"] as? String) ?? "未知错误")"
                }
            }
        }
    }

    private func pickAndImportCustomDict() {
        let panel = NSOpenPanel()
        panel.title = "选择本地词库 (.dict.yaml / .txt / .tsv)"
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [
            UTType(filenameExtension: "yaml") ?? .plainText,
            UTType(filenameExtension: "yml") ?? .plainText,
            .plainText,
            .tabSeparatedText,
        ]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        dictBusyId = "__import__"
        dictStatus = "正在导入 \(url.lastPathComponent)…"
        Self.settingsTxQueue.async {
            let res = engine.importCustomDict(name: url.lastPathComponent, filePath: url.path)
            let ok = (res["ok"] as? Bool) == true
            let freshList = engine.listExtraDicts()
            DispatchQueue.main.async {
                dictBusyId = nil
                extraDicts = freshList
                if ok {
                    dictStatus = "✅ 已导入本地词库 \(url.lastPathComponent)"
                    loadFromEngine()
                } else {
                    dictStatus = "❌ 导入失败：\((res["error"] as? String) ?? "未知错误")"
                }
            }
        }
    }

    private func resetToSafeDefaults() {
        guard !backupBusy else { return }
        backupBusy = true
        Self.settingsTxQueue.async {
            let cur = engine.settingsDict()
            let keepPhrases = (cur["dict"] as? [String: Any])?["custom_phrases"]
            let keepExtra = (cur["dict"] as? [String: Any])?["enabled_extra_dicts"]
            let keepAi = cur["ai"]
            var fresh: [String: Any] = [
                "schema_version": 1,
                "input": [
                    "schema_id": "wanxiang_pro", "input_mode": "quanpin", "shuangpin_scheme": "xiaohe",
                    "initial_chinese": true, "ascii_punct_default": false, "full_shape_default": false,
                    "page_size": 9, "xiaohe_aux_enabled": true, "chaifen_default_on": false,
                    "super_jianpin": true, "last_initial_enabled": true, "partial_commit_brackets": true,
                    "emoji_enabled": true, "full_pinyin_preedit": true, "learn_freq": true,
                    "learn_new_word": true, "brand_case_autocorrect": true,
                    "smart_punct_after_number": true, "symbol_pair_completion": false, "url_email_completion": true,
                    "fuzzy": ["enabled": false],
                ],
                "appearance": [
                    "theme": "porcelain_slate_light", "dark_theme": "porcelain_slate_dark",
                    "follow_system_theme": true, "orientation": "horizontal",
                    "font_family": "system", "english_font_family": "system",
                    "font_size": 14.5, "candidate_spacing": 12.0, "corner_radius": 10.0,
                    "hover_toolbar_enabled": true, "hover_delay_ms": 140, "show_comment_badges": false,
                ],
                "hotkeys": [
                    "cn_en_switch": "shift", "shift_commit_ascii": true, "enter_key_behavior": "commit_raw",
                    "second_third_cand_key": "none", "page_comma_period": false,
                    "page_minus_equal": true, "page_brackets": false, "page_mouse_wheel": true,
                    "ai_trigger": "Tab", "toggle_tw": "Ctrl+Shift+F", "toggle_ja": "Ctrl+Shift+J",
                    "accent_picker": "Ctrl+Shift+'", "toggle_name_mode": "Ctrl+Shift+R",
                    "toggle_radical": "Shift+U", "kaomoji": "Ctrl+Shift+E", "toggle_chaifen": "Ctrl+C",
                ],
                "app_compat": [
                    "per_app_state_memory": true,
                    "english_default_apps": ["com.apple.Terminal", "com.googlecode.iterm2", "com.microsoft.VSCode"],
                ],
            ]
            var dictObj: [String: Any] = ["use_extended_dicts": true]
            if let kp = keepPhrases { dictObj["custom_phrases"] = kp }
            if let ke = keepExtra { dictObj["enabled_extra_dicts"] = ke }
            fresh["dict"] = dictObj
            if let ka = keepAi { fresh["ai"] = ka }

            let ok = engine.updateSettingsDict(fresh)
            DispatchQueue.main.async {
                if ok {
                    resetStatus = "✅ 已恢复默认设置（已保留自定义短语、已选词库与 AI 配置）"
                    NotificationCenter.default.post(name: .xingYuSettingsDidChange, object: nil, userInfo: ["needsDiskReload": false])
                    loadFromEngine(clearBackupBusy: true)
                } else {
                    backupBusy = false
                    resetStatus = "❌ 恢复默认失败"
                }
            }
        }
    }

    private static func endpointOrigin(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let comps = URLComponents(string: trimmed),
              let scheme = comps.scheme?.lowercased(),
              let host = comps.host?.lowercased(), !host.isEmpty else {
            return trimmed.lowercased()
        }
        let port = comps.port ?? (scheme == "https" ? 443 : (scheme == "http" ? 80 : -1))
        return "\(scheme)://\(host):\(port)"
    }

    private static func bindableOrigin(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let comps = URLComponents(string: trimmed),
              let scheme = comps.scheme?.lowercased(), (scheme == "http" || scheme == "https"),
              let host = comps.host?.lowercased(), !host.isEmpty else {
            return ""
        }
        let port = comps.port ?? (scheme == "https" ? 443 : 80)
        return "\(scheme)://\(host):\(port)"
    }

    private static func endpointSchemeHost(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let comps = URLComponents(string: trimmed),
              let scheme = comps.scheme?.lowercased(), (scheme == "http" || scheme == "https"),
              let host = comps.host?.lowercased(), !host.isEmpty else {
            return ""
        }
        return "\(scheme)://\(host)"
    }

    private func saveAiDraftWithOriginGuard(
        holdBusyOnSuccess: Bool = false,
        completion: @escaping (Bool, String?) -> Void
    ) {
        guard !aiBusy else {
            completion(false, "正在保存或检测中，请稍候")
            return
        }
        let trimmedUrl = draftAiUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedToken = draftAiToken.trimmingCharacters(in: .whitespacesAndNewlines)
        let newOrigin = Self.endpointOrigin(trimmedUrl)
        if newOrigin.isEmpty && !trimmedToken.isEmpty {
            completion(false, "⚠️ 请先填写有效的推理接口地址（如 https://...），再保存 API Token")
            return
        }
        aiBusy = true
        aiSaveSeq &+= 1
        let reqSeq = aiSaveSeq
        let snapEditGen = aiDraftEditGen
        let boundOrigin = draftTokenBoundOrigin
        persistSettingsAsync(
            overrideAi: (url: trimmedUrl, token: trimmedToken, boundOrigin: boundOrigin, reqSeq: reqSeq, editGen: snapEditGen)
        ) { ok, clearedOldToken in
            if !ok || clearedOldToken || !holdBusyOnSuccess {
                aiBusy = false
            }
            if !ok {
                completion(false, "❌ 保存配置失败，已保留原 AI 配置")
            } else if clearedOldToken {
                completion(false, "⚠️ AI 接口来源已变更，为防凭证泄露已清空旧 Token，请重新输入新节点 Token 后再操作")
            } else {
                completion(true, nil)
            }
        }
    }

    private func persistSettings() {
        persistSettingsAsync(overrideAi: nil, completion: nil)
    }

    private func persistSettingsAsync(
        overrideAi: (url: String, token: String, boundOrigin: String, reqSeq: UInt64, editGen: UInt64)? = nil,
        writeExtraDicts: Bool = false,
        writeCustomPhrases: Bool = false,
        forceWriteSync: Bool = false,
        completion: ((Bool, Bool) -> Void)?
    ) {
        if isLoading || backupBusy {
            // R3-04: Never report saved=true to explicit completion callers when persistence was skipped!
            completion?(false, false)
            return
        }
        let snapSchemaId = schemaId
        let snapInputMode = inputMode
        let snapShuangpin = shuangpinScheme
        let snapInitCn = initialChinese
        let snapAsciiPunct = asciiPunctDefault
        let snapFullShape = fullShapeDefault
        let snapPageSize = pageSize
        let snapXiaoheAux = xiaoheAuxEnabled
        let snapChaifen = chaifenDefaultOn
        let snapFullPreedit = fullPinyinPreedit
        let snapSuperJianpin = superJianpin
        let snapLastInitial = lastInitial
        let snapEmoji = emojiEnabled
        let snapLearnFreq = learnFreq
        let snapLearnNew = learnNewWord
        let snapBrandCase = brandCaseAutocorrect
        let snapSmartPunct = smartPunct
        let snapPairCompletion = pairCompletion
        let snapUrlComp = urlEmailCompletion
        let snapPartialBrackets = partialCommitBrackets
        let snapFuzzy = fuzzyEnabled
        let snapFuzzyGroups = fuzzyGroups

        let snapCnEn = cnEnSwitch
        let snapShiftCommit = shiftCommitAscii
        let snapEnter = enterKeyBehavior
        let snapSecondThird = secondThirdCandKey
        let snapPageCP = pageCommaPeriod
        let snapPageME = pageMinusEqual
        let snapPageBr = pageBrackets
        let snapPageWheel = pageMouseWheel
        let snapCustomHotkeys = customHotkeys

        let snapThemeId = themeId
        let snapDarkThemeId = darkThemeId
        let snapFollowSys = followSystemTheme
        let snapOrientation = orientation
        let snapFontSize = fontSize
        let snapCandSpacing = candidateSpacing
        let snapCornerRadius = cornerRadius
        let snapHoverEnabled = hoverToolbarEnabled
        let snapHoverDelay = Int(hoverDelayMs)
        let snapShowBadges = showCommentBadges

        let snapUseExt = useExtendedDicts
        let snapEnabledExt = enabledExtraDicts
        let snapPhrases: [[String: Any]] = customPhrases.map {
            ["abbr": $0.abbr, "rank": $0.rank, "text": $0.text, "enabled": $0.enabled]
        }

        let snapAiEnabled = aiEnabled
        let snapAiTimeout = Int(aiTimeoutMs)
        let snapAiModelName = aiModelName.trimmingCharacters(in: .whitespacesAndNewlines)
        let snapAiSendContext = aiSendContext
        let snapPerApp = perAppStateMemory
        let snapEnApps = englishDefaultApps
        let snapE2eeMode = e2eeMode
        let snapE2eePass = e2eePassphrase
        let snapE2eeFolder = e2eeFolderPath.trimmingCharacters(in: .whitespacesAndNewlines)
        let snapE2eeDavUrl = e2eeWebdavUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let snapE2eeDavUser = e2eeWebdavUser.trimmingCharacters(in: .whitespacesAndNewlines)
        let snapE2eeDavPass = e2eeWebdavPass
        let snapE2eeLanUrl = e2eeLanPeerUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let snapE2eeLanHttp = e2eeAllowLanHttp
        let snapE2eeDavLanHttp = e2eeAllowWebdavLanHttp
        let snapSyncSettings = syncSettings
        let snapSyncPrefs = syncPrefs
        let snapSyncUserdb = syncUserdb
        let fallbackBaseSnap = loadedSettingsBaseline
        saveEnqueueGen &+= 1
        let thisGen = saveEnqueueGen
        let eng = engine

        // R5-06 + R7-03 + R7-09: Diff on `settingsTxQueue` against `Self.txBaseline.committed` (updated ONLY
        // when disk writes actually complete!) so a failed earlier save NEVER causes a queued follow-up save
        // to skip revoked fields, and an E2EE URL save followed by prepare failure NEVER leaves stale baseline!
        func putIfChanged<T: Equatable>(_ dict: inout [String: Any], _ key: String, _ val: T, baseDict: [String: Any]?) {
            if let old = baseDict?[key] as? T, old == val { return }
            dict[key] = val
        }

        Self.settingsTxQueue.async {
            var s = eng.settingsDict()
            let baseSnap = Self.txBaseline.committed.isEmpty ? (fallbackBaseSnap.isEmpty ? s : fallbackBaseSnap) : Self.txBaseline.committed
            let baseInp = baseSnap["input"] as? [String: Any]
            var inp = (s["input"] as? [String: Any]) ?? [:]
            putIfChanged(&inp, "schema_id", snapSchemaId, baseDict: baseInp)
            putIfChanged(&inp, "input_mode", snapInputMode, baseDict: baseInp)
            putIfChanged(&inp, "shuangpin_scheme", snapShuangpin, baseDict: baseInp)
            putIfChanged(&inp, "initial_chinese", snapInitCn, baseDict: baseInp)
            putIfChanged(&inp, "ascii_punct_default", snapAsciiPunct, baseDict: baseInp)
            putIfChanged(&inp, "full_shape_default", snapFullShape, baseDict: baseInp)
            putIfChanged(&inp, "page_size", snapPageSize, baseDict: baseInp)
            putIfChanged(&inp, "xiaohe_aux_enabled", snapXiaoheAux, baseDict: baseInp)
            putIfChanged(&inp, "chaifen_default_on", snapChaifen, baseDict: baseInp)
            putIfChanged(&inp, "full_pinyin_preedit", snapFullPreedit, baseDict: baseInp)
            putIfChanged(&inp, "super_jianpin", snapSuperJianpin, baseDict: baseInp)
            putIfChanged(&inp, "last_initial_enabled", snapLastInitial, baseDict: baseInp)
            putIfChanged(&inp, "emoji_enabled", snapEmoji, baseDict: baseInp)
            putIfChanged(&inp, "learn_freq", snapLearnFreq, baseDict: baseInp)
            putIfChanged(&inp, "learn_new_word", snapLearnNew, baseDict: baseInp)
            putIfChanged(&inp, "brand_case_autocorrect", snapBrandCase, baseDict: baseInp)
            putIfChanged(&inp, "smart_punct_after_number", snapSmartPunct, baseDict: baseInp)
            putIfChanged(&inp, "symbol_pair_completion", snapPairCompletion, baseDict: baseInp)
            putIfChanged(&inp, "url_email_completion", snapUrlComp, baseDict: baseInp)
            putIfChanged(&inp, "partial_commit_brackets", snapPartialBrackets, baseDict: baseInp)
            let baseFz = baseInp?["fuzzy"] as? [String: Any]
            var fz = (inp["fuzzy"] as? [String: Any]) ?? [:]
            putIfChanged(&fz, "enabled", snapFuzzy, baseDict: baseFz)
            for (k, v) in snapFuzzyGroups { putIfChanged(&fz, k, v, baseDict: baseFz) }
            inp["fuzzy"] = fz
            s["input"] = inp

            let baseHk = baseSnap["hotkeys"] as? [String: Any]
            var hk = (s["hotkeys"] as? [String: Any]) ?? [:]
            putIfChanged(&hk, "cn_en_switch", snapCnEn, baseDict: baseHk)
            putIfChanged(&hk, "shift_commit_ascii", snapShiftCommit, baseDict: baseHk)
            putIfChanged(&hk, "enter_key_behavior", snapEnter, baseDict: baseHk)
            putIfChanged(&hk, "second_third_cand_key", snapSecondThird, baseDict: baseHk)
            putIfChanged(&hk, "page_comma_period", snapPageCP, baseDict: baseHk)
            putIfChanged(&hk, "page_minus_equal", snapPageME, baseDict: baseHk)
            putIfChanged(&hk, "page_brackets", snapPageBr, baseDict: baseHk)
            putIfChanged(&hk, "page_mouse_wheel", snapPageWheel, baseDict: baseHk)
            for (k, v) in snapCustomHotkeys {
                putIfChanged(&hk, k, v, baseDict: baseHk)
            }
            s["hotkeys"] = hk

            let baseAp = baseSnap["appearance"] as? [String: Any]
            var ap = (s["appearance"] as? [String: Any]) ?? [:]
            putIfChanged(&ap, "theme", snapThemeId, baseDict: baseAp)
            putIfChanged(&ap, "dark_theme", snapDarkThemeId, baseDict: baseAp)
            putIfChanged(&ap, "follow_system_theme", snapFollowSys, baseDict: baseAp)
            putIfChanged(&ap, "orientation", snapOrientation, baseDict: baseAp)
            putIfChanged(&ap, "font_size", snapFontSize, baseDict: baseAp)
            putIfChanged(&ap, "candidate_spacing", snapCandSpacing, baseDict: baseAp)
            putIfChanged(&ap, "corner_radius", snapCornerRadius, baseDict: baseAp)
            putIfChanged(&ap, "hover_toolbar_enabled", snapHoverEnabled, baseDict: baseAp)
            putIfChanged(&ap, "hover_delay_ms", snapHoverDelay, baseDict: baseAp)
            putIfChanged(&ap, "show_comment_badges", snapShowBadges, baseDict: baseAp)
            s["appearance"] = ap

            let baseDictObj = baseSnap["dict"] as? [String: Any]
            var dictObj = (s["dict"] as? [String: Any]) ?? [:]
            putIfChanged(&dictObj, "use_extended_dicts", snapUseExt, baseDict: baseDictObj)
            // Codex B06: Only write enabled_extra_dicts / custom_phrases when explicitly modified so
            // unrelated setting toggles never overwrite a concurrent dict install or backup import!
            if writeExtraDicts {
                dictObj["enabled_extra_dicts"] = snapEnabledExt
            }
            if writeCustomPhrases {
                dictObj["custom_phrases"] = snapPhrases
            }
            s["dict"] = dictObj

            let baseCompat = baseSnap["app_compat"] as? [String: Any]
            var compat = (s["app_compat"] as? [String: Any]) ?? [:]
            putIfChanged(&compat, "per_app_state_memory", snapPerApp, baseDict: baseCompat)
            putIfChanged(&compat, "english_default_apps", snapEnApps, baseDict: baseCompat)
            s["app_compat"] = compat

            let baseAi = baseSnap["ai"] as? [String: Any]
            var ai = (s["ai"] as? [String: Any]) ?? [:]
            putIfChanged(&ai, "enabled", snapAiEnabled, baseDict: baseAi)
            putIfChanged(&ai, "timeout_ms", snapAiTimeout, baseDict: baseAi)
            putIfChanged(&ai, "model_name", snapAiModelName, baseDict: baseAi)
            putIfChanged(&ai, "send_context", snapAiSendContext, baseDict: baseAi)
            var clearedTok = false
            var committedOut: (url: String, token: String, origin: String, reqSeq: UInt64, editGen: UInt64)? = nil
            if let ov = overrideAi {
                let diskUrl = (ai["endpoint_url"] as? String) ?? ""
                let diskTok = (ai["api_token"] as? String) ?? ""
                let diskOrigin = Self.endpointOrigin(diskUrl)
                let newOrigin = Self.endpointOrigin(ov.url)
                let normToken: (String) -> String = { raw in
                    let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                    if t.count > 7, t.lowercased().hasPrefix("bearer ") {
                        return t.dropFirst(7).trimmingCharacters(in: .whitespacesAndNewlines)
                    }
                    return t
                }
                let normDiskTok = normToken(diskTok)
                var safeTok = ov.token
                let normSafeTok = normToken(safeTok)
                if !normSafeTok.isEmpty {
                    // X01: Strict full-origin (scheme://host:port) binding for non-empty boundOrigin AND
                    // forbid carrying ANY saved disk token (including sourceless diskOrigin=="") to a different origin!
                    let boundMismatch = !ov.boundOrigin.isEmpty && ov.boundOrigin != newOrigin
                    let diskOriginChangedSameTok = !normDiskTok.isEmpty && normSafeTok == normDiskTok && newOrigin != diskOrigin
                    if newOrigin.isEmpty || boundMismatch || diskOriginChangedSameTok {
                        safeTok = ""
                        clearedTok = true
                    }
                }
                ai["endpoint_url"] = ov.url
                ai["api_token"] = safeTok
                committedOut = (ov.url, safeTok, Self.bindableOrigin(ov.url), ov.reqSeq, ov.editGen)
            }
            s["ai"] = ai

            let baseSy = baseSnap["sync"] as? [String: Any]
            var sy = (s["sync"] as? [String: Any]) ?? [:]
            if forceWriteSync {
                sy["e2ee_sync_settings"] = snapSyncSettings
                sy["e2ee_sync_prefs"] = snapSyncPrefs
                sy["e2ee_sync_userdb"] = snapSyncUserdb
                sy["e2ee_mode"] = snapE2eeMode
                sy["e2ee_passphrase"] = snapE2eePass
                sy["e2ee_folder_path"] = snapE2eeFolder
                sy["e2ee_webdav_url"] = snapE2eeDavUrl
                sy["e2ee_webdav_username"] = snapE2eeDavUser
                sy["e2ee_webdav_password"] = snapE2eeDavPass
                sy["e2ee_lan_peer_url"] = snapE2eeLanUrl
                sy["allow_lan_http"] = snapE2eeLanHttp
                sy["allow_webdav_lan_http"] = snapE2eeDavLanHttp
            } else {
                putIfChanged(&sy, "e2ee_sync_settings", snapSyncSettings, baseDict: baseSy)
                putIfChanged(&sy, "e2ee_sync_prefs", snapSyncPrefs, baseDict: baseSy)
                putIfChanged(&sy, "e2ee_sync_userdb", snapSyncUserdb, baseDict: baseSy)
                putIfChanged(&sy, "e2ee_mode", snapE2eeMode, baseDict: baseSy)
                putIfChanged(&sy, "e2ee_passphrase", snapE2eePass, baseDict: baseSy)
                putIfChanged(&sy, "e2ee_folder_path", snapE2eeFolder, baseDict: baseSy)
                putIfChanged(&sy, "e2ee_webdav_url", snapE2eeDavUrl, baseDict: baseSy)
                putIfChanged(&sy, "e2ee_webdav_username", snapE2eeDavUser, baseDict: baseSy)
                putIfChanged(&sy, "e2ee_webdav_password", snapE2eeDavPass, baseDict: baseSy)
                putIfChanged(&sy, "e2ee_lan_peer_url", snapE2eeLanUrl, baseDict: baseSy)
                putIfChanged(&sy, "allow_lan_http", snapE2eeLanHttp, baseDict: baseSy)
                putIfChanged(&sy, "allow_webdav_lan_http", snapE2eeDavLanHttp, baseDict: baseSy)
            }
            s["sync"] = sy

            let saved = eng.updateSettingsDict(s)
            let authoritativeSnap = eng.settingsDict()
            // R7-03 + R7-09: ALWAYS synchronize queue-owned baseline with authoritative disk state immediately
            // on `settingsTxQueue` (on BOTH success AND failure!) so queued follow-ups compute exact diffs!
            Self.txBaseline.committed = authoritativeSnap
            DispatchQueue.main.async {
                if saved {
                    if thisGen == saveEnqueueGen {
                        loadedSettingsBaseline = authoritativeSnap
                    }
                    if let co = committedOut, co.reqSeq == aiSaveSeq {
                        committedAiUrl = co.url
                        committedAiToken = co.token
                        savedAiOrigin = co.origin
                        if co.editGen == aiDraftEditGen {
                            draftTokenBoundOrigin = co.origin
                            lastNormalizedDraftToken = co.token
                            if clearedTok {
                                draftAiToken = ""
                            }
                        }
                    }
                    NotificationCenter.default.post(
                        name: .xingYuSettingsDidChange,
                        object: nil,
                        userInfo: ["needsDiskReload": false]
                    )
                } else if thisGen == saveEnqueueGen {
                    // R7-09: Reload UI from authoritative disk state so UI never claims a failed revocation succeeded!
                    loadedSettingsBaseline = authoritativeSnap
                    loadFromEngine()
                }
                completion?(saved, clearedTok)
            }
        }
    }
}
