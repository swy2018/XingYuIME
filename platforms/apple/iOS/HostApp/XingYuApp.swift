import SwiftUI
import UIKit

@main
struct XingYuIOSApp: App {
    @StateObject private var store = HostSettingsStore()

    var body: some Scene {
        WindowGroup {
            HostRootView(store: store)
        }
    }
}

final class HostSettingsStore: ObservableObject {
    let engine: XingYuEngine
    let builtinSkins: [SkinPresetItem]

    @Published var inputMode: String = "quanpin"
    @Published var shuangpinScheme: String = "xiaohe"
    @Published var fullPinyinPreedit: Bool = true
    @Published var superJianpin: Bool = true
    @Published var lastInitial: Bool = true
    @Published var fuzzyEnabled: Bool = false
    @Published var emojiEnabled: Bool = true
    @Published var smartPunct: Bool = true
    @Published var pairCompletion: Bool = false
    @Published var themeId: String = "porcelain_slate_light"
    @Published var aiEnabled: Bool = false
    // B12A: Draft AI fields isolated from committed state so toggling unrelated settings
    // NEVER persists an unconfirmed AI URL alongside the old origin's token!
    @Published var draftAiUrl: String = ""
    @Published var draftAiToken: String = ""
    @Published var syncServerUrl: String = ""
    @Published var syncSettingsEnabled: Bool = true
    @Published var syncPrefsEnabled: Bool = true
    @Published var syncUserdbEnabled: Bool = true
    @Published var allowLanHttp: Bool = false
    @Published var loggedInUser: String? = nil
    @Published var loggedInUserId: String = ""
    @Published var loggedInServerUrl: String = ""
    @Published var syncRev: Int = 0
    @Published var extraDicts: [[String: Any]] = []

    private var committedAiUrl: String = ""
    private var committedAiToken: String = ""
    private var savedAiOrigin: String = ""

    init() {
        self.engine = XingYuEngine(dataDir: XingYuSharedStorage.hostPrimaryDirectory())
        self.builtinSkins = XingYuEngine.builtinSkins()
        reload()
    }

    func reload() {
        let s = engine.settingsDict()
        if let inp = s["input"] as? [String: Any] {
            inputMode = (inp["input_mode"] as? String) ?? "quanpin"
            shuangpinScheme = (inp["shuangpin_scheme"] as? String) ?? "xiaohe"
            fullPinyinPreedit = (inp["full_pinyin_preedit"] as? Bool) ?? true
            superJianpin = (inp["super_jianpin"] as? Bool) ?? true
            lastInitial = (inp["last_initial_enabled"] as? Bool) ?? true
            emojiEnabled = (inp["emoji_enabled"] as? Bool) ?? true
            smartPunct = (inp["smart_punct_after_number"] as? Bool) ?? true
            pairCompletion = (inp["symbol_pair_completion"] as? Bool) ?? false
            if let fz = inp["fuzzy"] as? [String: Any] {
                fuzzyEnabled = (fz["enabled"] as? Bool) ?? false
            }
        }
        if let ap = s["appearance"] as? [String: Any] {
            themeId = (ap["theme"] as? String) ?? "porcelain_slate_light"
        }
        if let ai = s["ai"] as? [String: Any] {
            aiEnabled = (ai["enabled"] as? Bool) ?? false
            let url = (ai["endpoint_url"] as? String) ?? ""
            let tok = (ai["api_token"] as? String) ?? ""
            committedAiUrl = url
            committedAiToken = tok
            draftAiUrl = url
            draftAiToken = tok
            savedAiOrigin = Self.endpointOrigin(url)
        }
        if let sy = s["sync"] as? [String: Any] {
            syncServerUrl = (sy["server_url"] as? String) ?? ""
            syncSettingsEnabled = (sy["sync_settings"] as? Bool) ?? true
            syncPrefsEnabled = (sy["sync_prefs"] as? Bool) ?? true
            syncUserdbEnabled = (sy["sync_userdb"] as? Bool) ?? true
            allowLanHttp = (sy["allow_lan_http"] as? Bool) ?? false
        }
        let sess = engine.sessionDict()
        syncRev = (sess["sync_rev"] as? Int) ?? 0
        if (sess["logged_in"] as? Bool) == true, let u = sess["user"] as? [String: Any] {
            loggedInUser = u["username"] as? String
            loggedInUserId = (u["user_id"] as? String) ?? ""
            loggedInServerUrl = (sess["server_url"] as? String) ?? ""
        } else {
            loggedInUser = nil
            loggedInUserId = ""
            loggedInServerUrl = ""
        }
        extraDicts = engine.listExtraDicts()
    }

    static func endpointOrigin(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let comps = URLComponents(string: trimmed),
              let scheme = comps.scheme?.lowercased(),
              let host = comps.host?.lowercased(), !host.isEmpty else {
            return trimmed.lowercased()
        }
        let port = comps.port ?? (scheme == "https" ? 443 : (scheme == "http" ? 80 : -1))
        return "\(scheme)://\(host):\(port)"
    }

    // B12A: Promote draft AI URL/Token ONLY AFTER disk persistence succeeds; revert on failure!
    func saveAiDraftWithOriginGuard() -> (Bool, String?) {
        let trimmedUrl = draftAiUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedToken = draftAiToken.trimmingCharacters(in: .whitespacesAndNewlines)
        let newOrigin = Self.endpointOrigin(trimmedUrl)
        let prevUrl = committedAiUrl
        let prevTok = committedAiToken
        let prevOrigin = savedAiOrigin

        if !prevOrigin.isEmpty && newOrigin != prevOrigin &&
            !prevTok.isEmpty && trimmedToken == prevTok {
            draftAiToken = ""
            committedAiUrl = trimmedUrl
            committedAiToken = ""
            savedAiOrigin = newOrigin
            if !save() {
                committedAiUrl = prevUrl
                committedAiToken = prevTok
                savedAiOrigin = prevOrigin
                return (false, "❌ 保存失败，已还原原 AI 配置")
            }
            return (false, "⚠️ AI 接口来源已变更，已清空旧 Token，请重新填写后再操作")
        }
        committedAiUrl = trimmedUrl
        committedAiToken = trimmedToken
        savedAiOrigin = newOrigin
        if !save() {
            committedAiUrl = prevUrl
            committedAiToken = prevTok
            savedAiOrigin = prevOrigin
            return (false, "❌ 保存配置失败，已还原原 AI 配置")
        }
        return (true, nil)
    }

    @discardableResult
    func save() -> Bool {
        var s = engine.settingsDict()
        var inp = (s["input"] as? [String: Any]) ?? [:]
        inp["input_mode"] = inputMode
        inp["shuangpin_scheme"] = shuangpinScheme
        inp["full_pinyin_preedit"] = fullPinyinPreedit
        inp["super_jianpin"] = superJianpin
        inp["last_initial_enabled"] = lastInitial
        inp["emoji_enabled"] = emojiEnabled
        inp["smart_punct_after_number"] = smartPunct
        inp["symbol_pair_completion"] = pairCompletion
        var fz = (inp["fuzzy"] as? [String: Any]) ?? [:]
        fz["enabled"] = fuzzyEnabled
        let fuzzyKeys = ["z_zh", "c_ch", "s_sh", "l_n", "f_h", "r_l", "an_ang", "en_eng", "in_ing", "ian_iang", "uan_uang"]
        if fuzzyEnabled && !fuzzyKeys.contains(where: { (fz[$0] as? Bool) == true }) {
            for k in fuzzyKeys { fz[k] = true }
        }
        inp["fuzzy"] = fz
        s["input"] = inp

        var ap = (s["appearance"] as? [String: Any]) ?? [:]
        ap["theme"] = themeId
        ap["font_family"] = "system"
        s["appearance"] = ap

        // B12A: Persist ONLY validated committed AI URL/Token with universal origin guard
        let existingAi = (s["ai"] as? [String: Any]) ?? [:]
        let diskUrl = (existingAi["endpoint_url"] as? String) ?? ""
        let diskTok = (existingAi["api_token"] as? String) ?? ""
        let safeUrl = committedAiUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        var safeTok = committedAiToken.trimmingCharacters(in: .whitespacesAndNewlines)
        if !diskUrl.isEmpty && Self.endpointOrigin(safeUrl) != Self.endpointOrigin(diskUrl) &&
            !diskTok.isEmpty && safeTok == diskTok {
            safeTok = ""
            committedAiToken = ""
            draftAiToken = ""
        }
        var ai = existingAi
        ai["enabled"] = aiEnabled
        ai["endpoint_url"] = safeUrl
        ai["api_token"] = safeTok
        s["ai"] = ai

        var sy = (s["sync"] as? [String: Any]) ?? [:]
        sy["server_url"] = syncServerUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        sy["sync_settings"] = syncSettingsEnabled
        sy["sync_prefs"] = syncPrefsEnabled
        sy["sync_userdb"] = syncUserdbEnabled
        sy["allow_lan_http"] = allowLanHttp
        s["sync"] = sy

        let ok = engine.updateSettingsDict(s)
        if ok {
            // B13/B15A/NEW-SYNC01: Publish sanitized settings + host_meta + CRDT prefs (+ optional user_freq)
            XingYuSharedStorage.publishSanitizedSnapshotFromHost(privateDir: engine.dataDir)
        }
        return ok
    }
}

struct HostRootView: View {
    @ObservedObject var store: HostSettingsStore
    @State private var sandboxText: String = ""
    @State private var aiHealthStatus: String = ""
    @State private var username: String = ""
    @State private var email: String = ""
    @State private var password: String = ""
    @State private var accountStatus: String = ""
    @State private var authBusy: Bool = false
    @State private var showDeleteAlert: Bool = false
    @State private var dictBusyId: String? = nil
    @State private var dictStatus: String = ""

    private let shuangpinOptions: [(String, String)] = [
        ("xiaohe", "小鹤双拼"), ("ziranma", "自然码"), ("sogou", "搜狗双拼"), ("ms", "微软双拼"),
        ("abc", "智能 ABC"), ("ziguang", "紫光双拼"), ("pyjj", "拼音加加"), ("gb", "国标双拼"),
    ]

    var body: some View {
        TabView {
            setupAndInputTab
                .tabItem { Label("方案上手", systemImage: "keyboard") }
            dictsTab
                .tabItem { Label("专业词库", systemImage: "books.vertical") }
            skinsTab
                .tabItem { Label("13套皮肤", systemImage: "paintpalette") }
            aiAndSyncTab
                .tabItem { Label("AI与同步", systemImage: "sparkles") }
            privacyTab
                .tabItem { Label("隐私开源", systemImage: "hand.raised") }
        }
    }

    private var setupAndInputTab: some View {
        NavigationStack {
            Form {
                Section("两步启用星语三语键盘（离线即用，零广告零遥测）") {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("1. 打开系统「设置 → 通用 → 键盘 → 键盘 → 添加新键盘 → 星语输入法」")
                        Text("2. 无需开启「允许完全访问」即可完整使用全拼、8 套双拼、完整日语、台湾繁体、变音字母与 13 套皮肤。")
                            .foregroundColor(.secondary)
                        Text("（仅当您主动使用自托管 AI 混输或五端云同步时，才需按需开启「允许完全访问」。）")
                            .font(.footnote)
                            .foregroundColor(.secondary)
                    }
                    .font(.subheadline)

                    Button("前往 iOS 系统设置") {
                        if let url = URL(string: UIApplication.openSettingsURLString) {
                            UIApplication.shared.open(url)
                        }
                    }

                    TextField("在此试打体验星语输入法（中/英/日/双拼/表情）…", text: $sandboxText)
                        .textFieldStyle(.roundedBorder)
                }

                Section("拼音方案（全拼 & 全部 8 套主流双拼）") {
                    Picker("输入模式", selection: $store.inputMode) {
                        Text("全拼（默认）").tag("quanpin")
                        Text("双拼").tag("shuangpin")
                    }
                    .pickerStyle(.segmented)
                    .onChange(of: store.inputMode) { _ in _ = store.save() }

                    if store.inputMode == "shuangpin" {
                        Picker("双拼方案", selection: $store.shuangpinScheme) {
                            ForEach(shuangpinOptions, id: \.0) { id, label in
                                Text(label).tag(id)
                            }
                        }
                        .onChange(of: store.shuangpinScheme) { _ in _ = store.save() }
                        Toggle("双拼展开全拼提示 [wo'shi]", isOn: $store.fullPinyinPreedit)
                            .onChange(of: store.fullPinyinPreedit) { _ in _ = store.save() }
                    } else {
                        Toggle("全拼超级简拼（rwkk → 让我看看）", isOn: $store.superJianpin)
                            .onChange(of: store.superJianpin) { _ in _ = store.save() }
                    }

                    Toggle("末字首字母匹配（bir → 比如）", isOn: $store.lastInitial)
                        .onChange(of: store.lastInitial) { _ in _ = store.save() }
                    Toggle("模糊音容错（11 组声韵母）", isOn: $store.fuzzyEnabled)
                        .onChange(of: store.fuzzyEnabled) { _ in _ = store.save() }
                }

                Section("专业输入增强") {
                    Toggle("Emoji 与国旗候选（含 🇹🇼🇯🇵🇺🇸🇨🇳）", isOn: $store.emojiEnabled)
                        .onChange(of: store.emojiEnabled) { _ in _ = store.save() }
                    Toggle("数字后智能半角标点（3.14 / 12:30）", isOn: $store.smartPunct)
                        .onChange(of: store.smartPunct) { _ in _ = store.save() }
                    Toggle("中文成对括号/引号补全", isOn: $store.pairCompletion)
                        .onChange(of: store.pairCompletion) { _ in _ = store.save() }
                }
            }
            .navigationTitle("星语输入法")
        }
    }

    private var dictsTab: some View {
        NavigationStack {
            Form {
                Section("个人词库隐私隔离") {
                    Text("您的个人常用词频与置顶/删词习惯默认仅保存于本机沙盒。登录云同步后仅本人账号私有同步，绝不向其他用户共享；开源仓库不含任何个人词库。")
                        .font(.footnote)
                        .foregroundColor(.secondary)
                }

                Section("万象官方专业词库（全部 7 套自选下载 · CC-BY-4.0）") {
                    ForEach(Array(store.extraDicts.enumerated()), id: \.offset) { _, item in
                        let id = (item["id"] as? String) ?? ""
                        let name = (item["name"] as? String) ?? id
                        let desc = (item["description"] as? String) ?? ""
                        let approx = (item["approx_size"] as? String) ?? ""
                        let installed = (item["installed"] as? Bool) ?? false
                        let count = (item["entry_count"] as? Int) ?? 0

                        HStack {
                            VStack(alignment: .leading, spacing: 3) {
                                HStack(spacing: 6) {
                                    Text(name).font(.subheadline.bold())
                                    Text(installed ? "已装 · \(count) 词" : approx)
                                        .font(.caption)
                                        .foregroundColor(installed ? .green : .secondary)
                                }
                                Text(desc).font(.caption).foregroundColor(.secondary)
                            }
                            Spacer()
                            if installed {
                                Button("移除", role: .destructive) {
                                    toggleExtraDict(id: id, install: false)
                                }
                                .buttonStyle(.borderless)
                                .disabled(dictBusyId != nil)
                            } else {
                                Button(dictBusyId == id ? "下载中..." : "安装") {
                                    toggleExtraDict(id: id, install: true)
                                }
                                .buttonStyle(.borderless)
                                .disabled(dictBusyId != nil)
                            }
                        }
                    }
                    if !dictStatus.isEmpty {
                        Text(dictStatus).font(.footnote).foregroundColor(.secondary)
                    }
                }
            }
            .navigationTitle("专业词库")
        }
    }

    private func toggleExtraDict(id: String, install: Bool) {
        dictBusyId = id
        dictStatus = install ? "正在从 GitHub 下载词库 \(id)..." : "正在移除词库 \(id)..."
        DispatchQueue.global(qos: .userInitiated).async {
            let res = install ? store.engine.installExtraDict(id) : store.engine.removeExtraDict(id)
            if (res["ok"] as? Bool) == true {
                XingYuSharedStorage.publishSanitizedSnapshotFromHost(privateDir: store.engine.dataDir)
            }
            let updated = store.engine.listExtraDicts()
            DispatchQueue.main.async {
                dictBusyId = nil
                store.extraDicts = updated
                if (res["ok"] as? Bool) == true {
                    dictStatus = install ? "✅ 词库安装完成" : "✅ 词库已移除"
                } else {
                    dictStatus = "❌ \((res["error"] as? String) ?? "操作失败")"
                }
            }
        }
    }

    private var skinsTab: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text("默认使用 Apple 系统字体（SF / 苹方），13 套商业级主题五端同步。")
                        .font(.footnote)
                        .foregroundColor(.secondary)
                        .padding(.horizontal)

                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 165), spacing: 12)], spacing: 12) {
                        ForEach(store.builtinSkins) { skin in
                            let selected = skin.id == store.themeId
                            Button {
                                store.themeId = skin.id
                                _ = store.save()
                            } label: {
                                VStack(alignment: .leading, spacing: 8) {
                                    HStack {
                                        Text("1.星语")
                                            .font(.system(size: 13, weight: .semibold))
                                            .foregroundColor(HexColor.swiftUI(skin.hiliteText))
                                            .padding(.horizontal, 7)
                                            .padding(.vertical, 3)
                                            .background(HexColor.swiftUI(skin.hiliteBg))
                                            .cornerRadius(6)
                                        Text("2.三语")
                                            .font(.system(size: 13))
                                            .foregroundColor(HexColor.swiftUI(skin.textColor, opacityMultiplier: 0.78))
                                        Spacer()
                                    }
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(selected ? "✓ \(skin.name)" : skin.name)
                                            .font(.system(size: 14, weight: .bold))
                                            .foregroundColor(HexColor.swiftUI(skin.textColor))
                                        Text(skin.tagline)
                                            .font(.system(size: 11))
                                            .foregroundColor(HexColor.swiftUI(skin.textColor, opacityMultiplier: 0.7))
                                            .lineLimit(1)
                                    }
                                }
                                .padding(12)
                                .background(HexColor.swiftUI(skin.panelBg))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 12)
                                        .stroke(
                                            HexColor.swiftUI(selected ? skin.accentColor : skin.panelBorder),
                                            lineWidth: selected ? 2.5 : 1
                                        )
                                )
                                .cornerRadius(12)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.horizontal)
                }
                .padding(.vertical)
            }
            .navigationTitle("13 套内置皮肤")
        }
    }

    private var aiAndSyncTab: some View {
        NavigationStack {
            Form {
                Section("中·英·日 AI 混输（按需显式触发）") {
                    Toggle("在键盘候选栏显示 ✨AI 按钮", isOn: $store.aiEnabled)
                        .onChange(of: store.aiEnabled) { _ in _ = store.save() }
                    TextField("AI 接口地址（自托管 NAS / Ollama / OpenAI 兼容）", text: $store.draftAiUrl)
                        .keyboardType(.URL)
                        .autocapitalization(.none)
                        .disableAutocorrection(true)
                    SecureField("API Token（仅存主应用，绝不复制到键盘扩展或云同步）", text: $store.draftAiToken)
                    Text("安全提示：键盘扩展受沙盒隔离不读取主应用 API Token；如需在 iOS 键盘使用 AI 混输，建议配置局域网免 Token 自托管节点。")
                        .font(.caption)
                        .foregroundColor(.secondary)
                    HStack {
                        Button("保存 AI 配置") {
                            let (ok, msg) = store.saveAiDraftWithOriginGuard()
                            aiHealthStatus = msg ?? (ok ? "✅ 已保存" : "❌ 保存配置失败")
                        }
                        .buttonStyle(.borderless)
                        Spacer()
                        Button("检测连通性") {
                            let (ok, msg) = store.saveAiDraftWithOriginGuard()
                            guard ok else {
                                aiHealthStatus = msg ?? "❌ 保存配置失败，已中止检测"
                                return
                            }
                            aiHealthStatus = "检测中..."
                            DispatchQueue.global(qos: .userInitiated).async {
                                let rep = store.engine.aiHealth()
                                let ok = (rep["reachable"] as? Bool) ?? false
                                let ms = (rep["latency_ms"] as? Int) ?? 0
                                let detail = (rep["detail"] as? String) ?? ""
                                DispatchQueue.main.async {
                                    aiHealthStatus = ok ? "✅ 在线 \(ms)ms" : "❌ \(detail)"
                                }
                            }
                        }
                        .buttonStyle(.borderless)
                    }
                    if !aiHealthStatus.isEmpty {
                        Text(aiHealthStatus).font(.footnote).foregroundColor(.secondary)
                    }
                }

                Section("同步范围控制（仅同步勾选项目 · 账号间严格隔离）") {
                    Toggle("同步输入方案与皮肤设置（不含本机 AI 开关/地址/Token）",
                           isOn: Binding(
                               get: { store.syncSettingsEnabled },
                               set: { newVal in
                                   let oldVal = store.syncSettingsEnabled
                                   guard newVal != oldVal else { return }
                                   store.syncSettingsEnabled = newVal
                                   if !store.save() {
                                       store.syncSettingsEnabled = oldVal
                                       accountStatus = "❌ 保存同步选项失败，已还原"
                                   }
                               }
                           ))
                    Toggle("同步置顶 / 排序 / 删词偏好",
                           isOn: Binding(
                               get: { store.syncPrefsEnabled },
                               set: { newVal in
                                   let oldVal = store.syncPrefsEnabled
                                   guard newVal != oldVal else { return }
                                   store.syncPrefsEnabled = newVal
                                   if !store.save() {
                                       store.syncPrefsEnabled = oldVal
                                       accountStatus = "❌ 保存同步选项失败，已还原"
                                   }
                               }
                           ))
                    Toggle("同步本人私有学习词频快照",
                           isOn: Binding(
                               get: { store.syncUserdbEnabled },
                               set: { newVal in
                                   let oldVal = store.syncUserdbEnabled
                                   guard newVal != oldVal else { return }
                                   store.syncUserdbEnabled = newVal
                                   if !store.save() {
                                       store.syncUserdbEnabled = oldVal
                                       accountStatus = "❌ 保存同步选项失败，已还原"
                                   }
                               }
                           ))
                    Toggle("允许局域网/自托管 HTTP 明文节点（默认强制 HTTPS/TLS）",
                           isOn: Binding(
                               get: { store.allowLanHttp },
                               set: { newVal in
                                   let oldVal = store.allowLanHttp
                                   guard newVal != oldVal else { return }
                                   store.allowLanHttp = newVal
                                   if !store.save() {
                                       store.allowLanHttp = oldVal
                                       accountStatus = "❌ 保存协议选项失败，已还原"
                                   }
                               }
                           ))
                }

                Section("五端云同步用户中心（可选）") {
                    if let user = store.loggedInUser {
                        Text("已登录：\(user) · Rev.\(store.syncRev)")
                            .font(.headline)
                        Button("立即全端同步") {
                            guard !authBusy else { return }
                            let includeFreq = store.syncUserdbEnabled
                            authBusy = true
                            accountStatus = "同步中..."
                            DispatchQueue.global(qos: .userInitiated).async {
                                // B15A + NEW-SYNC01: Merge extension prefs (+ user_freq if consented) into Host BEFORE cloud sync!
                                // Abort sync if App Group merge or disk reload fails so stale/unconsented data is NEVER uploaded!
                                guard XingYuSharedStorage.mergeExtensionDataIntoHost(
                                    privateDir: store.engine.dataDir,
                                    includeUserFreq: includeFreq
                                ), store.engine.reloadSettings() else {
                                    DispatchQueue.main.async {
                                        authBusy = false
                                        accountStatus = "❌ 合并键盘扩展数据或重载本地配置失败，已中止同步"
                                    }
                                    return
                                }
                                let res = store.engine.syncNow()
                                if (res["ok"] as? Bool) == true {
                                    XingYuSharedStorage.publishSanitizedSnapshotFromHost(privateDir: store.engine.dataDir)
                                }
                                DispatchQueue.main.async {
                                    authBusy = false
                                    if (res["ok"] as? Bool) == true {
                                        store.reload()
                                        accountStatus = "✅ 同步完成"
                                    } else {
                                        accountStatus = "❌ \((res["error"] as? String) ?? "同步失败")"
                                    }
                                }
                            }
                        }
                        .disabled(authBusy)
                        Button("退出登录") {
                            if store.engine.authLogout() {
                                // PRIV01-E: Immediately publish new local profile snapshot to App Group!
                                XingYuSharedStorage.publishSanitizedSnapshotFromHost(privateDir: store.engine.dataDir)
                                store.reload()
                                accountStatus = "已退出登录（个人词库保留在本机）"
                            } else {
                                accountStatus = "❌ 退出登录失败"
                            }
                        }
                        .disabled(authBusy)
                        Button("永久注销并删除账号", role: .destructive) {
                            showDeleteAlert = true
                        }
                        .disabled(authBusy)
                    } else {
                        TextField("同步服务器地址（自托管 HTTPS 节点）", text: $store.syncServerUrl)
                            .keyboardType(.URL)
                            .autocapitalization(.none)
                            .disableAutocorrection(true)
                        TextField("用户名（登录可填邮箱）", text: $username)
                            .autocapitalization(.none)
                            .disableAutocorrection(true)
                        TextField("邮箱（仅注册新账号填写）", text: $email)
                            .keyboardType(.emailAddress)
                            .autocapitalization(.none)
                            .disableAutocorrection(true)
                        SecureField("密码（至少 6 位）", text: $password)

                        HStack {
                            Button("登录") {
                                guard !authBusy else { return }
                                _ = store.save()
                                authBusy = true
                                accountStatus = "登录中..."
                                let dev = UIDevice.current.name
                                let plat = UIDevice.current.userInterfaceIdiom == .pad ? "ipados" : "ios"
                                let srv = store.syncServerUrl
                                let u = username
                                let pw = password
                                DispatchQueue.global(qos: .userInitiated).async {
                                    let res = store.engine.authLogin(
                                        serverUrl: srv, identifier: u, password: pw, deviceName: dev, platform: plat
                                    )
                                    if (res["ok"] as? Bool) == true {
                                        // PRIV01-E: Publish new account's profile_key snapshot to App Group immediately
                                        XingYuSharedStorage.publishSanitizedSnapshotFromHost(privateDir: store.engine.dataDir)
                                    }
                                    DispatchQueue.main.async {
                                        authBusy = false
                                        if (res["ok"] as? Bool) == true {
                                            password = ""
                                            store.reload()
                                            accountStatus = "✅ 登录成功"
                                        } else {
                                            accountStatus = "❌ \((res["error"] as? String) ?? "登录失败")"
                                        }
                                    }
                                }
                            }
                            .buttonStyle(.borderless)
                            .disabled(authBusy)

                            Spacer()

                            Button("注册新账号") {
                                guard !authBusy else { return }
                                _ = store.save()
                                authBusy = true
                                accountStatus = "注册中..."
                                let dev = UIDevice.current.name
                                let plat = UIDevice.current.userInterfaceIdiom == .pad ? "ipados" : "ios"
                                let srv = store.syncServerUrl
                                let u = username
                                let em = email
                                let pw = password
                                DispatchQueue.global(qos: .userInitiated).async {
                                    let res = store.engine.authRegister(
                                        serverUrl: srv, username: u, email: em, password: pw, deviceName: dev, platform: plat
                                    )
                                    if (res["ok"] as? Bool) == true {
                                        XingYuSharedStorage.publishSanitizedSnapshotFromHost(privateDir: store.engine.dataDir)
                                    }
                                    DispatchQueue.main.async {
                                        authBusy = false
                                        if (res["ok"] as? Bool) == true {
                                            password = ""
                                            store.reload()
                                            accountStatus = "✅ 注册并登录成功"
                                        } else {
                                            accountStatus = "❌ \((res["error"] as? String) ?? "注册失败")"
                                        }
                                    }
                                }
                            }
                            .buttonStyle(.borderless)
                            .disabled(authBusy)
                        }
                    }
                    if !accountStatus.isEmpty {
                        Text(accountStatus).font(.footnote).foregroundColor(.secondary)
                    }
                }
            }
            .navigationTitle("AI 混输与云同步")
            .alert("确认永久注销账号？", isPresented: $showDeleteAlert) {
                Button("取消", role: .cancel) {}
                Button("确认永久删除", role: .destructive) {
                    let uid = store.loggedInUserId
                    let srv = store.loggedInServerUrl
                    authBusy = true
                    DispatchQueue.global(qos: .userInitiated).async {
                        let res = store.engine.deleteAccountFor(expectedUserId: uid, expectedServerUrl: srv)
                        if (res["ok"] as? Bool) == true {
                            XingYuSharedStorage.publishSanitizedSnapshotFromHost(privateDir: store.engine.dataDir)
                        }
                        DispatchQueue.main.async {
                            authBusy = false
                            if (res["ok"] as? Bool) == true {
                                store.reload()
                                accountStatus = "✅ 账号及云端数据已永久删除"
                            } else {
                                accountStatus = "❌ \((res["error"] as? String) ?? "注销失败")"
                            }
                        }
                    }
                }
            } message: {
                Text("此操作将立即从同步服务器永久删除您的账号、设备绑定记录与云端词库偏好，且不可撤销。")
            }
        }
    }

    private var privacyTab: some View {
        NavigationStack {
            List {
                Section("隐私承诺（零遥测 · 零广告 · 零追踪）") {
                    Text("• 键盘扩展（Keyboard Extension）：默认 100% 离线运行于私有沙盒，无需开启「允许完全访问」即可完整使用全拼、8 套双拼、完整日语、台湾繁体与词频学习，不读取周围文本，也不联网。\n• 个人词库隔离：个人学习词频与偏好未登录仅存本机，登录后仅本人账号私有同步，绝不共享给其他用户。\n• 仅当您在系统键盘设置中主动开启「允许完全访问」且点击「✨AI」按钮时，键盘扩展才会将当前正在输入的拼音串发送至您自行配置的 AI 推理地址。\n• 主应用（Host App）：负责方案管理、专业扩展词库按需下载、皮肤切换，以及可选的自托管云同步账号登录/同步/注销（凭证仅存主应用，绝不复制给键盘扩展）。\n• 密码框自动隔离：检测到系统安全密码栏时强制禁用组词、词频学习与 AI 混输。")
                        .font(.subheadline)
                        .foregroundColor(.secondary)
                    if let privacyUrl = URL(string: "https://github.com/swy2018/XingYuIME/blob/main/PRIVACY.md") {
                        Link("在线查看完整隐私政策 (PRIVACY.md)", destination: privacyUrl)
                    }
                }
                Section("开源与致谢") {
                    Text("许可证：Apache License 2.0\n内置精简开源词库与可选 7 套专业词库源自 CC-BY-4.0 万象拼音词库，完整开源归属与依赖清单见仓库 THIRD_PARTY_NOTICES.md。")
                        .font(.footnote)
                        .foregroundColor(.secondary)
                    if let repoUrl = URL(string: "https://github.com/swy2018/XingYuIME") {
                        Link("访问 GitHub 开源仓库 (swy2018/XingYuIME)", destination: repoUrl)
                    }
                }
            }
            .navigationTitle("隐私与开源")
        }
    }
}
