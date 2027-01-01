import AVFoundation
import Carbon
import SwiftUI

// N15 + A09 + A15: Process-wide monotonic counters surviving SwiftUI view recreation!
private enum VoiceSettingsSharedState {
    private static let lock = NSLock()
    private static var editSeq: UInt64 = 0
    private static var micTestSeq: UInt64 = 0

    static func nextEditSeq() -> UInt64 {
        lock.lock()
        editSeq &+= 1
        let v = editSeq
        lock.unlock()
        return v
    }

    static func currentEditSeq() -> UInt64 {
        lock.lock()
        let v = editSeq
        lock.unlock()
        return v
    }

    static func nextMicTestSeq() -> UInt64 {
        lock.lock()
        micTestSeq &+= 1
        let v = micTestSeq
        lock.unlock()
        return v
    }

    static func currentMicTestSeq() -> UInt64 {
        lock.lock()
        let v = micTestSeq
        lock.unlock()
        return v
    }
}

private final class VoiceTestLifecycleBox: @unchecked Sendable {
    var isVisible: Bool = false
    var activeCaptureId: UInt64 = 0
    var activeIsRemote: Bool = false
    var isStartingMic: Bool = false
    var lastCustomApiOrigin: String = ""
}

struct MacVoiceSettingsView: View {
    let engine: XingYuEngine

    @State private var baseEnabled: Bool = false
    @State private var aiMixedEnabled: Bool = false
    @State private var aiModelId: String = "ai_qwen3_1_7b_gguf"
    @State private var mandarinVariant: String = "auto"
    @State private var triggerMode: String = "toggle"
    @State private var baseHotkey: String = "Ctrl+Alt+S"
    @State private var aiHotkey: String = "Ctrl+Alt+V"
    @State private var recordingHotkeyField: String? = nil
    @State private var hotkeyErrorText: String = ""
    @State private var hotkeyMonitor: Any? = nil
    @State private var llmPolish: Bool = false
    @State private var idleUnloadMins: Int = 5
    @State private var downloadSource: String = "auto"
    @State private var gpuMode: String = "auto"
    @State private var customApiUrl: String = ""
    @State private var customApiToken: String = ""
    @State private var customApiModel: String = "qwen3-asr"
    @State private var lanRelayEnabled: Bool = false
    @State private var lanRelayPort: Int = 18793
    @State private var lanRelayToken: String = ""

    @State private var statusDict: [String: Any] = [:]
    @State private var initialLoaded: Bool = false
    @State private var applyingProgrammaticLoad: Bool = false
    @State private var deployingId: String? = nil
    @State private var updatingModels: Bool = false
    @State private var noticeText: String = ""
    @State private var noticeIsError: Bool = false
    @State private var pollTimer: Timer? = nil

    // Mic test
    @State private var testMode: String = "ai"
    @State private var recording: Bool = false
    @State private var transcribing: Bool = false
    @State private var testResultText: String = ""
    @State private var testMetaText: String = ""
    @State private var lifecycle = VoiceTestLifecycleBox()

    // A10: Separate queues so long model downloads NEVER block status polling or mic start/stop!
    private let deployQueue = DispatchQueue(label: "com.xingyuime.macos.voice.deploy", qos: .utility)
    private let statusQueue = DispatchQueue(label: "com.xingyuime.macos.voice.status", qos: .userInitiated)
    private let voiceControlQueue = DispatchQueue(label: "com.xingyuime.macos.voice.control", qos: .userInitiated)

    private func normalizeApiUrl(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              var comps = URLComponents(string: trimmed),
              let scheme = comps.scheme?.lowercased(),
              let host = comps.host?.lowercased(), !host.isEmpty else { return "" }
        // N04: Parse URL first and ONLY modify `path`, keeping `query` verbatim!
        if !comps.path.contains("/audio/transcriptions") {
            var basePath = comps.path
            while basePath.hasSuffix("/") { basePath.removeLast() }
            comps.path = basePath + "/v1/audio/transcriptions"
        }
        let port = comps.port ?? (scheme == "https" ? 443 : (scheme == "http" ? 80 : 0))
        var out = "\(scheme)://\(host):\(port)\(comps.path)"
        if let q = comps.percentEncodedQuery {
            out += "?\(q)"
        }
        return out
    }

    private func urlOrigin(_ raw: String) -> String {
        guard let u = URL(string: raw.trimmingCharacters(in: .whitespacesAndNewlines)),
              let scheme = u.scheme?.lowercased(),
              let host = u.host?.lowercased() else { return "" }
        let port = u.port ?? (scheme == "https" ? 443 : (scheme == "http" ? 80 : 0))
        return "\(scheme)://\(host):\(port)"
    }

    private var modelsList: [[String: Any]] {
        (statusDict["models"] as? [[String: Any]]) ?? []
    }
    private var baseModels: [[String: Any]] {
        modelsList.filter { ($0["track"] as? String) == "base" }
    }
    private var aiModels: [[String: Any]] {
        modelsList.filter { ($0["track"] as? String) == "ai" }
    }
    private var taskDict: [String: Any] {
        (statusDict["task"] as? [String: Any]) ?? [:]
    }
    private var isTaskBusy: Bool {
        deployingId != nil || (taskDict["busy"] as? Bool) == true
    }
    private var totalDiskBytes: Int64 {
        (statusDict["total_disk_bytes"] as? Int64) ?? Int64((statusDict["total_disk_bytes"] as? Int) ?? 0)
    }
    private var lanRelayRunning: Bool {
        (statusDict["lan_relay_running"] as? Bool) == true
    }
    private var lanRelayUrls: [String] {
        (statusDict["lan_relay_urls"] as? [String]) ?? []
    }

    private func fmtBytes(_ b: Int64) -> String {
        if b <= 0 { return "0 MB" }
        let gb = Double(b) / (1024.0 * 1024.0 * 1024.0)
        if gb >= 1.0 { return String(format: "%.2f GB", gb) }
        return String(format: "%.1f MB", Double(b) / (1024.0 * 1024.0))
    }

    var body: some View {
        Form {
            Section("语音听写概览与试音") {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("离线语音听写")
                            .font(.headline)
                        Text("语音模型已占空间：\(fmtBytes(totalDiskBytes))")
                            .font(.caption)
                            .foregroundColor(.secondary)
                    }
                    Spacer()
                    Button(updatingModels ? "检查中…" : "检查模型更新") { updateInstalledVoiceModels() }
                        .disabled(isTaskBusy || updatingModels)
                    Button("释放内存") { stopVoiceServers() }
                        .disabled(isTaskBusy || updatingModels)
                    Button("刷新") { refreshAll() }
                }

                if isTaskBusy, let msg = taskDict["message"] as? String, !msg.isEmpty {
                    let pct = (taskDict["percent"] as? Double) ?? 0.0
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(msg).font(.caption).bold()
                            Spacer()
                            Button("取消") {
                                let tid = UInt64((taskDict["task_id"] as? Int) ?? 0)
                                engine.voiceCancelDownload(taskId: tid)
                            }
                            .controlSize(.small)
                        }
                        ProgressView(value: min(1.0, max(0.0, pct / 100.0)))
                    }
                }

                if !noticeText.isEmpty {
                    Text(noticeText)
                        .font(.footnote)
                        .foregroundColor(noticeIsError ? .red : .secondary)
                }

                HStack(spacing: 8) {
                    Picker("试音模式", selection: $testMode) {
                        Text("中文").tag("base_zh")
                        Text("英语").tag("base_en")
                        Text("日语").tag("base_ja")
                        Text("AI 多语与方言").tag("ai")
                    }
                    .frame(maxWidth: 200)
                    .disabled(recording || transcribing)

                    Button(transcribing ? (lifecycle.activeIsRemote ? "正在远程识别…" : "正在识别…") : (recording ? "停止并识别" : "麦克风试音")) {
                        toggleMicTest()
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(transcribing || lifecycle.isStartingMic)

                    if recording {
                        Button("取消") {
                            cancelOwnedMicTest()
                        }
                    }
                }

                if !testResultText.isEmpty {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(testResultText).font(.body.weight(.semibold))
                        if !testMetaText.isEmpty {
                            Text(testMetaText).font(.caption).foregroundColor(.secondary)
                        }
                    }
                }
            }

            Section("快捷键与触发方式") {
                Text("打字时可点击候选栏麦克风图标（右键切换模式），或在任意输入框按下快捷键原地启动听写。")
                    .font(.caption)
                    .foregroundColor(.secondary)

                if !hotkeyErrorText.isEmpty {
                    Text(hotkeyErrorText)
                        .font(.caption)
                        .foregroundColor(.red)
                }

                voiceHotkeyRecorderRow(
                    field: "base_hotkey",
                    title: "基础离线听写快捷键",
                    desc: "自动跟随当前中、英、日输入状态",
                    current: baseHotkey,
                    defaultValue: "Ctrl+Alt+S"
                )
                voiceHotkeyRecorderRow(
                    field: "ai_hotkey",
                    title: "AI 语音听写快捷键",
                    desc: "支持中英日混输、方言识别与两岸用词自适应",
                    current: aiHotkey,
                    defaultValue: "Ctrl+Alt+V"
                )

                Picker("触发方式", selection: $triggerMode) {
                    Text("点按开始 / 停止").tag("toggle")
                    Text("按住说话，松开上屏").tag("hold")
                }
                .pickerStyle(.segmented)
                .onChange(of: triggerMode) { _ in saveVoiceSettings() }
            }

            Section("基础离线听写") {
                Toggle("启用基础离线听写（中 / 英 / 日）", isOn: $baseEnabled)
                    .onChange(of: baseEnabled) { _ in saveVoiceSettings() }

                ForEach(Array(baseModels.enumerated()), id: \.offset) { _, m in
                    modelRow(m, isAiTrack: false)
                }
            }

            Section("AI 多语与方言听写") {
                Toggle("启用 AI 语音听写", isOn: $aiMixedEnabled)
                    .onChange(of: aiMixedEnabled) { _ in saveVoiceSettings() }

                Picker("简繁与两岸用词", selection: $mandarinVariant) {
                    Text("自动识别").tag("auto")
                    Text("大陆简体").tag("zh_cn")
                    Text("台湾正体").tag("zh_tw")
                }
                .onChange(of: mandarinVariant) { _ in
                    // R306: Persisted save commits variant override inside Rust core; never mutate override before save!
                    saveVoiceSettings()
                }

                HStack {
                    Picker("下载源", selection: $downloadSource) {
                        Text("自动选择镜像").tag("auto")
                        Text("官方源直连").tag("official")
                    }
                    .onChange(of: downloadSource) { _ in saveVoiceSettings() }

                    Picker("推理加速", selection: $gpuMode) {
                        Text("自动（Metal 加速）").tag("auto")
                        Text("仅 CPU").tag("cpu")
                    }
                    .onChange(of: gpuMode) { _ in saveVoiceSettings() }
                }

                Toggle("使用本机 AI 润色听写文本", isOn: $llmPolish)
                    .onChange(of: llmPolish) { _ in saveVoiceSettings() }

                Picker("空闲自动释放内存", selection: $idleUnloadMins) {
                    Text("保持常驻").tag(0)
                    Text("3 分钟").tag(3)
                    Text("5 分钟").tag(5)
                    Text("15 分钟").tag(15)
                }
                .onChange(of: idleUnloadMins) { _ in saveVoiceSettings() }

                ForEach(Array(aiModels.enumerated()), id: \.offset) { _, m in
                    modelRow(m, isAiTrack: true)
                }

                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("远程语音接口").font(.subheadline.bold())
                        Spacer()
                        Button(aiModelId == "ai_custom_api" ? "当前使用" : "使用远程接口") {
                            aiModelId = "ai_custom_api"
                            aiMixedEnabled = true
                            saveVoiceSettings()
                        }
                        .controlSize(.small)
                    }
                    if aiModelId == "ai_custom_api" {
                        TextField("接口地址（OpenAI 兼容 /v1/audio/transcriptions）", text: $customApiUrl)
                            .onChange(of: customApiUrl) { newVal in
                                // A15: Advance shared editSeq on EVERY edit & clear Bearer token whenever API origin changes or clears!
                                _ = VoiceSettingsSharedState.nextEditSeq()
                                let nextOrigin = urlOrigin(newVal)
                                let prevOrigin = lifecycle.lastCustomApiOrigin
                                if (nextOrigin.isEmpty || prevOrigin != nextOrigin) && !customApiToken.isEmpty {
                                    customApiToken = ""
                                    noticeText = "接口地址已变更，已自动清除旧密钥。"
                                    noticeIsError = false
                                }
                                lifecycle.lastCustomApiOrigin = nextOrigin
                            }
                            .onSubmit { saveVoiceSettings() }
                        SecureField("API 密钥（可选）", text: $customApiToken)
                            .onChange(of: customApiToken) { _ in
                                _ = VoiceSettingsSharedState.nextEditSeq()
                            }
                            .onSubmit { saveVoiceSettings() }
                        TextField("模型名称（如 qwen3-asr）", text: $customApiModel)
                            .onChange(of: customApiModel) { _ in
                                _ = VoiceSettingsSharedState.nextEditSeq()
                            }
                            .onSubmit { saveVoiceSettings() }
                        Button("保存接口配置") { saveVoiceSettings() }
                            .controlSize(.small)
                    }
                }
            }

            Section("局域网语音中继") {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(lanRelayRunning ? "中继运行中（端口 :\(lanRelayPort)）" : "未启动")
                            .font(.subheadline.bold())
                        if lanRelayRunning, let firstUrl = lanRelayUrls.first {
                            Text("连接地址：\(firstUrl)\n访问令牌：\(lanRelayToken)")
                                .font(.caption.monospaced())
                                .textSelection(.enabled)
                        } else {
                            Text("开启后，同一局域网内的移动设备可调用本机 AI 语音引擎进行听写。")
                                .font(.caption)
                                .foregroundColor(.secondary)
                        }
                    }
                    Spacer()
                    Button(lanRelayRunning ? "停止中继" : "启动中继") {
                        toggleLanRelay()
                    }
                }
            }
        }
        .formStyle(.grouped)
        .disabled(!initialLoaded)
        .onAppear {
            lifecycle.isVisible = true
            loadInitial()
            pollTimer = Timer.scheduledTimer(withTimeInterval: 0.3, repeats: true) { _ in
                if isTaskBusy {
                    refreshStatusOnly()
                }
                // B09: Poll HUD state while Settings mic test is recording so 60s limit_reached auto-finishes ONLY for our own capture_id!
                if recording && lifecycle.activeCaptureId != 0 {
                    let cid = lifecycle.activeCaptureId
                    voiceControlQueue.async {
                        let snap = engine.voicePollHud()
                        let snapCid: UInt64 = {
                            if let u = snap["capture_id"] as? UInt64 { return u }
                            if let i = snap["capture_id"] as? Int, i > 0 { return UInt64(i) }
                            if let n = snap["capture_id"] as? NSNumber { return n.uint64Value }
                            return 0
                        }()
                        if (snap["state"] as? String) == "limit_reached" && snapCid == cid {
                            DispatchQueue.main.async {
                                if recording && lifecycle.activeCaptureId == cid {
                                    toggleMicTest()
                                }
                            }
                        }
                    }
                }
            }
        }
        .onDisappear {
            // A09: Advance shared micTestSeq & cancel ONLY this Settings view's own capture_id (never a HUD dictation session)!
            lifecycle.isVisible = false
            _ = VoiceSettingsSharedState.nextMicTestSeq()
            let cid = lifecycle.activeCaptureId
            lifecycle.activeCaptureId = 0
            lifecycle.isStartingMic = false
            recording = false
            if cid != 0 {
                let eng = engine
                voiceControlQueue.async {
                    eng.voiceCancelCapture(captureId: cid)
                }
            }
            stopVoiceHotkeyRecording()
            pollTimer?.invalidate()
            pollTimer = nil
        }
    }

    @ViewBuilder
    private func voiceHotkeyRecorderRow(
        field: String,
        title: String,
        desc: String,
        current: String,
        defaultValue: String
    ) -> some View {
        let isRec = (recordingHotkeyField == field)
        let trimmed = current.trimmingCharacters(in: .whitespacesAndNewlines)
        let isOff = trimmed.isEmpty || trimmed.lowercased() == "none" || trimmed.lowercased() == "off"
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: 13, weight: .medium))
                Text(desc).font(.caption).foregroundColor(.secondary)
            }
            Spacer()
            Button {
                if isRec {
                    stopVoiceHotkeyRecording()
                } else {
                    startVoiceHotkeyRecording(field: field)
                }
            } label: {
                Text(isRec ? "请按键…（Esc 取消）" : (isOff ? "已禁用" : trimmed.replacingOccurrences(of: "Alt", with: "Option")))
                    .font(.system(size: 12, weight: .semibold, design: isRec ? .default : .monospaced))
                    .frame(minWidth: 132)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 5)
                    .background(isRec ? Color.accentColor : Color.accentColor.opacity(0.12))
                    .foregroundColor(isRec ? .white : .primary)
                    .cornerRadius(6)
            }
            .buttonStyle(.plain)

            if !isOff && !isRec {
                Button("清空") {
                    hotkeyErrorText = ""
                    if field == "base_hotkey" { baseHotkey = "none" } else { aiHotkey = "none" }
                    saveVoiceSettings()
                }
                .controlSize(.small)
            }
            if trimmed != defaultValue && !isRec {
                Button("默认") {
                    if let conflict = findVoiceHotkeyConflict(field: field, candidate: defaultValue) {
                        hotkeyErrorText = conflict
                        return
                    }
                    hotkeyErrorText = ""
                    if field == "base_hotkey" { baseHotkey = defaultValue } else { aiHotkey = defaultValue }
                    saveVoiceSettings()
                }
                .controlSize(.small)
            }
        }
    }

    private func findVoiceHotkeyConflict(field: String, candidate: String) -> String? {
        guard let candCanon = MacVoiceHotkeyMapper.canonicalSpec(candidate, scope: .global) else { return nil }
        let otherVal = (field == "base_hotkey" ? aiHotkey : baseHotkey)
        if let otherCanon = MacVoiceHotkeyMapper.canonicalSpec(otherVal, scope: .global), otherCanon == candCanon {
            return "快捷键 \(candidate) 与另一条语音快捷键冲突，请换一个组合键"
        }
        let s = engine.settingsDict()
        if let hk = s["hotkeys"] as? [String: Any] {
            let pairs: [(String, String, MacVoiceHotkeyMapper.HotkeyScope, String)] = [
                ("ai_trigger", "Tab", .composing, "AI 混输改写"),
                ("toggle_tw", "Ctrl+Shift+F", .global, "切换台湾正体"),
                ("toggle_ja", "Ctrl+Shift+J", .global, "切换日语模式"),
                ("accent_picker", "Ctrl+Shift+'", .global, "戴帽字母面板"),
                ("toggle_name_mode", "Ctrl+Shift+R", .global, "智能人名模式"),
                ("toggle_radical", "Shift+U", .idleCn, "拆字反查"),
                ("kaomoji", "Ctrl+Shift+E", .global, "颜文字面板"),
                ("toggle_chaifen", "Ctrl+C", .global, "拆字提示"),
            ]
            for (k, def, scope, title) in pairs {
                // V12 + R210 + R504: Respect explicitly cleared "" value and compare scoped canonical specs!
                let raw = (hk[k] as? String) ?? def
                if let curCanon = MacVoiceHotkeyMapper.canonicalSpec(raw, scope: scope), curCanon == candCanon {
                    return "快捷键 \(candidate) 与「\(title)」冲突，请换一个组合键"
                }
            }
        }
        return nil
    }

    private func stopVoiceHotkeyRecording() {
        if let mon = hotkeyMonitor {
            NSEvent.removeMonitor(mon)
            hotkeyMonitor = nil
        }
        recordingHotkeyField = nil
    }

    private func startVoiceHotkeyRecording(field: String) {
        stopVoiceHotkeyRecording()
        hotkeyErrorText = ""
        recordingHotkeyField = field
        hotkeyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            let kc = Int(event.keyCode)
            let ctrl = flags.contains(.control)
            let shift = flags.contains(.shift)
            let alt = flags.contains(.option)
            let cmd = flags.contains(.command)

            if kc == kVK_Escape && !ctrl && !shift && !alt && !cmd {
                stopVoiceHotkeyRecording()
                return nil
            }
            if (kc == kVK_Delete || kc == kVK_ForwardDelete) && !ctrl && !shift && !alt && !cmd {
                if field == "base_hotkey" { baseHotkey = "none" } else { aiHotkey = "none" }
                hotkeyErrorText = ""
                stopVoiceHotkeyRecording()
                saveVoiceSettings()
                return nil
            }
            if cmd {
                hotkeyErrorText = "不支持 Command (⌘) 作为全局语音快捷键，请使用 Control / Option / Shift 组合"
                return nil
            }
            guard let tok = MacVoiceHotkeyMapper.token(forKeyCode: kc) else {
                hotkeyErrorText = "暂不支持该按键，请使用字母、数字、常用符号、Space、Tab 或 F1–F12"
                return nil
            }
            let isFn = tok.hasPrefix("F") && tok.count >= 2 && Int(tok.dropFirst()) != nil
            if alt && !ctrl && !shift && (tok == "Tab" || tok == "F4") {
                hotkeyErrorText = "不可占用系统保留快捷键（Option+Tab / Option+F4）"
                return nil
            }
            if !ctrl && !alt && !isFn {
                hotkeyErrorText = "全局语音快捷键需包含 Control / Option 组合键，或使用 F1–F12"
                return nil
            }
            var parts: [String] = []
            if ctrl { parts.append("Ctrl") }
            if alt { parts.append("Alt") }
            if shift { parts.append("Shift") }
            parts.append(tok)
            let formatted = parts.joined(separator: "+")
            if let conflict = findVoiceHotkeyConflict(field: field, candidate: formatted) {
                hotkeyErrorText = conflict
                return nil
            }

            if field == "base_hotkey" { baseHotkey = formatted } else { aiHotkey = formatted }
            hotkeyErrorText = ""
            stopVoiceHotkeyRecording()
            saveVoiceSettings()
            return nil
        }
    }

    @ViewBuilder
    private func modelRow(_ m: [String: Any], isAiTrack: Bool) -> some View {
        let mid = (m["id"] as? String) ?? ""
        let name = (m["name"] as? String) ?? mid
        let badge = (m["badge"] as? String) ?? ""
        let summary = (m["summary"] as? String) ?? ""
        let hw = (m["hardware_req"] as? String) ?? ""
        let lat = (m["expected_latency"] as? String) ?? ""
        let installed = (m["installed"] as? Bool) == true
        let sz = (m["total_size_bytes"] as? Int64) ?? Int64((m["total_size_bytes"] as? Int) ?? 0)
        let selected = isAiTrack && aiModelId == mid

        HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(name).font(.subheadline.bold())
                    Text(badge).font(.caption2).foregroundColor(.secondary)
                    if selected {
                        Text("当前选中").font(.caption2).foregroundColor(.accentColor)
                    }
                }
                Text(summary).font(.caption).foregroundColor(.secondary)
                Text("硬件：\(hw) · 体积：\(fmtBytes(sz)) · 延迟：\(lat)")
                    .font(.caption2)
                    .foregroundColor(.secondary)
            }
            Spacer()
            if !isAiTrack {
                if installed {
                    Text("已内置")
                        .font(.caption)
                        .foregroundColor(.green)
                } else {
                    Button("修复资源") { deployModel(mid, name: name, isAiTrack: false) }
                        .controlSize(.small)
                        .disabled(isTaskBusy)
                }
            } else if installed {
                Button(selected ? "使用中" : "选用") {
                    aiModelId = mid
                    aiMixedEnabled = true
                    saveVoiceSettings()
                }
                .controlSize(.small)
                Button("删除") { deleteModel(mid, name: name) }
                    .controlSize(.small)
                    .disabled(isTaskBusy)
            } else {
                Button("下载并部署") { deployModel(mid, name: name, isAiTrack: isAiTrack) }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                    .disabled(isTaskBusy)
            }
        }
        .padding(.vertical, 3)
    }

    private func loadInitial() {
        let loadSeq = VoiceSettingsSharedState.currentEditSeq()
        statusQueue.async {
            let s = engine.settingsDict()
            let st = engine.voiceStatus()
            DispatchQueue.main.async {
                statusDict = st
                // R412: Only apply async settings snapshot if no newer user edit superseded it, and suppress onChange auto-saves!
                if VoiceSettingsSharedState.currentEditSeq() == loadSeq {
                    applyingProgrammaticLoad = true
                    if let v = s["voice"] as? [String: Any] {
                        baseEnabled = (v["base_enabled"] as? Bool) ?? true
                        aiMixedEnabled = (v["ai_mixed_enabled"] as? Bool) ?? false
                        aiModelId = (v["ai_model_id"] as? String) ?? "ai_qwen3_1_7b_gguf"
                        mandarinVariant = (v["mandarin_variant"] as? String) ?? "auto"
                        let loadedTrig = (v["trigger_mode"] as? String) ?? "toggle"
                        triggerMode = (loadedTrig == "hold") ? "hold" : "toggle"
                        baseHotkey = (v["base_hotkey"] as? String) ?? "Ctrl+Alt+S"
                        aiHotkey = (v["ai_hotkey"] as? String) ?? "Ctrl+Alt+V"
                        llmPolish = (v["llm_polish"] as? Bool) ?? false
                        idleUnloadMins = (v["idle_unload_mins"] as? Int) ?? 5
                        downloadSource = (v["download_source"] as? String) ?? "auto"
                        gpuMode = (v["gpu_mode"] as? String) ?? "auto"
                        let loadedUrl = (v["custom_api_url"] as? String) ?? ""
                        lifecycle.lastCustomApiOrigin = urlOrigin(loadedUrl)
                        customApiUrl = loadedUrl
                        customApiToken = (v["custom_api_token"] as? String) ?? ""
                        customApiModel = (v["custom_api_model"] as? String) ?? "qwen3-asr"
                        lanRelayEnabled = (v["lan_relay_enabled"] as? Bool) ?? false
                        lanRelayPort = (v["lan_relay_port"] as? Int) ?? 18793
                        lanRelayToken = (v["lan_relay_token"] as? String) ?? ""
                    }
                    initialLoaded = true
                    DispatchQueue.main.async {
                        applyingProgrammaticLoad = false
                    }
                } else {
                    initialLoaded = true
                }
            }
        }
    }

    private func refreshAll() {
        loadInitial()
    }

    private func refreshStatusOnly() {
        statusQueue.async {
            let st = engine.voiceStatus()
            DispatchQueue.main.async { statusDict = st }
        }
    }

    private func saveVoiceSettings() {
        // R412: Block programmatic load onChange callbacks & edits before initial disk settings arrive!
        guard initialLoaded && !applyingProgrammaticLoad else { return }
        let myEditSeq = VoiceSettingsSharedState.nextEditSeq()
        let box = lifecycle
        // N21: Normal voice settings saves NEVER overwrite LAN relay fields (owned exclusively by `toggleLanRelay()`)!
        let vPatch: [String: Any] = [
            "base_enabled": baseEnabled,
            "ai_mixed_enabled": aiMixedEnabled,
            "ai_model_id": aiModelId,
            "mandarin_variant": mandarinVariant,
            "trigger_mode": triggerMode,
            "base_hotkey": baseHotkey,
            "ai_hotkey": aiHotkey,
            "llm_polish": llmPolish,
            "idle_unload_mins": idleUnloadMins,
            "download_source": downloadSource,
            "gpu_mode": gpuMode,
            "custom_api_url": customApiUrl,
            "custom_api_token": customApiToken,
            "custom_api_model": customApiModel,
        ]
        statusQueue.async {
            var s = engine.settingsDict()
            var mergedVoice = (s["voice"] as? [String: Any]) ?? [:]
            for (k, val) in vPatch {
                mergedVoice[k] = val
            }
            s["voice"] = mergedVoice
            // N03 + R306: Check authoritative updateSettingsDict return value; on failure roll back UI & variant from disk!
            let savedOk = engine.updateSettingsDict(s)
            VoiceDictationCoordinator.shared.refreshCachedVoiceSettings()
            let updatedSettings = engine.settingsDict()
            let st = engine.voiceStatus()
            DispatchQueue.main.async {
                statusDict = st
                if !savedOk {
                    noticeText = "保存配置失败，已还原为上次保存的设置。"
                    noticeIsError = true
                    // R309: Only roll back if no newer edit superseded this save, and restore ALL voice settings fields!
                    if VoiceSettingsSharedState.currentEditSeq() == myEditSeq,
                       let uv = updatedSettings["voice"] as? [String: Any] {
                        baseEnabled = (uv["base_enabled"] as? Bool) ?? true
                        aiMixedEnabled = (uv["ai_mixed_enabled"] as? Bool) ?? false
                        aiModelId = (uv["ai_model_id"] as? String) ?? "ai_qwen3_1_7b_gguf"
                        mandarinVariant = (uv["mandarin_variant"] as? String) ?? "auto"
                        triggerMode = (uv["trigger_mode"] as? String) ?? "toggle"
                        baseHotkey = (uv["base_hotkey"] as? String) ?? "Ctrl+Alt+S"
                        aiHotkey = (uv["ai_hotkey"] as? String) ?? "Ctrl+Alt+V"
                        llmPolish = (uv["llm_polish"] as? Bool) ?? false
                        idleUnloadMins = (uv["idle_unload_mins"] as? Int) ?? 5
                        downloadSource = (uv["download_source"] as? String) ?? "auto"
                        gpuMode = (uv["gpu_mode"] as? String) ?? "auto"
                        customApiModel = (uv["custom_api_model"] as? String) ?? "whisper-1"
                        let savedUrl = (uv["custom_api_url"] as? String) ?? ""
                        box.lastCustomApiOrigin = urlOrigin(savedUrl)
                        customApiUrl = savedUrl
                        customApiToken = (uv["custom_api_token"] as? String) ?? ""
                    }
                    return
                }
                // A15: Only reconcile token when BOTH editSeq AND current URL origin match the saved snapshot!
                if VoiceSettingsSharedState.currentEditSeq() == myEditSeq,
                   let uv = updatedSettings["voice"] as? [String: Any] {
                    let savedTok = (uv["custom_api_token"] as? String) ?? ""
                    let savedUrl = (uv["custom_api_url"] as? String) ?? ""
                    let savedOrig = urlOrigin(savedUrl)
                    if savedOrig == urlOrigin(customApiUrl) {
                        box.lastCustomApiOrigin = savedOrig
                        if savedTok != customApiToken {
                            customApiToken = savedTok
                        }
                    }
                }
            }
        }
    }

    private func deployModel(_ id: String, name: String, isAiTrack: Bool) {
        deployingId = id
        noticeText = ""
        noticeIsError = false
        let src = downloadSource
        let gm = gpuMode
        // N15: Capture process-wide shared editSeq so remount or mid-download edits are NEVER clobbered!
        let preEditSeq = VoiceSettingsSharedState.currentEditSeq()
        let box = lifecycle
        deployQueue.async {
            let res = engine.voiceDeployModel(modelId: id, downloadSource: src, gpuMode: gm)
            let st = (res["status"] as? [String: Any]) ?? engine.voiceStatus()
            DispatchQueue.main.async {
                deployingId = nil
                statusDict = st
                if (res["ok"] as? Bool) == true {
                    noticeText = "「\(name)」已部署完成。"
                    noticeIsError = false
                    if box.isVisible && VoiceSettingsSharedState.currentEditSeq() == preEditSeq {
                        if isAiTrack && !aiMixedEnabled {
                            aiModelId = id
                            aiMixedEnabled = true
                            saveVoiceSettings()
                        } else if !isAiTrack && !baseEnabled {
                            baseEnabled = true
                            saveVoiceSettings()
                        }
                    }
                } else {
                    noticeText = "部署失败：\((res["error"] as? String) ?? "网络或校验异常")"
                    noticeIsError = true
                }
            }
        }
    }

    private func deleteModel(_ id: String, name: String) {
        statusQueue.async {
            let res = engine.voiceDeleteModel(id)
            let st = (res["status"] as? [String: Any]) ?? engine.voiceStatus()
            let ok = (res["ok"] as? Bool) == true
            let freed = (res["freed_bytes"] as? Int64) ?? Int64((res["freed_bytes"] as? Int) ?? 0)
            let err = (res["error"] as? String) ?? "删除失败"
            DispatchQueue.main.async {
                statusDict = st
                // B19: Check actual ok result before claiming success!
                if ok {
                    noticeText = "已删除「\(name)」，释放 \(fmtBytes(freed))。"
                    noticeIsError = false
                } else {
                    noticeText = "删除「\(name)」失败：\(err)"
                    noticeIsError = true
                }
            }
        }
    }

    private func stopVoiceServers() {
        statusQueue.async {
            let res = engine.voiceStopServer()
            let st = (res["status"] as? [String: Any]) ?? engine.voiceStatus()
            let ok = (res["ok"] as? Bool) == true
            let err = (res["error"] as? String) ?? "停止语音服务失败"
            DispatchQueue.main.async {
                statusDict = st
                // B19: Surface actual failure instead of unconditionally reporting success!
                if ok {
                    noticeText = "已停止语音服务并释放内存。"
                    noticeIsError = false
                } else {
                    noticeText = "停止语音服务失败：\(err)"
                    noticeIsError = true
                }
            }
        }
    }

    private func updateInstalledVoiceModels() {
        guard !updatingModels && !isTaskBusy else { return }
        updatingModels = true
        noticeText = "正在检查已安装模型…"
        noticeIsError = false
        let eng = engine
        deployQueue.async {
            let res = eng.updateInstalledModels()
            let st = eng.voiceStatus()
            let ok = (res["ok"] as? Bool) == true
            let report = (res["report"] as? [String: Any]) ?? [:]
            let failed = (report["failed"] as? Int) ?? 0
            let summary = (report["summary"] as? String) ?? (res["error"] as? String) ?? "检查完成"
            DispatchQueue.main.async {
                updatingModels = false
                statusDict = st
                if !ok {
                    noticeText = "检查模型更新失败：\(summary)"
                    noticeIsError = true
                } else if failed > 0 {
                    noticeText = "部分模型检查异常：\(summary)"
                    noticeIsError = true
                } else {
                    noticeText = summary
                    noticeIsError = false
                }
            }
        }
    }

    private func cancelOwnedMicTest() {
        _ = VoiceSettingsSharedState.nextMicTestSeq()
        let cid = lifecycle.activeCaptureId
        lifecycle.activeCaptureId = 0
        lifecycle.isStartingMic = false
        recording = false
        if cid != 0 {
            voiceControlQueue.async {
                engine.voiceCancelCapture(captureId: cid)
            }
        }
    }

    private func toggleMicTest() {
        if !recording {
            guard !lifecycle.isStartingMic && !transcribing else { return }
            // A09 + N03: Wait for pending saves on statusQueue, verify FULL target (model ID + API origin),
            // and reject cross-session preemption atomically inside Rust core (never killing an active HUD capture)!
            let mySeq = VoiceSettingsSharedState.nextMicTestSeq()
            lifecycle.isStartingMic = true
            let box = lifecycle
            let track = (testMode == "ai") ? "ai" : "base"
            let expectedAiModel = aiModelId
            let expectedApiOrigin = urlOrigin(customApiUrl)
            let expectedApiUrl = customApiUrl.trimmingCharacters(in: .whitespacesAndNewlines)
            let expectedApiNorm = normalizeApiUrl(expectedApiUrl)
            let lang = testMode == "base_en" ? "en" : (testMode == "base_ja" ? "ja" : "zh")
            let isTw: Int32 = mandarinVariant == "zh_tw" ? 1 : 0
            AVCaptureDevice.requestAccess(for: .audio) { granted in
                DispatchQueue.main.async {
                    guard box.isVisible && VoiceSettingsSharedState.currentMicTestSeq() == mySeq else { return }
                    guard granted else {
                        box.isStartingMic = false
                        noticeText = "请在系统隐私设置中授予麦克风权限"
                        noticeIsError = true
                        return
                    }
                    // N03 + N04: Barrier on statusQueue so pending settings saves finish first, then verify FULL disk URL!
                    statusQueue.async {
                        let liveS = engine.settingsDict()
                        let liveV = liveS["voice"] as? [String: Any]
                        let liveModel = (liveV?["ai_model_id"] as? String) ?? ""
                        let liveUrl = (liveV?["custom_api_url"] as? String) ?? ""
                        let liveNorm = normalizeApiUrl(liveUrl)
                        if track == "ai" {
                            if liveModel != expectedAiModel {
                                DispatchQueue.main.async {
                                    if VoiceSettingsSharedState.currentMicTestSeq() == mySeq {
                                        box.isStartingMic = false
                                        noticeText = "当前语音模型配置尚未保存，请稍候再试。"
                                        noticeIsError = true
                                    }
                                }
                                return
                            }
                            if expectedAiModel == "ai_custom_api" && (liveNorm.isEmpty || liveNorm != expectedApiNorm) {
                                DispatchQueue.main.async {
                                    if VoiceSettingsSharedState.currentMicTestSeq() == mySeq {
                                        box.isStartingMic = false
                                        noticeText = "远程语音接口地址尚未保存，请先点击「保存接口配置」。"
                                        noticeIsError = true
                                    }
                                }
                                return
                            }
                        }
                        var reqDict: [String: Any] = [
                            "track": track,
                            "caller_tag": "settings",
                            "owner_epoch": mySeq,
                            "allow_preempt": false,
                        ]
                        if track == "ai" {
                            reqDict["expected_model_id"] = expectedAiModel
                            if expectedAiModel == "ai_custom_api" {
                                reqDict["expected_api_origin"] = expectedApiOrigin
                                reqDict["expected_api_url"] = expectedApiUrl
                            }
                        }
                        let trackPayload: String = {
                            if let data = try? JSONSerialization.data(withJSONObject: reqDict),
                               let s = String(data: data, encoding: .utf8) {
                                return s
                            }
                            return track
                        }()
                        voiceControlQueue.async {
                            // A09: Re-verify visibility & sequence RIGHT BEFORE calling FFI!
                            guard box.isVisible && VoiceSettingsSharedState.currentMicTestSeq() == mySeq else {
                                return
                            }
                            let res = engine.voiceStartCapture(track: trackPayload, activeLangHint: lang, isTraditional: isTw)
                            let ok = (res["ok"] as? Bool) == true
                            let hud = res["hud"] as? [String: Any]
                            let cid: UInt64 = {
                                if let u = hud?["capture_id"] as? UInt64 { return u }
                                if let i = hud?["capture_id"] as? Int, i > 0 { return UInt64(i) }
                                if let n = hud?["capture_id"] as? NSNumber { return n.uint64Value }
                                return 0
                            }()
                            let isRem = (hud?["is_remote"] as? Bool) == true
                            DispatchQueue.main.async {
                                if !box.isVisible || VoiceSettingsSharedState.currentMicTestSeq() != mySeq {
                                    if ok && cid != 0 {
                                        voiceControlQueue.async { engine.voiceCancelCapture(captureId: cid) }
                                    }
                                    return
                                }
                                box.isStartingMic = false
                                if ok {
                                    box.activeCaptureId = cid
                                    box.activeIsRemote = isRem
                                    recording = true
                                    testResultText = ""
                                    testMetaText = ""
                                    noticeText = "正在聆听，说完请点击「停止并识别」…"
                                    noticeIsError = false
                                } else {
                                    noticeText = (res["error"] as? String) ?? "启动麦克风失败"
                                    noticeIsError = true
                                }
                            }
                        }
                    }
                }
            }
        } else {
            let cid = lifecycle.activeCaptureId
            let isRem = lifecycle.activeIsRemote
            _ = VoiceSettingsSharedState.nextMicTestSeq()
            lifecycle.activeCaptureId = 0
            recording = false
            transcribing = true
            // N19: Reflect actual transcription target (remote Custom API vs local offline)!
            noticeText = isRem ? "正在通过远程接口识别…" : "正在本地识别…"
            voiceControlQueue.async {
                let res = engine.voiceStopAndTranscribe(captureId: cid)
                DispatchQueue.main.async {
                    transcribing = false
                    if (res["ok"] as? Bool) == true {
                        testResultText = (res["text"] as? String) ?? ""
                        let mid = (res["model_id"] as? String) ?? ""
                        let dl = (res["detected_lang"] as? String) ?? "auto"
                        let dv = (res["detected_variant"] as? String) ?? ""
                        let ms = (res["latency_ms"] as? Int) ?? 0
                        testMetaText = "模型：\(mid) · 语种：\(dl) · 简繁：\(dv) · 耗时：\(ms) ms"
                        noticeText = ""
                    } else {
                        noticeText = "识别失败：\((res["error"] as? String) ?? "转写失败")"
                        noticeIsError = true
                    }
                }
            }
        }
    }

    private func toggleLanRelay() {
        let currentlyRunning = lanRelayRunning
        let portToUse = lanRelayPort
        var tok = lanRelayToken.trimmingCharacters(in: .whitespacesAndNewlines)
        if !currentlyRunning && tok.count < 12 {
            tok = "xyv_" + UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(20)
            lanRelayToken = tok
        }
        statusQueue.async {
            if currentlyRunning {
                let res = engine.voiceStopLanRelay()
                var s = engine.settingsDict()
                var v = (s["voice"] as? [String: Any]) ?? [:]
                v["lan_relay_enabled"] = false
                s["voice"] = v
                let saved = engine.updateSettingsDict(s)
                let st = (res["status"] as? [String: Any]) ?? engine.voiceStatus()
                DispatchQueue.main.async {
                    lanRelayEnabled = false
                    statusDict = st
                    if !saved {
                        noticeText = "中继已停止，但保存状态失败。"
                        noticeIsError = true
                    }
                }
            } else {
                // N21: Explicitly persist lan_relay_enabled=false first, bind relay, and verify second persistence commit (rolling back stop on failure)!
                var s = engine.settingsDict()
                var v = (s["voice"] as? [String: Any]) ?? [:]
                v["lan_relay_enabled"] = false
                v["lan_relay_port"] = portToUse
                v["lan_relay_token"] = tok
                s["voice"] = v
                guard engine.updateSettingsDict(s) else {
                    DispatchQueue.main.async {
                        noticeText = "保存中继配置失败，已取消启动。"
                        noticeIsError = true
                    }
                    return
                }
                let res = engine.voiceStartLanRelay()
                let ok = (res["ok"] as? Bool) == true
                var commitOk = false
                if ok {
                    var s2 = engine.settingsDict()
                    var v2 = (s2["voice"] as? [String: Any]) ?? [:]
                    v2["lan_relay_enabled"] = true
                    v2["lan_relay_port"] = portToUse
                    v2["lan_relay_token"] = tok
                    s2["voice"] = v2
                    commitOk = engine.updateSettingsDict(s2)
                    if !commitOk {
                        _ = engine.voiceStopLanRelay()
                    }
                }
                let st = engine.voiceStatus()
                DispatchQueue.main.async {
                    statusDict = st
                    if !ok {
                        lanRelayEnabled = false
                        noticeText = "启动中继失败：\((res["error"] as? String) ?? "端口被占用")"
                        noticeIsError = true
                    } else if !commitOk {
                        lanRelayEnabled = false
                        noticeText = "保存中继状态失败，已停止中继服务。"
                        noticeIsError = true
                    } else {
                        lanRelayEnabled = true
                        noticeText = "局域网语音中继已启动（端口 :\(portToUse)）。"
                        noticeIsError = false
                    }
                }
            }
        }
    }
}
