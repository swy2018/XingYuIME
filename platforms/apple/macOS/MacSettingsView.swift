import SwiftUI

struct MacSettingsView: View {
    let engine: XingYuEngine

    @State private var selectedTab: Int = 0
    @State private var inputMode: String = "quanpin"
    @State private var shuangpinScheme: String = "xiaohe"
    @State private var fullPinyinPreedit: Bool = true
    @State private var superJianpin: Bool = true
    @State private var lastInitial: Bool = true
    @State private var emojiEnabled: Bool = true
    @State private var smartPunct: Bool = true
    @State private var pairCompletion: Bool = false
    @State private var fuzzyEnabled: Bool = false
    @State private var themeId: String = "porcelain_slate_light"
    @State private var aiEnabled: Bool = false
    // B12A: Isolate uncommitted AI draft fields from committed settings so toggling unrelated switches
    // can NEVER save an unconfirmed AI URL together with the previous origin's API token!
    @State private var draftAiUrl: String = ""
    @State private var draftAiToken: String = ""
    @State private var committedAiUrl: String = ""
    @State private var committedAiToken: String = ""
    @State private var savedAiOrigin: String = ""
    @State private var aiHealthText: String = ""
    @State private var syncServerUrl: String = ""
    @State private var syncSettingsEnabled: Bool = true
    @State private var syncPrefsEnabled: Bool = true
    @State private var syncUserdbEnabled: Bool = true
    @State private var allowLanHttp: Bool = false
    @State private var username: String = ""
    @State private var email: String = ""
    @State private var password: String = ""
    @State private var loggedInUser: String? = nil
    @State private var loggedInUserId: String = ""
    @State private var loggedInServerUrl: String = ""
    @State private var authBusy: Bool = false
    @State private var syncStatus: String = ""
    @State private var showDeleteConfirm: Bool = false
    @State private var extraDicts: [[String: Any]] = []
    @State private var dictBusyId: String? = nil
    @State private var dictStatus: String = ""
    @State private var isLoading: Bool = false
    @StateObject private var updater = MacUpdater()

    private let skins: [SkinPresetItem] = XingYuEngine.builtinSkins()
    private let shuangpinOptions: [(String, String)] = [
        ("xiaohe", "小鹤双拼"), ("ziranma", "自然码"), ("sogou", "搜狗双拼"), ("ms", "微软双拼"),
        ("abc", "智能 ABC"), ("ziguang", "紫光双拼"), ("pyjj", "拼音加加"), ("gb", "国标双拼"),
    ]

    var body: some View {
        TabView(selection: $selectedTab) {
            inputTab
                .tabItem { Label("输入方案", systemImage: "keyboard") }
                .tag(0)
            dictsTab
                .tabItem { Label("专业词库", systemImage: "books.vertical") }
                .tag(1)
            skinsTab
                .tabItem { Label("13套皮肤", systemImage: "paintbrush") }
                .tag(2)
            aiTab
                .tabItem { Label("AI 混输", systemImage: "sparkles") }
                .tag(3)
            accountTab
                .tabItem { Label("云同步账号", systemImage: "icloud") }
                .tag(4)
            privacyTab
                .tabItem { Label("更新与关于", systemImage: "arrow.triangle.2.circlepath.circle") }
                .tag(5)
        }
        .padding(16)
        .onAppear(perform: loadFromEngine)
    }

    private var inputTab: some View {
        Form {
            Section("拼音输入方案（默认全拼 · 支持全 8 套双拼秒切）") {
                Picker("输入模式", selection: $inputMode) {
                    Text("全拼模式（默认）").tag("quanpin")
                    Text("双拼模式").tag("shuangpin")
                }
                .pickerStyle(.segmented)
                .onChange(of: inputMode) { _ in _ = persistSettings() }

                if inputMode == "shuangpin" {
                    Picker("双拼方案", selection: $shuangpinScheme) {
                        ForEach(shuangpinOptions, id: \.0) { id, label in
                            Text(label).tag(id)
                        }
                    }
                    .onChange(of: shuangpinScheme) { _ in _ = persistSettings() }
                    Toggle("双拼预输入展开全拼提示 [wo'shi]", isOn: $fullPinyinPreedit)
                        .onChange(of: fullPinyinPreedit) { _ in _ = persistSettings() }
                } else {
                    Toggle("全拼超级简拼（如 rwkk → 让我看看）", isOn: $superJianpin)
                        .onChange(of: superJianpin) { _ in _ = persistSettings() }
                }

                Toggle("末字首字母匹配（如 bir → 比如）", isOn: $lastInitial)
                    .onChange(of: lastInitial) { _ in _ = persistSettings() }
                Toggle("模糊音容错（11 组声韵母）", isOn: $fuzzyEnabled)
                    .onChange(of: fuzzyEnabled) { _ in _ = persistSettings() }
            }

            Section("三语专业特性与智能标点") {
                Toggle("展示 Emoji 候选", isOn: $emojiEnabled)
                    .onChange(of: emojiEnabled) { _ in _ = persistSettings() }
                Toggle("数字后智能半角标点（如 3.14 / 12:30）", isOn: $smartPunct)
                    .onChange(of: smartPunct) { _ in _ = persistSettings() }
                Toggle("中文括号/引号成对自动补全", isOn: $pairCompletion)
                    .onChange(of: pairCompletion) { _ in _ = persistSettings() }
                Text("快捷键：Shift 轻触切中/英 · ⌃⇧F 切台湾繁体 · ⌃⇧J 切完整日语 · ⌃⇧' 欧洲变音字母 · [ / ] 以词定字 · Tab 触发 AI 混输")
                    .font(.footnote)
                    .foregroundColor(.secondary)
            }
        }
        .formStyle(.grouped)
    }

    private var dictsTab: some View {
        Form {
            Section("个人词库严格隐私隔离") {
                Text("您的个人常用词频、置顶与删词偏好默认仅保存在本机。登录云同步后仅在您本人的账号下私有同步，绝不向其他用户共享；公开开源仓库不含任何个人词库。")
                    .font(.footnote)
                    .foregroundColor(.secondary)
            }

            Section("万象官方专业扩展词库（全部 7 套 · 按需下载 · CC-BY-4.0）") {
                if extraDicts.isEmpty {
                    Text("正在读取词库目录…").font(.footnote).foregroundColor(.secondary)
                } else {
                    ForEach(Array(extraDicts.enumerated()), id: \.offset) { _, item in
                        let id = (item["id"] as? String) ?? ""
                        let name = (item["name"] as? String) ?? id
                        let desc = (item["description"] as? String) ?? ""
                        let approx = (item["approx_size"] as? String) ?? ""
                        let installed = (item["installed"] as? Bool) ?? false
                        let count = (item["entry_count"] as? Int) ?? 0

                        HStack(alignment: .center, spacing: 12) {
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Text(name).font(.system(size: 13.5, weight: .semibold))
                                    Text(installed ? "已安装 · \(count) 词" : approx)
                                        .font(.caption)
                                        .foregroundColor(installed ? .green : .secondary)
                                }
                                Text(desc)
                                    .font(.caption)
                                    .foregroundColor(.secondary)
                            }
                            Spacer()
                            if installed {
                                Button("移除", role: .destructive) {
                                    toggleExtraDict(id: id, install: false)
                                }
                                .buttonStyle(.borderless)
                                .disabled(dictBusyId != nil)
                            } else {
                                Button(dictBusyId == id ? "下载中..." : "下载安装") {
                                    toggleExtraDict(id: id, install: true)
                                }
                                .buttonStyle(.borderless)
                                .disabled(dictBusyId != nil)
                            }
                        }
                        .padding(.vertical, 2)
                    }
                }
                if !dictStatus.isEmpty {
                    Text(dictStatus).font(.footnote).foregroundColor(.secondary)
                }
            }
        }
        .formStyle(.grouped)
    }

    private func toggleExtraDict(id: String, install: Bool) {
        dictBusyId = id
        dictStatus = install ? "正在从 GitHub 下载词库 \(id)..." : "正在移除词库 \(id)..."
        DispatchQueue.global(qos: .userInitiated).async {
            let res = install ? engine.installExtraDict(id) : engine.removeExtraDict(id)
            let updated = engine.listExtraDicts()
            DispatchQueue.main.async {
                dictBusyId = nil
                extraDicts = updated
                if (res["ok"] as? Bool) == true {
                    dictStatus = install ? "✅ 词库安装完成并已即时生效" : "✅ 词库已移除"
                    NotificationCenter.default.post(
                        name: .xingYuSettingsDidChange,
                        object: nil,
                        userInfo: ["needsDiskReload": true]
                    )
                } else {
                    dictStatus = "❌ \((res["error"] as? String) ?? "操作失败")"
                }
            }
        }
    }

    private var skinsTab: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Text("13 套全端统一皮肤（默认跟随 macOS 系统字体）")
                    .font(.headline)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 220), spacing: 12)], spacing: 12) {
                    ForEach(skins) { skin in
                        let active = skin.id == themeId
                        Button {
                            themeId = skin.id
                            _ = persistSettings()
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
            .padding(4)
        }
    }

    private var aiTab: some View {
        Form {
            Section("中·英·日 AI 混输（按需 Tab 触发 · 默认关闭零联网）") {
                Toggle("启用 Tab 键触发 AI 混输", isOn: $aiEnabled)
                    .onChange(of: aiEnabled) { _ in _ = persistSettings() }
                TextField("推理接口地址（自托管 NAS / Ollama / OpenAI 兼容）", text: $draftAiUrl)
                SecureField("API Token（仅本地保存，绝不上传同步服务器）", text: $draftAiToken)
                HStack {
                    Button("保存配置") {
                        let (ok, msg) = saveAiDraftWithOriginGuard()
                        aiHealthText = msg ?? (ok ? "✅ 已保存" : "❌ 保存配置失败")
                    }
                    .buttonStyle(.borderless)
                    Button("检测连通性") {
                        let (ok, msg) = saveAiDraftWithOriginGuard()
                        guard ok else {
                            aiHealthText = msg ?? "❌ 保存配置失败，已中止检测"
                            return
                        }
                        aiHealthText = "检测中..."
                        DispatchQueue.global(qos: .userInitiated).async {
                            let rep = engine.aiHealth()
                            let ok = (rep["reachable"] as? Bool) ?? false
                            let ms = (rep["latency_ms"] as? Int) ?? 0
                            let detail = (rep["detail"] as? String) ?? ""
                            DispatchQueue.main.async {
                                aiHealthText = ok ? "✅ 接口在线 · \(ms) ms" : "❌ 未连通：\(detail)"
                            }
                        }
                    }
                    .buttonStyle(.borderless)
                    if !aiHealthText.isEmpty {
                        Text(aiHealthText).font(.footnote).foregroundColor(.secondary)
                    }
                }
            }
        }
        .formStyle(.grouped)
    }

    private func syncToggleBinding(_ get: @escaping () -> Bool, _ set: @escaping (Bool) -> Void, errMsg: String) -> Binding<Bool> {
        Binding(
            get: get,
            set: { newVal in
                let oldVal = get()
                guard newVal != oldVal else { return }
                set(newVal)
                if !persistSettings() {
                    set(oldVal)
                    syncStatus = errMsg
                }
            }
        )
    }

    private var accountTab: some View {
        Form {
            Section("同步范围控制（仅同步您勾选的数据 · 账号间严格隔离）") {
                Toggle("同步输入方案与皮肤设置（不含本机 AI 开关/地址/Token）",
                       isOn: syncToggleBinding({ syncSettingsEnabled }, { syncSettingsEnabled = $0 }, errMsg: "❌ 保存同步范围失败，已还原"))
                Toggle("同步置顶 / 排序 / 删词偏好",
                       isOn: syncToggleBinding({ syncPrefsEnabled }, { syncPrefsEnabled = $0 }, errMsg: "❌ 保存同步范围失败，已还原"))
                Toggle("同步本人私有学习词频快照",
                       isOn: syncToggleBinding({ syncUserdbEnabled }, { syncUserdbEnabled = $0 }, errMsg: "❌ 保存同步范围失败，已还原"))
                Toggle("允许局域网/自托管 HTTP 明文节点（默认强制 HTTPS/TLS）",
                       isOn: syncToggleBinding({ allowLanHttp }, { allowLanHttp = $0 }, errMsg: "❌ 保存协议设置失败，已还原"))
            }

            Section("五端云同步用户中心（自托管节点兼容）") {
                if let user = loggedInUser {
                    Text("已登录：\(user)").font(.headline)
                    HStack(spacing: 12) {
                        Button("立即五端同步") {
                            guard !authBusy else { return }
                            authBusy = true
                            syncStatus = "同步中..."
                            DispatchQueue.global(qos: .userInitiated).async {
                                let res = engine.syncNow()
                                DispatchQueue.main.async {
                                    authBusy = false
                                    if (res["ok"] as? Bool) == true {
                                        loadFromEngine()
                                        NotificationCenter.default.post(
                                            name: .xingYuSettingsDidChange,
                                            object: nil,
                                            userInfo: ["needsDiskReload": true]
                                        )
                                        syncStatus = "✅ 同步完成"
                                    } else {
                                        syncStatus = "❌ 同步失败：\((res["error"] as? String) ?? "")"
                                    }
                                }
                            }
                        }
                        .buttonStyle(.borderless)
                        .disabled(authBusy)

                        Button("退出登录") {
                            if engine.authLogout() {
                                loggedInUser = nil
                                loggedInUserId = ""
                                loggedInServerUrl = ""
                                syncStatus = "已退出登录（个人词库保留在本机）"
                            } else {
                                syncStatus = "❌ 退出登录失败"
                            }
                        }
                        .buttonStyle(.borderless)
                        .disabled(authBusy)

                        Button("永久注销删除账号", role: .destructive) {
                            showDeleteConfirm = true
                        }
                        .buttonStyle(.borderless)
                        .disabled(authBusy)
                    }
                } else {
                    TextField("同步服务器地址（默认需 HTTPS）", text: $syncServerUrl)
                    TextField("用户名（登录可填邮箱）", text: $username)
                    TextField("邮箱（仅注册填写）", text: $email)
                    SecureField("密码（至少 6 位）", text: $password)
                    HStack(spacing: 12) {
                        Button("登录") {
                            guard !authBusy else { return }
                            _ = persistSettings()
                            authBusy = true
                            syncStatus = "登录中..."
                            // AP-22: ProcessInfo.hostName never blocks main thread on mDNS/reverse-DNS lookup.
                            let dev = ProcessInfo.processInfo.hostName
                            let srv = syncServerUrl
                            let u = username
                            let pw = password
                            DispatchQueue.global(qos: .userInitiated).async {
                                let res = engine.authLogin(
                                    serverUrl: srv,
                                    identifier: u,
                                    password: pw,
                                    deviceName: dev,
                                    platform: "macos"
                                )
                                DispatchQueue.main.async {
                                    authBusy = false
                                    if (res["ok"] as? Bool) == true {
                                        password = ""
                                        loadFromEngine()
                                        syncStatus = "✅ 登录成功"
                                    } else {
                                        syncStatus = "❌ \((res["error"] as? String) ?? "登录失败")"
                                    }
                                }
                            }
                        }
                        .buttonStyle(.borderless)
                        .disabled(authBusy)

                        Button("注册新账号") {
                            guard !authBusy else { return }
                            _ = persistSettings()
                            authBusy = true
                            syncStatus = "注册中..."
                            let dev = ProcessInfo.processInfo.hostName
                            let srv = syncServerUrl
                            let u = username
                            let em = email
                            let pw = password
                            DispatchQueue.global(qos: .userInitiated).async {
                                let res = engine.authRegister(
                                    serverUrl: srv,
                                    username: u,
                                    email: em,
                                    password: pw,
                                    deviceName: dev,
                                    platform: "macos"
                                )
                                DispatchQueue.main.async {
                                    authBusy = false
                                    if (res["ok"] as? Bool) == true {
                                        password = ""
                                        loadFromEngine()
                                        syncStatus = "✅ 注册并登录成功"
                                    } else {
                                        syncStatus = "❌ \((res["error"] as? String) ?? "注册失败")"
                                    }
                                }
                            }
                        }
                        .buttonStyle(.borderless)
                        .disabled(authBusy)
                    }
                }
                if !syncStatus.isEmpty {
                    Text(syncStatus).font(.footnote).foregroundColor(.secondary)
                }
            }
        }
        .formStyle(.grouped)
        .alert("确认永久注销账号？", isPresented: $showDeleteConfirm) {
            Button("取消", role: .cancel) {}
            Button("确认永久删除", role: .destructive) {
                let uid = loggedInUserId
                let srv = loggedInServerUrl
                authBusy = true
                DispatchQueue.global(qos: .userInitiated).async {
                    let res = engine.deleteAccountFor(expectedUserId: uid, expectedServerUrl: srv)
                    DispatchQueue.main.async {
                        authBusy = false
                        if (res["ok"] as? Bool) == true {
                            loggedInUser = nil
                            loggedInUserId = ""
                            loggedInServerUrl = ""
                            syncStatus = "✅ 账号及云端数据已永久删除"
                        } else {
                            syncStatus = "❌ 注销失败：\((res["error"] as? String) ?? "")"
                        }
                    }
                }
            }
        } message: {
            Text("此操作将永久删除同步服务器上的全部账号、设备与词库偏好，不可撤销。")
        }
    }

    private var privacyTab: some View {
        Form {
            Section("版本与应用内安全自更新") {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        Text("星语输入法 · macOS Universal2 (Apple Silicon & Intel)")
                            .font(.headline)
                        Text("当前版本：v\(updater.currentVersion) · 更新前强制校验 SHA-256 与 Apple Developer ID 签名")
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
                            Text("新版本 v\(info.latestVersion)")
                                .font(.subheadline.bold())
                            Button("校验并一键安装更新") {
                                updater.downloadAndInstallUpdate()
                            }
                            .buttonStyle(.borderedProminent)
                            .disabled(updater.isBusy)
                            if let url = URL(string: info.releaseUrl) {
                                Link("查看发布说明", destination: url)
                                    .font(.caption)
                            }
                        }
                        if !info.releaseNotes.isEmpty {
                            Text(info.releaseNotes)
                                .font(.caption)
                                .foregroundColor(.secondary)
                                .lineLimit(5)
                        }
                    }
                    .padding(.vertical, 2)
                }

                if let progress = updater.downloadProgress {
                    ProgressView(value: progress)
                }

                if !updater.statusText.isEmpty {
                    Text(updater.statusText)
                        .font(.footnote)
                        .foregroundColor(.secondary)
                }
            }

            Section("隐私保护与开源许可") {
                Text("• 零遥测、零广告、完全离线优先：全拼、8 套双拼、完整日语、台湾繁体、欧洲变音字母和本地词频记忆 100% 本地完成。\n• 个人词库隐私隔离：未登录仅存本机，登录后仅本人账号私有同步，绝不共享给其他用户。\n• 密码栏自动隔离：检测到 macOS Secure Event Input 时立即完全旁路。\n• 分发与许可：macOS / Windows / Android 端以 Apache-2.0 协议永久免费开源；iPhone / iPad 版请前往 Apple App Store 购买下载（详见 LICENSE、PRIVACY.md 与 THIRD_PARTY_NOTICES.md）。")
                    .font(.body)
                    .foregroundColor(.secondary)
            }
        }
        .formStyle(.grouped)
    }

    private func loadFromEngine() {
        // AP-17: Suppress .onChange feedback storm while populating SwiftUI @State from engine.
        isLoading = true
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
        if (sess["logged_in"] as? Bool) == true, let u = sess["user"] as? [String: Any] {
            loggedInUser = (u["username"] as? String)
            loggedInUserId = (u["user_id"] as? String) ?? ""
            loggedInServerUrl = (sess["server_url"] as? String) ?? ""
        } else {
            loggedInUser = nil
            loggedInUserId = ""
            loggedInServerUrl = ""
        }
        DispatchQueue.main.async {
            isLoading = false
        }
        DispatchQueue.global(qos: .userInitiated).async {
            let list = engine.listExtraDicts()
            DispatchQueue.main.async {
                extraDicts = list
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

    // B12A: Only promote draft AI URL/Token AFTER disk persistence succeeds; revert on failure!
    private func saveAiDraftWithOriginGuard() -> (Bool, String?) {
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
            if !persistSettings() {
                committedAiUrl = prevUrl
                committedAiToken = prevTok
                savedAiOrigin = prevOrigin
                return (false, "❌ 保存失败，已还原原 AI 配置")
            }
            return (false, "⚠️ AI 接口来源已变更，为防凭证泄露已清空旧 Token，请重新输入新节点 Token 后再操作")
        }
        committedAiUrl = trimmedUrl
        committedAiToken = trimmedToken
        savedAiOrigin = newOrigin
        if !persistSettings() {
            committedAiUrl = prevUrl
            committedAiToken = prevTok
            savedAiOrigin = prevOrigin
            return (false, "❌ 保存配置失败，已还原原 AI 配置")
        }
        return (true, nil)
    }

    @discardableResult
    private func persistSettings() -> Bool {
        if isLoading { return true }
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

        // B12A: Always write ONLY validated committed AI URL/Token and enforce origin guard universally
        let existingAi = (s["ai"] as? [String: Any]) ?? [:]
        let diskUrl = (existingAi["endpoint_url"] as? String) ?? ""
        let diskTok = (existingAi["api_token"] as? String) ?? ""
        var safeTok = committedAiToken.trimmingCharacters(in: .whitespacesAndNewlines)
        let safeUrl = committedAiUrl.trimmingCharacters(in: .whitespacesAndNewlines)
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

        if engine.updateSettingsDict(s) {
            NotificationCenter.default.post(
                name: .xingYuSettingsDidChange,
                object: nil,
                userInfo: ["needsDiskReload": false]
            )
            return true
        }
        return false
    }
}
