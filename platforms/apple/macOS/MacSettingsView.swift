import AppKit
import SwiftUI
import UniformTypeIdentifiers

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
    @State private var lastNormalizedDraftToken: String = ""
    @State private var draftTokenBoundOrigin: String = ""
    @State private var committedAiUrl: String = ""
    @State private var committedAiToken: String = ""
    @State private var savedAiOrigin: String = ""
    @State private var aiSaveSeq: UInt64 = 0
    @State private var aiDraftEditGen: UInt64 = 0
    @State private var aiBusy: Bool = false
    @State private var aiHealthText: String = ""
    @State private var extraDicts: [[String: Any]] = []
    @State private var dictBusyId: String? = nil
    @State private var dictStatus: String = ""
    @State private var isLoading: Bool = false
    @StateObject private var updater = MacUpdater()
    // MAC01: Dedicated background serial queue serializing ALL settings.json mutations (persistSettings,
    // official dict install, custom dict import, and dict removal) without EVER blocking the main thread!
    private static let settingsTxQueue = DispatchQueue(label: "com.xingyuime.macos.settings.tx", qos: .userInitiated)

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
            privacyTab
                .tabItem { Label("更新与关于", systemImage: "arrow.triangle.2.circlepath.circle") }
                .tag(4)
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
                Text("快捷键：Shift 轻触切中/英 · ⌃⇧F 切台湾繁体 · ⌃⇧J 切完整日语（组词时 F6 平假名 / F7 片假名 / F8 半角片假名 / F9 全角英数 / F10 半角英数）· ⌃⇧' 欧洲变音字母 · [ / ] 以词定字 · Tab 触发 AI 混输")
                    .font(.footnote)
                    .foregroundColor(.secondary)
            }
        }
        .formStyle(.grouped)
    }

    private var dictsTab: some View {
        let customItems = extraDicts.filter { ($0["is_custom"] as? Bool) == true || ($0["source"] as? String) == "custom" }
        let wanxiangItems = extraDicts.filter { ($0["source"] as? String ?? "wanxiang") == "wanxiang" }
        let zhwikiItems = extraDicts.filter { ($0["source"] as? String) == "zhwiki" }
        let thuoclItems = extraDicts.filter { ($0["source"] as? String) == "thuocl" }

        return Form {
            Section("个人词库 100% 本地离线存储") {
                Text("macOS 端无需登录联网账号：您的个人常用词频、二元联想记忆、置顶与删词偏好 100% 仅保存在本机目录，绝不上传至任何服务器；公开开源仓库不含任何个人词库。")
                    .font(.footnote)
                    .foregroundColor(.secondary)
            }

            Section("本机导入自定义词库（支持白霜 / 雾凇 / 万象 .dict.yaml 与中文词表 .txt）") {
                HStack {
                    Button("导入本地词库 (.dict.yaml / .txt / .tsv)") {
                        pickAndImportCustomDict()
                    }
                    .disabled(dictBusyId != nil)
                    Spacer()
                    Text("已导入 \(customItems.count) 套")
                        .font(.caption)
                        .foregroundColor(.secondary)
                }
                if customItems.isEmpty {
                    Text("尚未导入自定义词库。导入的文件仅保存在本机，不上传任何服务器。")
                        .font(.caption)
                        .foregroundColor(.secondary)
                } else {
                    ForEach(Array(customItems.enumerated()), id: \.offset) { _, item in
                        extraDictRow(item)
                    }
                }
                if !dictStatus.isEmpty {
                    Text(dictStatus).font(.footnote).foregroundColor(.secondary)
                }
            }

            Section("万象官方专业词库（7 套 · CC-BY-4.0）") {
                if extraDicts.isEmpty {
                    Text("正在读取词库目录…").font(.footnote).foregroundColor(.secondary)
                } else {
                    ForEach(Array(wanxiangItems.enumerated()), id: \.offset) { _, item in
                        extraDictRow(item)
                    }
                }
            }

            Section("维基百科与维基词典（3 套 · Unlicense）") {
                ForEach(Array(zhwikiItems.enumerated()), id: \.offset) { _, item in
                    extraDictRow(item)
                }
            }

            Section("清华开放中文词库 THUOCL（8 套 · MIT）") {
                ForEach(Array(thuoclItems.enumerated()), id: \.offset) { _, item in
                    extraDictRow(item)
                }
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
        let count = (item["entry_count"] as? Int) ?? 0

        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(name).font(.system(size: 13.5, weight: .semibold))
                    Text(installed ? "\(license) · 已装 \(count) 词" : "\(license) · \(approx)")
                        .font(.caption)
                        .foregroundColor(installed ? .green : .secondary)
                }
                Text(desc)
                    .font(.caption)
                    .foregroundColor(.secondary)
            }
            Spacer()
            if installed {
                Button(isCustom ? "删除" : "移除", role: .destructive) {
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

    private func pickAndImportCustomDict() {
        let panel = NSOpenPanel()
        panel.title = "选择本地自定义词库 (.dict.yaml / .txt / .tsv)"
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.canChooseFiles = true
        var allowed: [UTType] = [.plainText, .data]
        if let yamlType = UTType(filenameExtension: "yaml") { allowed.insert(yamlType, at: 0) }
        if let ymlType = UTType(filenameExtension: "yml") { allowed.insert(ymlType, at: 1) }
        panel.allowedContentTypes = allowed
        guard panel.runModal() == .OK, let url = panel.url else { return }

        let displayName = url.lastPathComponent
        let path = url.path
        dictBusyId = "__custom_import__"
        dictStatus = "正在解析并导入「\(displayName)」..."
        Self.settingsTxQueue.async {
            // MAC01 + MAC02: Serialized on settingsTxQueue; Rust FFI atomically writes dict + enables master switch + reloads.
            let res = engine.importCustomDict(name: displayName, filePath: path)
            let updated = engine.listExtraDicts()
            DispatchQueue.main.async {
                dictBusyId = nil
                extraDicts = updated
                if (res["ok"] as? Bool) == true {
                    let info = res["dict"] as? [String: Any]
                    let title = (info?["name"] as? String) ?? displayName
                    let cnt = (info?["entry_count"] as? Int) ?? 0
                    let loaded = (info?["loaded_entries"] as? Int) ?? 0
                    let isEnabled = (info?["enabled"] as? Bool) ?? false
                    if isEnabled && loaded > 0 {
                        dictStatus = "✅ 已导入并启用「\(title)」（\(loaded) / \(cnt) 词）"
                    } else {
                        dictStatus = "⚠️ 已导入「\(title)」（\(cnt) 词），但当前未加载到活动词库，请检查设置后重试"
                    }
                    NotificationCenter.default.post(
                        name: .xingYuSettingsDidChange,
                        object: nil,
                        userInfo: ["needsDiskReload": false]
                    )
                } else {
                    dictStatus = "❌ \((res["error"] as? String) ?? "导入失败")"
                }
            }
        }
    }

    private func toggleExtraDict(id: String, install: Bool) {
        dictBusyId = id
        dictStatus = install ? "正在从 GitHub 下载词库 \(id)..." : "正在移除词库 \(id)..."
        // MAC01 + MAC02: Serialize ALL dict installs/removals on settingsTxQueue and verify enabled + loaded_entries!
        Self.settingsTxQueue.async {
            let res = install ? engine.installExtraDict(id) : engine.removeExtraDict(id)
            let updated = engine.listExtraDicts()
            DispatchQueue.main.async {
                dictBusyId = nil
                extraDicts = updated
                if (res["ok"] as? Bool) == true {
                    if install {
                        let info = res["dict"] as? [String: Any]
                        let cnt = (info?["entry_count"] as? Int) ?? 0
                        let loaded = (info?["loaded_entries"] as? Int) ?? 0
                        let isEnabled = (info?["enabled"] as? Bool) ?? false
                        if isEnabled && loaded > 0 {
                            dictStatus = "✅ 词库安装完成并已即时生效（\(loaded) / \(cnt) 词）"
                        } else {
                            dictStatus = "⚠️ 词库已下载（\(cnt) 词），但未启用或未加载到活动词库，请检查总开关后重试"
                        }
                    } else {
                        dictStatus = "✅ 词库已移除"
                    }
                    NotificationCenter.default.post(
                        name: .xingYuSettingsDidChange,
                        object: nil,
                        userInfo: ["needsDiskReload": false]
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
                    .disabled(aiBusy)
                    .onChange(of: draftAiUrl) { _ in
                        if !isLoading { aiDraftEditGen &+= 1 }
                    }
                SecureField("API Token（仅本地保存，绝不上传同步服务器）", text: $draftAiToken)
                    .disabled(aiBusy)
                    .onChange(of: draftAiToken) { newVal in
                        // MAC04 + MAC04C-1: Only rebind draft token origin when the NORMALIZED token value actually changes!
                        if !isLoading {
                            aiDraftEditGen &+= 1
                            let norm = newVal.trimmingCharacters(in: .whitespacesAndNewlines)
                            if !norm.isEmpty && norm != lastNormalizedDraftToken {
                                lastNormalizedDraftToken = norm
                                draftTokenBoundOrigin = Self.endpointOrigin(draftAiUrl)
                            } else if norm.isEmpty {
                                lastNormalizedDraftToken = ""
                            }
                        }
                    }
                HStack {
                    Button("保存配置") {
                        saveAiDraftWithOriginGuard(holdBusyOnSuccess: false) { ok, msg in
                            aiHealthText = msg ?? (ok ? "✅ 已保存" : "❌ 保存配置失败")
                        }
                    }
                    .buttonStyle(.borderless)
                    .disabled(aiBusy)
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
                    .buttonStyle(.borderless)
                    .disabled(aiBusy)
                    if !aiHealthText.isEmpty {
                        Text(aiHealthText).font(.footnote).foregroundColor(.secondary)
                    }
                }
            }
        }
        .formStyle(.grouped)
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
                Text("• 零遥测、零广告、完全离线优先：全拼、8 套双拼、离线 Viterbi 整句、完整日语（含 F6–F10 平/片/半角/英数转换）、台湾繁体、欧洲变音字母和本地词频记忆 100% 本机完成。\n• 个人数据纯本地存储：macOS 端无需登录联网账号，全部词频与偏好仅保存在本机。\n• 密码栏自动隔离：检测到 macOS Secure Event Input 时立即完全旁路。\n• 分发与许可：macOS / Windows / Android 端以 Apache-2.0 协议永久免费开源；iPhone / iPad 版请前往 Apple App Store 购买下载（详见 LICENSE、PRIVACY.md 与 THIRD_PARTY_NOTICES.md）。")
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
            lastNormalizedDraftToken = tok.trimmingCharacters(in: .whitespacesAndNewlines)
            savedAiOrigin = Self.endpointOrigin(url)
            draftTokenBoundOrigin = savedAiOrigin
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

    // B12A + MAC01 + MAC04 + MAC04B:
    // - Prevents concurrent double-submit across Save & Health Check via `aiBusy`
    // - Forbids saving a non-empty token when endpoint origin is empty (`MAC04B`)
    // - Binds draft token to `draftTokenBoundOrigin` AND checks live disk origin (including empty -> non-empty)
    //   strictly inside serial `settingsTxQueue`, promoting committed state ONLY on latest succeeded seq!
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

    @discardableResult
    private func persistSettings() -> Bool {
        persistSettingsAsync(overrideAi: nil, completion: nil)
        return true
    }

    private func persistSettingsAsync(
        overrideAi: (url: String, token: String, boundOrigin: String, reqSeq: UInt64, editGen: UInt64)? = nil,
        completion: ((Bool, Bool) -> Void)?
    ) {
        if isLoading {
            completion?(overrideAi == nil, false)
            return
        }
        let snapInputMode = inputMode
        let snapShuangpin = shuangpinScheme
        let snapFullPreedit = fullPinyinPreedit
        let snapSuperJianpin = superJianpin
        let snapLastInitial = lastInitial
        let snapEmoji = emojiEnabled
        let snapSmartPunct = smartPunct
        let snapPairCompletion = pairCompletion
        let snapFuzzy = fuzzyEnabled
        let snapThemeId = themeId
        let snapAiEnabled = aiEnabled
        let eng = engine

        Self.settingsTxQueue.async {
            var s = eng.settingsDict()
            var inp = (s["input"] as? [String: Any]) ?? [:]
            inp["input_mode"] = snapInputMode
            inp["shuangpin_scheme"] = snapShuangpin
            inp["full_pinyin_preedit"] = snapFullPreedit
            inp["super_jianpin"] = snapSuperJianpin
            inp["last_initial_enabled"] = snapLastInitial
            inp["emoji_enabled"] = snapEmoji
            inp["smart_punct_after_number"] = snapSmartPunct
            inp["symbol_pair_completion"] = snapPairCompletion
            var fz = (inp["fuzzy"] as? [String: Any]) ?? [:]
            fz["enabled"] = snapFuzzy
            let fuzzyKeys = ["z_zh", "c_ch", "s_sh", "l_n", "f_h", "r_l", "an_ang", "en_eng", "in_ing", "ian_iang", "uan_uang"]
            if snapFuzzy && !fuzzyKeys.contains(where: { (fz[$0] as? Bool) == true }) {
                for k in fuzzyKeys { fz[k] = true }
            }
            inp["fuzzy"] = fz
            s["input"] = inp

            var ap = (s["appearance"] as? [String: Any]) ?? [:]
            ap["theme"] = snapThemeId
            ap["font_family"] = "system"
            s["appearance"] = ap

            // MAC04 + MAC04B: Regular non-AI saves preserve existing live `endpoint_url` / `api_token` untouched;
            // explicit AI saves enforce BOTH draft-token origin binding AND live disk origin change (including empty -> non-empty)!
            var ai = (s["ai"] as? [String: Any]) ?? [:]
            ai["enabled"] = snapAiEnabled
            var clearedTok = false
            var committedOut: (url: String, token: String, origin: String, reqSeq: UInt64, editGen: UInt64)? = nil
            if let ov = overrideAi {
                let diskUrl = (ai["endpoint_url"] as? String) ?? ""
                let diskTok = (ai["api_token"] as? String) ?? ""
                let diskOrigin = Self.endpointOrigin(diskUrl)
                let newOrigin = Self.endpointOrigin(ov.url)
                var safeTok = ov.token
                if !safeTok.isEmpty {
                    let boundMismatch = ov.boundOrigin != newOrigin
                    let diskOriginChangedSameTok = !diskTok.isEmpty && safeTok == diskTok && newOrigin != diskOrigin
                    if newOrigin.isEmpty || boundMismatch || diskOriginChangedSameTok {
                        safeTok = ""
                        clearedTok = true
                    }
                }
                ai["endpoint_url"] = ov.url
                ai["api_token"] = safeTok
                committedOut = (ov.url, safeTok, newOrigin, ov.reqSeq, ov.editGen)
            }
            s["ai"] = ai

            let saved = eng.updateSettingsDict(s)
            DispatchQueue.main.async {
                if saved {
                    if let co = committedOut, co.reqSeq == aiSaveSeq {
                        committedAiUrl = co.url
                        committedAiToken = co.token
                        savedAiOrigin = co.origin
                        // MAC04C: Only touch draft binding / draft token if the draft was NOT edited since submit!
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
                }
                completion?(saved, clearedTok)
            }
        }
    }
}
