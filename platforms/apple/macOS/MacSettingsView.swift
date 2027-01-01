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
    @State private var emojiEnabled: Bool = true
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
    @State private var selectedExtraDictIds: Set<String> = []
    @State private var dictBusyId: String? = nil
    @State private var dictBatchBusy: Bool = false
    @State private var dictStatus: String = ""
    @State private var dictReloadFailed: Bool = false
    @State private var dictReloadRetrying: Bool = false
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
    @State private var autoUpdateApp: Bool = true
    @State private var appUpdateIntervalHours: Int = 8
    @State private var autoUpdateDicts: Bool = true
    @State private var autoUpdateModels: Bool = true
    @State private var modelUpdateBusy: Bool = false
    @State private var isLoading: Bool = false
    @State private var backupBusy: Bool = false
    @State private var resetStatus: String = ""
    // R5-06 + R6-07: Track the immediately preceding enqueued UI snapshot so rapid A->B->A toggles
    // diff against adjacent enqueued snapshots (and recalibrate from disk on save failure)!
    @State private var loadedSettingsBaseline: [String: Any] = [:]
    @State private var saveEnqueueGen: UInt64 = 0
    @State private var loadViewGen: UInt64 = 0
    @ObservedObject private var updater = MacUpdater.shared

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
        ("ai_trigger", "Tab", "composing", "AI 混输改写", "组词时触发（需先在「AI 与应用」中启用）"),
        ("toggle_tw", "Ctrl+Shift+F", "global", "台湾正体中文", "快速切换简体与台湾正体字形"),
        ("toggle_ja", "Ctrl+Shift+J", "global", "日语模式", "切换日语输入，组词时支持 F6–F10 假名与全半角转换"),
        ("accent_picker", "Ctrl+Shift+'", "global", "欧洲变音字母", "呼出 é / è / ç / ñ / ü 等变音字母面板"),
        ("toggle_name_mode", "Ctrl+Shift+R", "global", "人名模式", "优先匹配姓氏与人名用字"),
        ("toggle_radical", "Shift+U", "idle_cn", "拆字与笔画反查", "中文空闲时按部首或笔画反查生僻字"),
        ("kaomoji", "Ctrl+Shift+E", "global", "颜文字面板", "快速插入常用颜文字"),
        ("toggle_chaifen", "Ctrl+C", "composing", "拆字提示", "组词时临时展开或收起拆字提示"),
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
            Section("输入方案与初始状态") {
                Picker("拼音模式", selection: $inputMode) {
                    Text("全拼").tag("quanpin")
                    Text("双拼").tag("shuangpin")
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
                    Toggle("双拼展开全拼提示", isOn: $fullPinyinPreedit)
                        .onChange(of: fullPinyinPreedit) { _ in persistSettings() }
                    if shuangpinScheme == "xiaohe" {
                        Toggle("小鹤双拼辅码筛选（大写或 / 触发）", isOn: $xiaoheAuxEnabled)
                            .onChange(of: xiaoheAuxEnabled) { _ in persistSettings() }
                    }
                }

                Picker("每页候选词数量", selection: $pageSize) {
                    Text("5 个").tag(5)
                    Text("7 个").tag(7)
                    Text("9 个").tag(9)
                }
                .pickerStyle(.segmented)
                .onChange(of: pageSize) { _ in persistSettings() }

                Picker("默认语言", selection: $schemaId) {
                    Text("简体中文").tag("wanxiang_pro")
                    Text("台湾正体中文").tag("wanxiang_pro_tw")
                    Text("日语").tag("jaroomaji")
                }
                .onChange(of: schemaId) { _ in persistSettings() }

                Toggle("启动时默认中文", isOn: $initialChinese)
                    .onChange(of: initialChinese) { _ in persistSettings() }
                Toggle("默认英文半角标点", isOn: $asciiPunctDefault)
                    .onChange(of: asciiPunctDefault) { _ in persistSettings() }
                Toggle("默认全角字符", isOn: $fullShapeDefault)
                    .onChange(of: fullShapeDefault) { _ in persistSettings() }
            }

            Section("输入习惯与标点") {
                Toggle("默认展开拆字提示", isOn: $chaifenDefaultOn)
                    .onChange(of: chaifenDefaultOn) { _ in persistSettings() }
                Toggle("显示 Emoji 候选", isOn: $emojiEnabled)
                    .onChange(of: emojiEnabled) { _ in persistSettings() }
                Toggle("数字后使用英文标点（如 3.14、12:30）", isOn: $smartPunct)
                    .onChange(of: smartPunct) { _ in persistSettings() }
                Toggle("中文括号与引号成对补全", isOn: $pairCompletion)
                    .onChange(of: pairCompletion) { _ in persistSettings() }
                Toggle("网址与邮箱自动识别", isOn: $urlEmailCompletion)
                    .onChange(of: urlEmailCompletion) { _ in persistSettings() }
            }

            Section("模糊音") {
                Toggle("启用模糊音", isOn: $fuzzyEnabled)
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
                    Text("Shift").tag("shift")
                    Text("仅左 Shift").tag("lshift")
                    Text("仅右 Shift").tag("rshift")
                    Text("Control 轻触").tag("ctrl")
                    Text("禁用").tag("none")
                }
                .onChange(of: cnEnSwitch) { _ in persistSettings() }

                Toggle("切英文时将已输入编码上屏", isOn: $shiftCommitAscii)
                    .onChange(of: shiftCommitAscii) { _ in persistSettings() }

                Picker("组词时 Enter 键行为", selection: $enterKeyBehavior) {
                    Text("上屏原始编码").tag("commit_raw")
                    Text("上屏第一候选词").tag("commit_first")
                    Text("清空编码").tag("clear")
                }
                .onChange(of: enterKeyBehavior) { _ in persistSettings() }
            }

            Section("翻页、以词定字与快捷选词") {
                Toggle("逗号 / 句号（, .）翻页", isOn: $pageCommaPeriod)
                    .onChange(of: pageCommaPeriod) { _ in persistSettings() }
                Toggle("减号 / 等号（- =）翻页", isOn: $pageMinusEqual)
                    .onChange(of: pageMinusEqual) { _ in persistSettings() }
                Toggle("方括号（[ ]）以词定字（取首字 / 尾字）", isOn: $partialCommitBrackets)
                    .onChange(of: partialCommitBrackets) { _ in persistSettings() }
                Toggle("方括号（[ ]）翻页（需关闭以词定字）", isOn: $pageBrackets)
                    .disabled(partialCommitBrackets)
                    .onChange(of: pageBrackets) { _ in persistSettings() }
                Toggle("候选栏滚轮翻页", isOn: $pageMouseWheel)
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
                    Text("输入 v + 数字或算式可转换大写金额、日期、罗马数字及计算结果。")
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
                                    hotkeyError = "无法恢复默认：\(spec.def)（\(spec.title)）与「基础离线听写」冲突"
                                    return
                                }
                                if let va = vaCanon, va == defCanon {
                                    hotkeyError = "无法恢复默认：\(spec.def)（\(spec.title)）与「AI 语音听写」冲突"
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
                Text("功能快捷键（点击录制，Backspace 禁用，Esc 取消）")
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
                    hotkeyError = "快捷键 \(formatted) 与「基础离线听写」冲突，请换一个组合键"
                    return nil
                }
                if vaCanon == fc {
                    hotkeyError = "快捷键 \(formatted) 与「AI 语音听写」冲突，请换一个组合键"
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
                GroupBox("主题模式与候选栏布局") {
                    VStack(alignment: .leading, spacing: 10) {
                        Toggle("跟随系统深浅色外观", isOn: $followSystemTheme)
                            .onChange(of: followSystemTheme) { _ in persistSettings() }
                        if followSystemTheme {
                            Picker("深色外观主题", selection: $darkThemeId) {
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
                            Toggle("悬停操作条", isOn: $hoverToolbarEnabled)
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

                VStack(alignment: .leading, spacing: 2) {
                    Text("内置主题皮肤").font(.headline)
                    if followSystemTheme {
                        Text("已启用深浅色自动跟随；在深色外观下选择浅色皮肤将切换为固定主题。")
                            .font(.caption)
                            .foregroundColor(.secondary)
                    }
                }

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
            Section("端到端加密同步") {
                Picker("同步方式", selection: $e2eeMode) {
                    Text("关闭").tag("off")
                    Text("同步文件夹").tag("folder")
                    Text("WebDAV").tag("webdav")
                    Text("局域网").tag("lan")
                }
                .pickerStyle(.segmented)
                .disabled(e2eeBusy || backupBusy || isLoading)
                .onChange(of: e2eeMode) { _ in persistSettings() }

                if e2eeMode != "off" {
                    SecureField("加密口令（各设备填写相同口令，仅存于本机）", text: $e2eePassphrase)
                    if e2eeMode == "folder" {
                        HStack(spacing: 8) {
                            TextField("本地同步文件夹路径（如 iCloud Drive 或 OneDrive 目录）", text: $e2eeFolderPath)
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
                        TextField("WebDAV 地址（如 https://dav.example.com/dav/XingYu）", text: $e2eeWebdavUrl)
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
                                        ? "WebDAV 地址已清空，已清除旧凭据。"
                                        : "WebDAV 站点已变更，已清除旧凭据，请重新填写。"
                                }
                                savedWebdavOrigin = nextOrigin
                            }
                        HStack(spacing: 8) {
                            TextField("用户名", text: $e2eeWebdavUser)
                            SecureField("密码（含凭据时需使用 HTTPS）", text: $e2eeWebdavPass)
                        }
                        Toggle("允许局域网匿名 HTTP（填写凭据时仍要求 HTTPS）", isOn: $e2eeAllowWebdavLanHttp)
                            .onChange(of: e2eeAllowWebdavLanHttp) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    } else if e2eeMode == "lan" {
                        TextField("局域网节点地址（如 http://192.168.1.10:37890）", text: $e2eeLanPeerUrl)
                        Toggle("允许局域网 HTTP 传输", isOn: $e2eeAllowLanHttp)
                            .onChange(of: e2eeAllowLanHttp) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    }
                    Toggle("同步输入方案与外观设置", isOn: $syncSettings)
                        .onChange(of: syncSettings) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    Toggle("同步置顶、删词偏好与自定义短语", isOn: $syncPrefs)
                        .onChange(of: syncPrefs) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    Toggle("同步个人词频与学习记录", isOn: $syncUserdb)
                        .onChange(of: syncUserdb) { _ in XingYuEngine.bumpE2eeAuthRev(); persistSettings() }
                    HStack(spacing: 10) {
                        Button(e2eeBusy ? "同步中…" : "保存并立即同步") {
                            runMacE2eeSync()
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(e2eeBusy || backupBusy || isLoading)
                        if e2eeMode == "webdav" {
                            Button("测试连接") {
                                testMacE2eeWebdav()
                            }
                            .disabled(e2eeBusy || backupBusy || isLoading)
                        }
                    }
                    if !e2eeStatus.isEmpty {
                        Text(e2eeStatus).font(.footnote).foregroundColor(.secondary)
                    }
                }
                Text("端到端本地加密，无需账号，按需手动触发双向同步。API 密钥与同步凭据仅存于本机。")
                    .font(.caption)
                    .foregroundColor(.secondary)
            }

            Section("数据备份与恢复") {
                HStack(spacing: 10) {
                    Button("导出个人备份") { exportPersonalBackup() }
                        .buttonStyle(.borderedProminent)
                        .disabled(backupBusy)
                    Button("导入个人备份") { importPersonalBackup(replaceSettings: true) }
                        .disabled(backupBusy)
                    Button("导入 Rime 词频") { importLegacyMacRime() }
                        .disabled(backupBusy)
                    Spacer()
                    Button("在访达中打开数据目录") {
                        NSWorkspace.shared.open(XingYuSharedStorage.hostPrimaryDirectory())
                    }
                }
                if !backupStatus.isEmpty {
                    Text(backupStatus)
                        .font(.footnote)
                        .foregroundColor(.secondary)
                }
                Text("备份文件包含输入设置、自定义短语、候选偏好与个人词频，可跨设备导入恢复。")
                    .font(.caption)
                    .foregroundColor(.secondary)
            }

            Section("自定义短语") {
                HStack(spacing: 8) {
                    TextField("编码（如 rq）", text: $newPhraseAbbr)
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
                Text("支持时间变量：$year、$month、$day、$hour、$minute、$weekday")
                    .font(.caption)
                    .foregroundColor(.secondary)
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

            Section("候选词偏好（\(activePrefs.count) 条）") {
                HStack(spacing: 8) {
                    TextField("编码（如 nihao）", text: $newPrefCode).frame(width: 120)
                    TextField("词条（如 你好）", text: $newPrefWord)
                    Button("置顶") { applyManualPref(action: "pin") }
                    Button("隐藏") { applyManualPref(action: "delete") }
                }
                if activePrefs.isEmpty {
                    Text("暂无置顶或隐藏记录，组词时悬停候选词也可快捷操作。")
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
                            Text(kind == "Delete" ? "已隐藏" : "置顶")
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

            Section("个人学习记录") {
                let lw = (evoStats["learned_words"] as? Int) ?? 0
                let lb = (evoStats["learned_bigrams"] as? Int) ?? 0
                let sp = (evoStats["synthesized_phrases"] as? Int) ?? 0
                let cr = (evoStats["correction_rules"] as? Int) ?? 0
                let aa = (evoStats["adapted_apps"] as? Int) ?? 0
                Text("常用词 \(lw) · 词组联想 \(lb) · 新词 \(sp) · 纠错 \(cr) · 应用适配 \(aa)")
                    .font(.subheadline)
                Text("输入法自动在本地记忆常用词频与搭配，自动过滤密码、数字及敏感字段。")
                    .font(.caption)
                    .foregroundColor(.secondary)
                HStack(spacing: 8) {
                    TextField("输入要遗忘的词条", text: $forgetWordInput)
                    Button("遗忘该词") {
                        let w = forgetWordInput.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !w.isEmpty else { return }
                        Self.settingsTxQueue.async {
                            let ok = engine.forgetLearnedWord(w)
                            let fresh = engine.selfEvolutionStatsDict()
                            DispatchQueue.main.async {
                                evoStats = fresh
                                forgetWordInput = ""
                                evoStatus = ok ? "已遗忘「\(w)」" : "遗忘失败"
                            }
                        }
                    }
                    Button("清空学习记录") {
                        Self.settingsTxQueue.async {
                            let ok = engine.clearLearnedData()
                            let fresh = engine.selfEvolutionStatsDict()
                            DispatchQueue.main.async {
                                evoStats = fresh
                                evoStatus = ok ? "已清空所有本地学习记录" : "清空失败"
                            }
                        }
                    }
                    .foregroundColor(.red)
                }
                if !evoStatus.isEmpty {
                    Text(evoStatus).font(.footnote).foregroundColor(.secondary)
                }
            }

            Section("扩展词库") {
                Toggle("启用扩展词库", isOn: $useExtendedDicts)
                    .onChange(of: useExtendedDicts) { _ in
                        persistSettingsAsync(overrideAi: nil) { _, _ in
                            refreshExtraDicts()
                        }
                    }
                HStack(spacing: 8) {
                    Button("导入本地词库 (.dict.yaml / .txt / .tsv)") { pickAndImportCustomDict() }
                        .disabled(dictBusyId != nil || dictBatchBusy || dictReloadRetrying)
                    Button(dictBatchBusy ? "更新中…" : "更新已装词库") {
                        updateInstalledExtraDictsNow(onlyIds: [])
                    }
                    .disabled(dictBusyId != nil || dictBatchBusy || dictReloadRetrying)
                    Spacer()
                    Text("已导入 \(customItems.count) 套").font(.caption).foregroundColor(.secondary)
                }
                HStack(spacing: 8) {
                    Button("全选") {
                        selectedExtraDictIds = Set(extraDicts.compactMap { $0["id"] as? String }.filter { !$0.isEmpty })
                    }
                    .controlSize(.small)
                    .disabled(dictBusyId != nil || dictBatchBusy || dictReloadRetrying || extraDicts.isEmpty)
                    Button("取消全选") {
                        selectedExtraDictIds.removeAll()
                    }
                    .controlSize(.small)
                    .disabled(dictBusyId != nil || dictBatchBusy || dictReloadRetrying || selectedExtraDictIds.isEmpty)
                    Text("已选 \(selectedExtraDictIds.count) 项")
                        .font(.caption)
                        .foregroundColor(.secondary)
                    Spacer()
                    Button("批量下载") { batchDownloadSelectedExtraDicts() }
                        .controlSize(.small)
                        .disabled(dictBusyId != nil || dictBatchBusy || dictReloadRetrying || selectedExtraDictIds.isEmpty)
                    Button("批量更新") { batchUpdateSelectedExtraDicts() }
                        .controlSize(.small)
                        .disabled(dictBusyId != nil || dictBatchBusy || dictReloadRetrying || selectedExtraDictIds.isEmpty)
                    Button("批量卸载") { batchRemoveSelectedExtraDicts() }
                        .controlSize(.small)
                        .foregroundColor(.red)
                        .disabled(dictBusyId != nil || dictBatchBusy || dictReloadRetrying || selectedExtraDictIds.isEmpty)
                }
                if !dictStatus.isEmpty || dictReloadFailed {
                    HStack(spacing: 8) {
                        Text(dictStatus.isEmpty ? "词库已写入磁盘，但热重载失败，请点击重试重载。" : dictStatus)
                            .font(.footnote)
                            .foregroundColor(dictReloadFailed ? .red : .secondary)
                        if dictReloadFailed {
                            Spacer()
                            Button(dictReloadRetrying ? "重载中…" : "重试重载") {
                                retryDictDiskReload()
                            }
                            .controlSize(.small)
                            .disabled(dictReloadRetrying || dictBatchBusy || dictBusyId != nil)
                        }
                    }
                }
                ForEach(Array(customItems.enumerated()), id: \.offset) { _, item in extraDictRow(item) }
            }

            Section("万象专业词库（\(wanxiangItems.count) 套）") {
                ForEach(Array(wanxiangItems.enumerated()), id: \.offset) { _, item in extraDictRow(item) }
            }
            Section("百科词库（\(zhwikiItems.count) 套）") {
                ForEach(Array(zhwikiItems.enumerated()), id: \.offset) { _, item in extraDictRow(item) }
            }
            Section("清华开放中文词库 THUOCL（\(thuoclItems.count) 套）") {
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
            Toggle("", isOn: Binding(
                get: { selectedExtraDictIds.contains(id) },
                set: { checked in
                    if checked { selectedExtraDictIds.insert(id) } else { selectedExtraDictIds.remove(id) }
                }
            ))
            .toggleStyle(.checkbox)
            .labelsHidden()
            .disabled(dictBusyId != nil || dictBatchBusy)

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
                .disabled(dictBusyId != nil || dictBatchBusy)
                Button(isCustom ? "删除" : "卸载") {
                    removeExtraDict(id: id, name: name)
                }
                .foregroundColor(.red)
                .disabled(dictBusyId != nil || dictBatchBusy)
            } else {
                Button("下载安装") {
                    installExtraDict(id: id, name: name)
                }
                .disabled(dictBusyId != nil || dictBatchBusy)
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
                            localAiNotice = warning.isEmpty ? "本机 AI 已在端口 \(port) 启动，但接口配置在部署期间发生变更，已保留新配置。" : warning
                        } else {
                            localAiNotice = "已启用「\(name)」（\(backend)），组词时按 Tab 即可使用 AI 混输。"
                            loadFromEngine()
                            NotificationCenter.default.post(
                                name: .xingYuSettingsDidChange,
                                object: nil,
                                userInfo: ["needsDiskReload": true]
                            )
                        }
                    } else {
                        let err = (res["error"] as? String) ?? "未知错误"
                        localAiNotice = err.contains("取消") ? "已取消下载（已完成进度已保留，可随时续传）" : "部署失败：\(err)"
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
            Section("本机离线 AI") {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(ramGb > 0
                             ? "本机硬件：内存 \(String(format: "%.1f", ramGb)) GB · \(gpuName)"
                             : "正在检测本机硬件…")
                            .font(.subheadline.weight(.semibold))
                        Text("推理引擎：\(runtimeInstalled ? "已就绪" : "首次部署自动安装") · 占用空间 \(fmtBytes(totalDisk)) · 状态：\(serverRunning && serverHealthy ? "运行中 (\(serverBackend))" : "未运行")")
                            .font(.caption)
                            .foregroundColor(.secondary)
                    }
                    Spacer()
                    Button(modelUpdateBusy ? "检查中…" : "检查模型更新") {
                        updateInstalledModelsNow()
                    }
                    .disabled(taskBusy || modelUpdateBusy || aiBusy)
                    Button("刷新") { refreshLocalAiStatus() }
                        .disabled(taskBusy || modelUpdateBusy)
                }

                Picker("下载源", selection: $localAiMirrorMode) {
                    Text("自动选择镜像源").tag("auto")
                    Text("Hugging Face 官方源").tag("hf")
                }
                .disabled(taskBusy)

                Picker("推理加速", selection: $localAiGpuMode) {
                    Text("自动（Metal 加速）").tag("auto")
                    Text("仅 CPU").tag("cpu")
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
                        .foregroundColor(localAiNotice.hasPrefix("失败") || localAiNotice.contains("失败") ? .red : .secondary)
                }

                if serverRunning || runtimeInstalled {
                    HStack(spacing: 10) {
                        if serverRunning {
                            Button("停止服务") {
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
                                                    ? "已停止本机 AI 服务并关闭关联接口配置。"
                                                    : "已停止本机 AI 服务并释放内存。"
                                                if dis {
                                                    loadFromEngine()
                                                    NotificationCenter.default.post(
                                                        name: .xingYuSettingsDidChange,
                                                        object: nil,
                                                        userInfo: ["needsDiskReload": true]
                                                    )
                                                }
                                            } else {
                                                localAiNotice = "停止失败：\((res["error"] as? String) ?? "未知错误")"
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
                                                localAiNotice = "已卸载推理引擎，释放 \(fmtBytes(freed))（已下载模型已保留\(dis ? "，已停用关联接口" : "")）。"
                                                if dis {
                                                    loadFromEngine()
                                                    NotificationCenter.default.post(
                                                        name: .xingYuSettingsDidChange,
                                                        object: nil,
                                                        userInfo: ["needsDiskReload": true]
                                                    )
                                                }
                                            } else {
                                                localAiNotice = "卸载失败：\((res["error"] as? String) ?? "未知错误")"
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
                        Text("本地转换测试（\(activeModelId)）")
                            .font(.caption.weight(.semibold))
                        HStack {
                            TextField("输入拼音或中英日混输示例", text: $localAiSample)
                            Button(localAiTestBusy ? "测试中…" : "测试转换") {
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
                                            localAiTestText = "[\(ms) ms] \(txt)"
                                        } else {
                                            localAiTestText = "测试失败：\((res["error"] as? String) ?? "未知错误")"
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
                                                    localAiNotice = "已删除「\(name)」，释放 \(fmtBytes(freed))\(dis ? "（已停用关联接口）" : "")。"
                                                    if dis {
                                                        loadFromEngine()
                                                        NotificationCenter.default.post(
                                                            name: .xingYuSettingsDidChange,
                                                            object: nil,
                                                            userInfo: ["needsDiskReload": true]
                                                        )
                                                    }
                                                } else {
                                                    localAiNotice = "删除失败：\((res["error"] as? String) ?? "未知错误")"
                                                }
                                            }
                                        }
                                    }
                                }
                                .foregroundColor(.red)
                                .disabled(taskBusy || aiBusy)
                            }
                            Button(active ? "运行中" : (installed ? "启动" : "下载并部署 (\(fmtBytes(sizeBytes)))")) {
                                guard !aiBusy else { return }
                                deployLocalAiModel(mid)
                            }
                            .disabled(taskBusy || aiBusy || active || !runtimeSupported)
                        }
                        Text("支持语种：\(langs) ｜ 建议配置：\(hwSum)")
                            .font(.caption2)
                            .foregroundColor(.secondary)
                        Text("磁盘空间：\(diskSum) ｜ 运行内存：约 \(String(format: "%.1f–%.1f", ramMin, ramRec)) GB · \(speedHint)")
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

            Section("AI 混输接口") {
                Toggle("启用 Tab 键触发 AI 混输", isOn: $aiEnabled)
                    .disabled(aiBusy || taskBusy)
                    .onChange(of: aiEnabled) { _ in persistSettings() }
                TextField("接口地址（兼容 OpenAI / Ollama / 星语网关）", text: $draftAiUrl)
                    .disabled(aiBusy || taskBusy)
                    .onChange(of: draftAiUrl) { _ in
                        if !isLoading { aiDraftEditGen &+= 1 }
                    }
                TextField("模型名称（如 qwen2.5:7b）", text: $aiModelName)
                    .disabled(aiBusy || taskBusy)
                    .onChange(of: aiModelName) { _ in persistSettings() }
                SecureField("API 密钥（仅存于本机）", text: $draftAiToken)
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
                Toggle("附带最近上文以提升语义准确度", isOn: $aiSendContext)
                    .disabled(aiBusy || taskBusy)
                    .onChange(of: aiSendContext) { _ in persistSettings() }
                HStack {
                    Text("超时上限 \(Int(aiTimeoutMs)) ms").frame(width: 130, alignment: .leading)
                    Slider(value: $aiTimeoutMs, in: 1500...20000, step: 500)
                        .disabled(aiBusy || taskBusy)
                        .onChange(of: aiTimeoutMs) { _ in persistSettings() }
                }
                HStack {
                    Button("保存配置") {
                        saveAiDraftWithOriginGuard(holdBusyOnSuccess: false) { ok, msg in
                            aiHealthText = msg ?? (ok ? "配置已保存" : "保存失败")
                        }
                    }
                    .disabled(aiBusy || taskBusy)
                    Button("测试连接") {
                        saveAiDraftWithOriginGuard(holdBusyOnSuccess: true) { ok, msg in
                            guard ok else {
                                aiBusy = false
                                aiHealthText = msg ?? "保存失败，已中止测试"
                                return
                            }
                            aiHealthText = "正在测试连接…"
                            DispatchQueue.global(qos: .userInitiated).async {
                                let rep = engine.aiHealth()
                                let reachable = (rep["reachable"] as? Bool) ?? false
                                let ms = (rep["latency_ms"] as? Int) ?? 0
                                let detail = (rep["detail"] as? String) ?? ""
                                DispatchQueue.main.async {
                                    aiBusy = false
                                    aiHealthText = reachable ? "连接正常 · \(ms) ms" : "连接失败：\(detail)"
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

            Section("应用兼容性") {
                Toggle("按应用记住中英文状态", isOn: $perAppStateMemory)
                    .onChange(of: perAppStateMemory) { _ in persistSettings() }
                HStack {
                    TextField("默认英文应用的 Bundle ID（如 com.apple.Terminal）", text: $newEnglishApp)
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
            Section("软件更新") {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text("星语输入法")
                            .font(.headline)
                        Text("\(studioCreditLabel) · 版本 v\(updater.currentVersion)")
                            .font(.caption)
                            .foregroundColor(.secondary)
                    }
                    Spacer()
                    Button(updater.isBusy ? "检查中…" : "检查更新") {
                        updater.checkForUpdates()
                    }
                    .disabled(updater.isBusy)
                }

                if let info = updater.updateInfo, info.hasUpdate {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 10) {
                            Text("新版本 v\(info.latestVersion)").font(.subheadline.bold())
                            Button("下载并安装更新") { updater.downloadAndInstallUpdate() }
                                .buttonStyle(.borderedProminent)
                                .disabled(updater.isBusy)
                            if let url = URL(string: info.releaseUrl) {
                                Link("查看更新日志", destination: url).font(.caption)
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

            Section("自动更新") {
                Toggle("自动检查并安装软件更新（每 8 小时）", isOn: $autoUpdateApp)
                    .onChange(of: autoUpdateApp) { enabled in
                        guard !isLoading else { return }
                        MacUpdater.shared.setAutoUpdateAppPreference(enabled)
                        persistSettings()
                    }
                Toggle("每天自动更新已安装词库", isOn: $autoUpdateDicts)
                    .onChange(of: autoUpdateDicts) { _ in persistSettings() }
                Toggle("每天自动更新已安装模型", isOn: $autoUpdateModels)
                    .onChange(of: autoUpdateModels) { _ in persistSettings() }
            }

            Section("数据目录与重置") {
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

            Section("隐私与许可") {
                Text("• 版权所有：\(studioCreditLabel) · Copyright © 2026 Wanyan Su。\n• 本地优先、零遥测：核心打字、词库联想、个人词频与基础语音识别 100% 在本机离线运行，绝不上传任何按键或输入内容，密码栏自动完全隔离。\n• 可选的自动更新检查（软件更新、已安装词库与桌面端模型）默认开启以保持组件安全最新，您可随时在上方「自动更新」中全部关闭以实现零后台网络流量；在线 AI 与跨设备加密同步默认关闭，仅在您主动启用时发起网络请求。\n• 本软件采用 Apache-2.0 开源协议发布，详见随附的 LICENSE、PRIVACY.md 与 THIRD_PARTY_NOTICES.md。")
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
            emojiEnabled = (inp["emoji_enabled"] as? Bool) ?? true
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
        if let adv = s["advanced"] as? [String: Any] {
            autoUpdateApp = (adv["auto_update_app"] as? Bool) ?? true
            appUpdateIntervalHours = max(1, min(168, (adv["app_update_interval_hours"] as? Int) ?? 8))
            autoUpdateDicts = (adv["auto_update_dicts"] as? Bool) ?? true
            autoUpdateModels = (adv["auto_update_models"] as? Bool) ?? true
        } else {
            autoUpdateApp = true
            appUpdateIntervalHours = 8
            autoUpdateDicts = true
            autoUpdateModels = true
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
        e2eeStatus = "正在同步…"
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
                    e2eeStatus = "同步配置已变更，已中止旧同步请求"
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
                    e2eeStatus = "保存同步配置失败，已取消同步"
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
                let err = (prep["error"] as? String) ?? "准备同步失败"
                DispatchQueue.main.async {
                    e2eeBusy = false
                    e2eeStatus = "同步失败：\(err)"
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
                        e2eeStatus = "同步失败：\(err)"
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
                        e2eeStatus = ok ? msg : errDetail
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
        e2eeStatus = "正在测试 WebDAV 连接…"
        let expectedUrl = e2eeWebdavUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let enqueueAuthRev = XingYuEngine.currentE2eeAuthRev()
        let eng = engine
        // R7-03: Force atomic write of complete sync tuple (URL + credentials + HTTP consent) and verify
        // live disk URL matches `expectedUrl` before dispatching OPTIONS so creds NEVER leak to a stale URL!
        persistSettingsAsync(forceWriteSync: true, completion: { saved, _ in
            guard saved else {
                DispatchQueue.main.async {
                    e2eeBusy = false
                    e2eeStatus = "保存 WebDAV 配置失败，已取消测试"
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
                        e2eeStatus = "目标地址已变更，已取消连接测试"
                    }
                    return
                }
                Self.e2eeNetQueue.async {
                    let res = eng.testE2eeWebdav(expectedManualRev: enqueueAuthRev)
                    let ok = (res["ok"] as? Bool) == true
                    let msg = (res["message"] as? String) ?? (res["error"] as? String) ?? ""
                    DispatchQueue.main.async {
                        e2eeBusy = false
                        e2eeStatus = ok ? msg : "连接失败：\(msg)"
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
                    backupStatus = "导出失败"
                }
                return
            }
            do {
                try data.write(to: dst, options: .atomic)
                DispatchQueue.main.async {
                    backupBusy = false
                    backupStatus = "已导出备份至 \(dst.lastPathComponent)"
                }
            } catch {
                DispatchQueue.main.async {
                    backupBusy = false
                    backupStatus = "写入失败：\(error.localizedDescription)"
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
                        backupStatus = "备份文件超过 16 MB 限制"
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
                        let note = missing.isEmpty ? "" : "，另有 \(missing.count) 套扩展词库可按需下载"
                        backupStatus = "导入完成：已合并 \(p) 条偏好、\(f) 条词频、\(ph) 条短语\(note)"
                        NotificationCenter.default.post(name: .xingYuSettingsDidChange, object: nil, userInfo: ["needsDiskReload": false])
                        loadFromEngine(clearBackupBusy: true)
                    } else {
                        backupBusy = false
                        backupStatus = "导入失败：\((res["error"] as? String) ?? "未知错误")"
                    }
                }
            } catch {
                DispatchQueue.main.async {
                    backupBusy = false
                    backupStatus = "读取失败：\(error.localizedDescription)"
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
                    backupStatus = "已从 ~/Library/Rime 导入 \(count) 条词频与偏好"
                    refreshActivePrefs()
                } else {
                    backupStatus = "导入 Rime 词频失败"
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
        dictStatus = nextEnabled ? "已启用「\(name)」" : "已停用「\(name)」"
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
                    dictStatus = "已安装并启用「\(name)」"
                    loadFromEngine()
                } else {
                    dictStatus = "安装失败：\((res["error"] as? String) ?? "未知错误")"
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
                    dictStatus = "已移除「\(name)」"
                    loadFromEngine()
                } else {
                    dictStatus = "移除失败：\((res["error"] as? String) ?? "未知错误")"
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
                    dictStatus = "已导入「\(url.lastPathComponent)」"
                    loadFromEngine()
                } else {
                    dictStatus = "导入失败：\((res["error"] as? String) ?? "未知错误")"
                }
            }
        }
    }

    private func retryDictDiskReload() {
        guard !dictReloadRetrying, !dictBatchBusy, dictBusyId == nil else { return }
        dictReloadRetrying = true
        dictStatus = "正在从磁盘重新加载扩展词库…"
        let eng = engine
        Self.settingsTxQueue.async {
            // MAC03: Actually perform disk reload on sharedEngine (never skip reload on retry!).
            let reloaded = eng.reloadSettings()
            let freshList = eng.listExtraDicts()
            if reloaded {
                Self.txBaseline.committed = eng.settingsDict()
            }
            DispatchQueue.main.async {
                dictReloadRetrying = false
                extraDicts = freshList
                if reloaded {
                    dictReloadFailed = false
                    dictStatus = "已从磁盘重新加载扩展词库"
                    // `eng.reloadSettings()` already reloaded `AppDelegate.sharedEngine` from disk above;
                    // notify observers to refresh cached flags/skin/voice state.
                    NotificationCenter.default.post(
                        name: .xingYuSettingsDidChange,
                        object: nil,
                        userInfo: ["needsDiskReload": false]
                    )
                } else {
                    dictReloadFailed = true
                    dictStatus = "重试重载词库仍失败，请检查词库文件或重新切换输入法"
                }
            }
        }
    }

    private func updateInstalledExtraDictsNow(onlyIds: [String]) {
        guard !dictBatchBusy, !dictReloadRetrying, dictBusyId == nil else { return }
        dictBatchBusy = true
        dictStatus = onlyIds.isEmpty ? "正在检查并更新已安装官方词库…" : "正在检查并更新所选 \(onlyIds.count) 套官方词库…"
        let csv = onlyIds.joined(separator: ",")
        let eng = engine
        DispatchQueue.global(qos: .userInitiated).async {
            let res = eng.updateInstalledExtraDicts(onlyIdsCsv: csv)
            let ok = (res["ok"] as? Bool) == true
            let reloadFailed = (res["reload_failed"] as? Bool) ?? false
            let errMsg = ((res["error"] as? String) ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let report = (res["report"] as? [String: Any]) ?? [:]
            let checked = (report["checked"] as? Int) ?? 0
            let updated = (report["updated"] as? Int) ?? 0
            let upToDate = (report["up_to_date"] as? Int) ?? 0
            let failed = (report["failed"] as? Int) ?? 0
            let reportSummary = ((report["summary"] as? String) ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let summary: String
            if !reportSummary.isEmpty {
                summary = reportSummary
            } else if checked == 0 {
                summary = "当前未安装可更新的官方扩展词库"
            } else if failed > 0 && updated == 0 && upToDate == 0 {
                summary = "检查 \(checked) 套词库均失败，请检查网络连接"
            } else if failed > 0 {
                summary = "已更新 \(updated) 套，\(upToDate) 套最新，\(failed) 套失败"
            } else if updated > 0 {
                summary = "已更新 \(updated) 套词库，\(upToDate) 套已是最新"
            } else {
                summary = "全部 \(upToDate) 套已安装词库均为最新"
            }
            let allFailed = !ok || (checked > 0 && failed == checked && updated == 0)
            let freshList = eng.listExtraDicts()
            DispatchQueue.main.async {
                dictBatchBusy = false
                extraDicts = freshList
                if reloadFailed {
                    // MAC03: Surface reload failure error with priority (never hide behind a success summary!)
                    dictReloadFailed = true
                    let reloadErr = !errMsg.isEmpty ? errMsg : "词库已写入磁盘，但热重载失败"
                    dictStatus = !reportSummary.isEmpty
                        ? "重载失败：\(reloadErr)（\(reportSummary)）"
                        : "重载失败：\(reloadErr)"
                } else if allFailed {
                    let detail = !errMsg.isEmpty ? errMsg : summary
                    dictStatus = "更新失败：\(detail)"
                } else if failed > 0 {
                    dictStatus = "部分更新失败：\(summary)"
                } else {
                    if updated > 0 {
                        dictReloadFailed = false
                    }
                    dictStatus = summary
                }
                if updated > 0 && !reloadFailed {
                    NotificationCenter.default.post(
                        name: .xingYuSettingsDidChange,
                        object: nil,
                        userInfo: ["needsDiskReload": false]
                    )
                }
            }
        }
    }

    private func batchDownloadSelectedExtraDicts() {
        guard !dictBatchBusy, dictBusyId == nil else { return }
        let targets: [(id: String, name: String)] = extraDicts.compactMap { item in
            guard let id = item["id"] as? String, selectedExtraDictIds.contains(id) else { return nil }
            let installed = (item["installed"] as? Bool) ?? false
            let isCustom = (item["is_custom"] as? Bool) ?? false
            guard !installed && !isCustom else { return nil }
            return (id, (item["name"] as? String) ?? id)
        }
        guard !targets.isEmpty else {
            dictStatus = "请先勾选尚未安装的官方扩展词库"
            return
        }
        dictBatchBusy = true
        dictStatus = "正在批量下载 \(targets.count) 套词库…"
        let eng = engine
        Self.settingsTxQueue.async {
            var okCnt = 0
            var failMsgs: [String] = []
            for (idx, t) in targets.enumerated() {
                DispatchQueue.main.async {
                    dictStatus = "正在下载「\(t.name)」(\(idx + 1)/\(targets.count))…"
                }
                let res = eng.installExtraDict(t.id)
                if (res["ok"] as? Bool) == true {
                    okCnt += 1
                } else {
                    failMsgs.append("\(t.name)：\((res["error"] as? String) ?? "失败")")
                }
            }
            let freshList = eng.listExtraDicts()
            DispatchQueue.main.async {
                dictBatchBusy = false
                extraDicts = freshList
                if failMsgs.isEmpty {
                    dictStatus = "已批量安装 \(okCnt) 套词库"
                } else {
                    dictStatus = "批量下载完成：成功 \(okCnt) 套，失败 \(failMsgs.count) 套（\(failMsgs.prefix(2).joined(separator: "；"))）"
                }
                loadFromEngine()
            }
        }
    }

    private func batchUpdateSelectedExtraDicts() {
        let targets: [String] = extraDicts.compactMap { item in
            guard let id = item["id"] as? String, selectedExtraDictIds.contains(id) else { return nil }
            let installed = (item["installed"] as? Bool) ?? false
            let isCustom = (item["is_custom"] as? Bool) ?? false
            return (installed && !isCustom) ? id : nil
        }
        guard !targets.isEmpty else {
            dictStatus = "请先勾选已安装的官方扩展词库"
            return
        }
        updateInstalledExtraDictsNow(onlyIds: targets)
    }

    private func batchRemoveSelectedExtraDicts() {
        guard !dictBatchBusy, dictBusyId == nil else { return }
        var officialTargets: [(id: String, name: String)] = []
        var customTargets: [(id: String, name: String)] = []
        for item in extraDicts {
            guard let id = item["id"] as? String, selectedExtraDictIds.contains(id) else { continue }
            guard (item["installed"] as? Bool) == true else { continue }
            let name = (item["name"] as? String) ?? id
            let isCustom = ((item["is_custom"] as? Bool) == true) || ((item["source"] as? String) == "custom")
            if isCustom {
                customTargets.append((id, name))
            } else {
                officialTargets.append((id, name))
            }
        }
        guard !officialTargets.isEmpty || !customTargets.isEmpty else {
            dictStatus = "请先勾选已安装的词库"
            return
        }
        // MAC01: Never silently delete custom user-imported dicts on bulk uninstall / "全选"!
        if !customTargets.isEmpty {
            let previewNames = customTargets.prefix(8).map { "• \($0.name)" }.joined(separator: "\n")
            let listText = customTargets.count > 8
                ? "\(previewNames)\n…等共 \(customTargets.count) 套"
                : previewNames
            let alert = NSAlert()
            alert.alertStyle = .warning
            if !officialTargets.isEmpty {
                alert.messageText = "批量卸载确认"
                alert.informativeText = "所选词库包含 \(customTargets.count) 套本地导入的自定义词库：\n\(listText)\n\n自定义词库删除后无法重新下载。请选择仅卸载官方词库，或连同自定义词库永久删除。"
                alert.addButton(withTitle: "仅卸载官方词库（\(officialTargets.count) 套）")
                let delAllBtn = alert.addButton(withTitle: "全部删除（含自定义）")
                if #available(macOS 11.0, *) {
                    delAllBtn.hasDestructiveAction = true
                }
                alert.addButton(withTitle: "取消")
                switch alert.runModal() {
                case .alertFirstButtonReturn:
                    executeBatchRemoveExtraDicts(officialTargets)
                case .alertSecondButtonReturn:
                    executeBatchRemoveExtraDicts(officialTargets + customTargets)
                default:
                    return
                }
            } else {
                alert.messageText = "永久删除自定义词库？"
                alert.informativeText = "将永久删除以下 \(customTargets.count) 套本地导入的自定义词库，删除后无法恢复：\n\(listText)"
                alert.addButton(withTitle: "取消")
                let delBtn = alert.addButton(withTitle: "永久删除")
                if #available(macOS 11.0, *) {
                    delBtn.hasDestructiveAction = true
                }
                if alert.runModal() == .alertSecondButtonReturn {
                    executeBatchRemoveExtraDicts(customTargets)
                }
            }
            return
        }
        executeBatchRemoveExtraDicts(officialTargets)
    }

    private func executeBatchRemoveExtraDicts(_ targets: [(id: String, name: String)]) {
        guard !targets.isEmpty, !dictBatchBusy, dictBusyId == nil else { return }
        dictBatchBusy = true
        dictStatus = "正在批量卸载 \(targets.count) 套词库…"
        let eng = engine
        Self.settingsTxQueue.async {
            var okCnt = 0
            var removedIds: Set<String> = []
            var failCnt = 0
            for (idx, t) in targets.enumerated() {
                DispatchQueue.main.async {
                    dictStatus = "正在卸载「\(t.name)」(\(idx + 1)/\(targets.count))…"
                }
                let res = eng.removeExtraDict(t.id)
                if (res["ok"] as? Bool) == true {
                    okCnt += 1
                    removedIds.insert(t.id)
                } else {
                    failCnt += 1
                }
            }
            let freshList = eng.listExtraDicts()
            DispatchQueue.main.async {
                dictBatchBusy = false
                extraDicts = freshList
                selectedExtraDictIds.subtract(removedIds)
                dictStatus = failCnt == 0
                    ? "已卸载 \(okCnt) 套词库"
                    : "批量卸载完成：成功 \(okCnt) 套，失败 \(failCnt) 套"
                loadFromEngine()
            }
        }
    }

    private func updateInstalledModelsNow() {
        guard !modelUpdateBusy, localAiDeployingId == nil else { return }
        modelUpdateBusy = true
        localAiNotice = "正在检查已安装的本地模型…"
        let eng = engine
        DispatchQueue.global(qos: .userInitiated).async {
            let res = eng.updateInstalledModels()
            let st = eng.localAiStatus()
            let ok = (res["ok"] as? Bool) == true
            let report = (res["report"] as? [String: Any]) ?? [:]
            let failed = (report["failed"] as? Int) ?? 0
            let summary = (report["summary"] as? String) ?? (res["error"] as? String) ?? "检查完成"
            DispatchQueue.main.async {
                modelUpdateBusy = false
                localAiStatus = st
                if !ok {
                    localAiNotice = "检查模型更新失败：\(summary)"
                } else if failed > 0 {
                    localAiNotice = "部分模型检查异常：\(summary)"
                } else {
                    localAiNotice = summary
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
                    "auto_game_compat": true,
                    "disable_emoji_in_games": true,
                    "per_app_state_memory": true,
                    "english_default_apps": ["com.apple.Terminal", "com.googlecode.iterm2", "com.microsoft.VSCode"],
                ],
            ]
            var dictObj: [String: Any] = ["use_extended_dicts": true]
            if let kp = keepPhrases { dictObj["custom_phrases"] = kp }
            if let ke = keepExtra { dictObj["enabled_extra_dicts"] = ke }
            fresh["dict"] = dictObj
            if let ka = keepAi { fresh["ai"] = ka }
            var advObj = (cur["advanced"] as? [String: Any]) ?? [:]
            advObj["auto_update_app"] = true
            advObj["app_update_interval_hours"] = 8
            advObj["auto_update_dicts"] = true
            advObj["auto_update_models"] = true
            fresh["advanced"] = advObj

            let ok = engine.updateSettingsDict(fresh)
            DispatchQueue.main.async {
                if ok {
                    resetStatus = "已恢复默认设置（已保留自定义短语、扩展词库与 AI 配置）"
                    NotificationCenter.default.post(name: .xingYuSettingsDidChange, object: nil, userInfo: ["needsDiskReload": false])
                    loadFromEngine(clearBackupBusy: true)
                } else {
                    backupBusy = false
                    resetStatus = "恢复默认设置失败"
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
            completion(false, "请先填写有效的接口地址，再保存 API 密钥。")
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
                completion(false, "保存配置失败，已保留原配置。")
            } else if clearedOldToken {
                completion(false, "接口地址已变更，已清除旧 API 密钥。如需鉴权请重新填写。")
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
        let snapEmoji = emojiEnabled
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
        let snapAutoUpdateApp = autoUpdateApp
        let snapAppUpdateIntervalHours = appUpdateIntervalHours
        let snapAutoUpdateDicts = autoUpdateDicts
        let snapAutoUpdateModels = autoUpdateModels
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
            // Fixed core engine capabilities: keep silently enabled in saved settings JSON without clearing.
            putIfChanged(&inp, "super_jianpin", true, baseDict: baseInp)
            putIfChanged(&inp, "last_initial_enabled", true, baseDict: baseInp)
            putIfChanged(&inp, "emoji_enabled", snapEmoji, baseDict: baseInp)
            putIfChanged(&inp, "learn_freq", true, baseDict: baseInp)
            putIfChanged(&inp, "learn_new_word", true, baseDict: baseInp)
            putIfChanged(&inp, "brand_case_autocorrect", true, baseDict: baseInp)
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

            let baseAdv = baseSnap["advanced"] as? [String: Any]
            var adv = (s["advanced"] as? [String: Any]) ?? [:]
            putIfChanged(&adv, "auto_update_app", snapAutoUpdateApp, baseDict: baseAdv)
            putIfChanged(&adv, "app_update_interval_hours", snapAppUpdateIntervalHours, baseDict: baseAdv)
            putIfChanged(&adv, "auto_update_dicts", snapAutoUpdateDicts, baseDict: baseAdv)
            putIfChanged(&adv, "auto_update_models", snapAutoUpdateModels, baseDict: baseAdv)
            s["advanced"] = adv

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
