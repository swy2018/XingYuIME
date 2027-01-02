import AppKit
import Carbon
import InputMethodKit
import SwiftUI

extension Notification.Name {
    static let xingYuSettingsDidChange = Notification.Name("com.xingyuime.macos.settingsDidChange")
    static let xingYuSettingsWindowDidOpen = Notification.Name("com.xingyuime.macos.settingsWindowDidOpen")
}

@main
@objc(AppDelegate)
final class AppDelegate: NSObject, NSApplicationDelegate {
    private static var retainedDelegate: AppDelegate?
    static var shared: AppDelegate? { retainedDelegate }
    private var imkServer: IMKServer?
    private var settingsWindow: NSWindow?
    private var appearanceObservation: NSKeyValueObservation?
    private var autoUpdateTimer: Timer?
    private var autoUpdateTickRunning: Bool = false
    private static let autoUpdateQueue = DispatchQueue(label: "com.xingyuime.macos.autoupdate", qos: .utility)

    static let sharedEngine: XingYuEngine = {
        XingYuEngine(dataDir: XingYuSharedStorage.hostPrimaryDirectory())
    }()

    static let candidatePanel = CandidatePanelController()
    // AP-05 + AP05/AP06: Track active IMKInputController & monotonic activation generation so late/re-entrant
    // deactivateServer never clobbers a newly activated session.
    weak static var activeController: XingYuInputController?
    // R305: Separate monotonic generation allocator (`nextActivationGen`) from `activeActivationGen`
    // so a late `deactivateServer` on an old controller NEVER invalidates a newer active controller!
    static var nextActivationGen: UInt64 = 0
    static var activeActivationGen: UInt64 = 0
    // AP-10: Offload user-frequency persistence from synchronous focus-switch deactivateServer.
    static let persistenceQueue = DispatchQueue(label: "com.xingyuime.macos.persistence", qos: .utility)

    static var cachedPartialCommitBrackets: Bool = true
    static var cachedPageBrackets: Bool = false
    static var cachedPageMouseWheel: Bool = true
    static var cachedCnEnSwitch: String = "shift"
    static var cachedNonInlineApps: Set<String> = []
    static var cachedHotkeys: [String: String] = [
        "ai_trigger": "Tab",
        "toggle_tw": "Ctrl+Shift+F",
        "toggle_ja": "Ctrl+Shift+J",
        "accent_picker": "Ctrl+Shift+'",
        "toggle_name_mode": "Ctrl+Shift+R",
        "toggle_radical": "Shift+U",
        "kaomoji": "Ctrl+Shift+E",
        "toggle_chaifen": "Ctrl+C",
    ]

    static func isSystemDarkMode() -> Bool {
        NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }

    static func refreshResolvedSkin() {
        let skin = sharedEngine.resolvedSkin(systemIsDark: isSystemDarkMode())
        candidatePanel.updateSkin(skin)
    }

    static func refreshCachedInputFlags() {
        let sdict = sharedEngine.settingsDict()
        let inp = sdict["input"] as? [String: Any]
        let hk = sdict["hotkeys"] as? [String: Any]
        let ac = sdict["app_compat"] as? [String: Any]
        let ai = sdict["ai"] as? [String: Any]
        candidatePanel.updateAiEnabled((ai?["enabled"] as? Bool) ?? false)
        cachedPartialCommitBrackets = (inp?["partial_commit_brackets"] as? Bool) ?? true
        cachedPageBrackets = (hk?["page_brackets"] as? Bool) ?? false
        cachedPageMouseWheel = (hk?["page_mouse_wheel"] as? Bool) ?? true
        cachedCnEnSwitch = (hk?["cn_en_switch"] as? String) ?? "shift"
        let defaults: [String: String] = [
            "ai_trigger": "Tab",
            "toggle_tw": "Ctrl+Shift+F",
            "toggle_ja": "Ctrl+Shift+J",
            "accent_picker": "Ctrl+Shift+'",
            "toggle_name_mode": "Ctrl+Shift+R",
            "toggle_radical": "Shift+U",
            "kaomoji": "Ctrl+Shift+E",
            "toggle_chaifen": "Ctrl+C",
        ]
        var nextHk: [String: String] = [:]
        for (k, def) in defaults {
            nextHk[k] = (hk?[k] as? String) ?? def
        }
        cachedHotkeys = nextHk
        let rawNonInline = (ac?["non_inline_apps"] as? [String]) ?? []
        cachedNonInlineApps = Set(rawNonInline.map { $0.lowercased() })
    }

    static func main() {
        let app = NSApplication.shared
        let delegate = AppDelegate()
        // B03: Retain delegate strongly (NSApplication.delegate is weak, so Release -O could otherwise release it!)
        AppDelegate.retainedDelegate = delegate
        app.delegate = delegate
        app.run()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        installStandardEditMenu()
        let connName = Bundle.main.infoDictionary?["InputMethodConnectionName"] as? String
            ?? "com.xingyuime.inputmethod.XingYu_Connection"
        let bundleId = Bundle.main.bundleIdentifier ?? "com.xingyuime.inputmethod.XingYu"
        imkServer = IMKServer(name: connName, bundleIdentifier: bundleId)
        XingYuInputController.installInputSourceObserver()
        migrateLegacyInputSourcesIfNeeded()

        AppDelegate.refreshResolvedSkin()
        AppDelegate.refreshCachedInputFlags()
        VoiceDictationCoordinator.shared.refreshCachedVoiceSettings()
        // Pre-warm static lexicon, LmStore & NeuralReranker off main thread so the first keystroke has zero cold stall.
        DispatchQueue.global(qos: .utility).async {
            XingYuEngine.warmupStaticModels()
        }

        // AP-18: Dynamically re-resolve skin when macOS Light/Dark appearance changes.
        appearanceObservation = NSApp.observe(\.effectiveAppearance, options: [.new]) { _, _ in
            DispatchQueue.main.async {
                AppDelegate.refreshResolvedSkin()
            }
        }

        NotificationCenter.default.addObserver(
            forName: .xingYuSettingsDidChange,
            object: nil,
            queue: .main
        ) { note in
            // AP-23: Skip redundant disk reload when in-process MacSettingsView already updated sharedEngine.
            let needsDiskReload = (note.userInfo?["needsDiskReload"] as? Bool) ?? true
            if needsDiskReload {
                _ = AppDelegate.sharedEngine.reloadSettings()
            }
            AppDelegate.refreshResolvedSkin()
            AppDelegate.refreshCachedInputFlags()
            // R303: Always refresh cached voice switches/hotkeys & stop LAN relay when disabled (Reset Defaults / E2EE / Backup)!
            VoiceDictationCoordinator.shared.refreshCachedVoiceSettings()
            DispatchQueue.global(qos: .utility).async {
                let s = AppDelegate.sharedEngine.settingsDict()
                let relayEnabled = ((s["voice"] as? [String: Any])?["lan_relay_enabled"] as? Bool) ?? false
                if !relayEnabled {
                    _ = AppDelegate.sharedEngine.voiceStopLanRelay()
                }
            }
        }

        // Scheduled auto-update checks (15s after launch + repeating 30-minute ticker honoring 8h app / 24h dicts & models).
        DispatchQueue.main.asyncAfter(deadline: .now() + 15.0) { [weak self] in
            self?.runScheduledAutoUpdateTick()
        }
        autoUpdateTimer = Timer.scheduledTimer(withTimeInterval: 30.0 * 60.0, repeats: true) { [weak self] _ in
            self?.runScheduledAutoUpdateTick()
        }
    }

    private func runScheduledAutoUpdateTick() {
        Self.autoUpdateQueue.async { [weak self] in
            guard let self = self, !self.autoUpdateTickRunning else { return }
            self.autoUpdateTickRunning = true
            defer { self.autoUpdateTickRunning = false }

            let st = AppDelegate.sharedEngine.autoUpdateStatusDict()
            let appSupported = (st["app_supported"] as? Bool) ?? true
            let autoApp = (st["auto_update_app"] as? Bool) ?? true
            let appDue = (st["app_due"] as? Bool) ?? false
            let autoDicts = (st["auto_update_dicts"] as? Bool) ?? true
            let dictsDue = (st["dicts_due"] as? Bool) ?? false

            if appSupported && autoApp && appDue {
                Task { @MainActor in
                    MacUpdater.shared.checkForUpdates(autoInstallWithPrompt: true)
                }
            }

            if autoDicts && dictsDue {
                let res = AppDelegate.sharedEngine.updateInstalledExtraDicts()
                let updated = ((res["report"] as? [String: Any])?["updated"] as? Int) ?? 0
                if updated > 0 {
                    DispatchQueue.main.async {
                        NotificationCenter.default.post(
                            name: .xingYuSettingsDidChange,
                            object: nil,
                            userInfo: ["needsDiskReload": false]
                        )
                    }
                }
            }

            // UP06: Re-query live auto-update status AFTER dictionary update completes
            // so toggles or manual checks during dictionary update are always respected.
            let liveModelStatus = AppDelegate.sharedEngine.autoUpdateStatusDict()
            let autoModels = (liveModelStatus["auto_update_models"] as? Bool) ?? true
            let modelsDue = (liveModelStatus["models_due"] as? Bool) ?? false
            if autoModels && modelsDue {
                _ = AppDelegate.sharedEngine.updateInstalledModels()
            }
        }
    }

    /// Clear HIToolbox's cached UI-order pasteboard and notify TextInputMenuAgent/TextInputSwitcher
    /// so upgraded `.zh`/`.en` modes register as top-level `IMInputSource` items instead of stale `OldIMInputSource`.
    private func refreshInputSourceUIOrder() {
        var pb: Pasteboard?
        if PasteboardCreate("AppleInputSourcesInUIOrderPasteboard" as CFString, &pb) == noErr, let pb = pb {
            _ = PasteboardClear(pb)
        }
        DistributedNotificationCenter.default().postNotificationName(
            NSNotification.Name(kTISNotifyEnabledKeyboardInputSourcesChanged as String),
            object: nil,
            userInfo: nil,
            deliverImmediately: true
        )
    }

    /// M1: One-time upgrade migration from pre-mode-dict XingYuIME (v1.1.9 and earlier) to `.zh`/`.en` input modes,
    /// and V2 UI-order repair when `AppleEnabledThirdPartyInputSources` / `AppleInputSourcesInUIOrderPasteboard`
    /// left the mode-enabled parent ahead of `.zh`/`.en` (which froze TextInputMenuAgent's menu bar icon on `星`).
    private func migrateLegacyInputSourcesIfNeeded() {
        let migratedKey = "com.xingyuime.macos.didMigrateInputModesV2"
        if UserDefaults.standard.bool(forKey: migratedKey) {
            return
        }

        let bundleId = Bundle.main.bundleIdentifier ?? "com.xingyuime.inputmethod.XingYu"
        let zhModeId = "\(bundleId).zh"
        let enModeId = "\(bundleId).en"

        TISRegisterInputSource(Bundle.main.bundleURL as CFURL)

        let curSelectedId: String? = {
            guard let cur = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
                  let ptr = TISGetInputSourceProperty(cur, kTISPropertyInputSourceID) else { return nil }
            return Unmanaged<CFString>.fromOpaque(ptr).takeUnretainedValue() as String
        }()
        let isLegacySelected = (curSelectedId == bundleId)

        // R4-F1: Query TIS first so we only write prefs & mark migration complete once .zh/.en modes are actually indexed.
        var parentSrc: TISInputSource?
        var zhSrc: TISInputSource?
        var enSrc: TISInputSource?
        let filter = [kTISPropertyBundleID as String: bundleId] as CFDictionary
        if let list = TISCreateInputSourceList(filter, true)?.takeRetainedValue() as? [TISInputSource] {
            for src in list {
                guard let ptr = TISGetInputSourceProperty(src, kTISPropertyInputSourceID) else { continue }
                let id = Unmanaged<CFString>.fromOpaque(ptr).takeUnretainedValue() as String
                if id == bundleId { parentSrc = src }
                else if id == zhModeId { zhSrc = src }
                else if id == enModeId { enSrc = src }
            }
        }

        let isParentEntry: ([String: Any]) -> Bool = {
            ($0["Bundle ID"] as? String) == bundleId
                && ($0["InputSourceKind"] as? String) == "Keyboard Input Method"
        }
        let isModeEntry: ([String: Any]) -> Bool = {
            ($0["Bundle ID"] as? String) == bundleId
                && ($0["InputSourceKind"] as? String) == "Input Mode"
        }
        let readThirdPartyEntries: () -> [[String: Any]]? = {
            let raw = CFPreferencesCopyAppValue("AppleEnabledThirdPartyInputSources" as CFString, "com.apple.inputsources" as CFString)
            if raw == nil { return [] }
            return raw as? [[String: Any]]
        }
        let writeOrderedEntries: ([[String: Any]], [[String: Any]], [String: Any]) -> Void = { currentEntries, modes, parentEntry in
            var entries = currentEntries
            let firstHit = min(
                entries.firstIndex(where: isParentEntry) ?? entries.count,
                entries.firstIndex(where: isModeEntry) ?? entries.count
            )
            let insertAt = entries[..<firstHit].filter { !(isParentEntry($0) || isModeEntry($0)) }.count
            entries.removeAll { isParentEntry($0) || isModeEntry($0) }
            entries.insert(contentsOf: modes + [parentEntry], at: min(insertAt, entries.count))
            let isDomain = "com.apple.inputsources" as CFString
            CFPreferencesSetAppValue("AppleEnabledThirdPartyInputSources" as CFString, entries as CFArray, isDomain)
            CFPreferencesAppSynchronize(isDomain)
        }

        var isLegacyPrefs = false
        if #available(macOS 15.0, *) {
            guard let entries = readThirdPartyEntries() else {
                // Unexpected non-array preference payload; do not risk clobbering unrelated 3rd-party IMEs.
                return
            }
            let parentIdx = entries.firstIndex(where: isParentEntry)
            let parentCount = entries.filter(isParentEntry).count
            let lastModeIdx = entries.lastIndex(where: isModeEntry)
            let hasParent = (parentIdx != nil)
            let hasAnyMode = (lastModeIdx != nil)

            if hasAnyMode {
                let modeEntries = entries.filter(isModeEntry)
                let hasZh = modeEntries.contains { ($0["Input Mode"] as? String) == zhModeId }
                let hasEn = modeEntries.contains { ($0["Input Mode"] as? String) == enModeId }
                // F4: Ensure every enabled known mode is indexed in TIS before rewriting/finalizing.
                if (hasZh && zhSrc == nil) || (hasEn && enSrc == nil) {
                    return
                }
                let selectTarget: TISInputSource? = isLegacySelected ? (hasZh ? zhSrc : (hasEn ? enSrc : nil)) : nil
                if isLegacySelected && selectTarget == nil {
                    return
                }
                // F1 + F2: Preserve user's enabled mode(s) while ensuring ALL mode entries precede a single parent entry.
                let needsReorder = !hasParent || parentCount > 1 || (parentIdx! < lastModeIdx!)
                if needsReorder {
                    let parentEntry: [String: Any] = parentIdx.map { entries[$0] } ?? [
                        "Bundle ID": bundleId,
                        "InputSourceKind": "Keyboard Input Method",
                    ]
                    writeOrderedEntries(entries, modeEntries, parentEntry)
                }
                refreshInputSourceUIOrder()
                if let target = selectTarget {
                    DispatchQueue.main.async {
                        _ = TISSelectInputSource(target)
                    }
                }
                UserDefaults.standard.set(true, forKey: migratedKey)
                return
            }

            isLegacyPrefs = (hasParent && !hasAnyMode)
        } else {
            // R5-F1: macOS 13-14 legacy detection via TIS enabled flags when com.apple.inputsources does not exist
            let isEnabled: (TISInputSource?) -> Bool = { src in
                guard let s = src,
                      let ptr = TISGetInputSourceProperty(s, kTISPropertyInputSourceIsEnabled) else { return false }
                return CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(ptr).takeUnretainedValue())
            }
            let parentEnabled = isEnabled(parentSrc)
            let zhEnabled = isEnabled(zhSrc)
            let enEnabled = isEnabled(enSrc)
            if zhEnabled || enEnabled {
                refreshInputSourceUIOrder()
                if isLegacySelected, let target = zhEnabled ? zhSrc : enSrc {
                    DispatchQueue.main.async {
                        _ = TISSelectInputSource(target)
                    }
                }
                UserDefaults.standard.set(true, forKey: migratedKey)
                return
            }
            isLegacyPrefs = parentEnabled && !zhEnabled && !enEnabled
        }

        guard isLegacyPrefs || isLegacySelected else {
            if curSelectedId == zhModeId || curSelectedId == enModeId {
                refreshInputSourceUIOrder()
                UserDefaults.standard.set(true, forKey: migratedKey)
            }
            return
        }

        guard let z = zhSrc, let e = enSrc else {
            // TIS has not finished indexing the new input modes yet; retry on next launch.
            return
        }
        // F3: Enable parent BEFORE child modes per TextInputSources.h, then normalize macOS 15+ prefs AFTER TIS succeeds.
        if let p = parentSrc { _ = TISEnableInputSource(p) }
        let zhOk = (TISEnableInputSource(z) == noErr)
        let enOk = (TISEnableInputSource(e) == noErr)
        guard zhOk && enOk else {
            return
        }
        if #available(macOS 15.0, *), let freshEntries = readThirdPartyEntries() {
            let parentEntry: [String: Any] = freshEntries.first(where: isParentEntry) ?? [
                "Bundle ID": bundleId,
                "InputSourceKind": "Keyboard Input Method",
            ]
            let modes: [[String: Any]] = [
                [
                    "Bundle ID": bundleId,
                    "Input Mode": zhModeId,
                    "InputSourceKind": "Input Mode",
                ],
                [
                    "Bundle ID": bundleId,
                    "Input Mode": enModeId,
                    "InputSourceKind": "Input Mode",
                ],
            ]
            writeOrderedEntries(freshEntries, modes, parentEntry)
        }
        refreshInputSourceUIOrder()
        if isLegacySelected {
            DispatchQueue.main.async {
                _ = TISSelectInputSource(z)
            }
        }
        UserDefaults.standard.set(true, forKey: migratedKey)
    }

    /// P0-2: Build standard macOS AppKit mainMenu (Edit + Window) so ⌘C/⌘V/⌘X/⌘A/⌘Z/⌘W work inside MacSettingsView!
    private func installStandardEditMenu() {
        let mainMenu = NSMenu()
        let appItem = NSMenuItem()
        let appMenu = NSMenu(title: "星语输入法")
        appMenu.addItem(withTitle: "关闭设置窗口", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        appItem.submenu = appMenu
        mainMenu.addItem(appItem)

        let editItem = NSMenuItem()
        let editMenu = NSMenu(title: "编辑")
        editMenu.addItem(withTitle: "撤销", action: Selector(("undo:")), keyEquivalent: "z")
        let redoItem = NSMenuItem(title: "重做", action: Selector(("redo:")), keyEquivalent: "Z")
        redoItem.keyEquivalentModifierMask = [.command, .shift]
        editMenu.addItem(redoItem)
        editMenu.addItem(.separator())
        editMenu.addItem(withTitle: "剪切", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "拷贝", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "粘贴", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "全选", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = editMenu
        mainMenu.addItem(editItem)

        NSApp.mainMenu = mainMenu
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        openSettingsWindow()
        return true
    }

    func openSettingsWindow() {
        DispatchQueue.main.async {
            let activateWin: (NSWindow) -> Void = { win in
                win.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
                win.deminiaturize(nil)
                if #available(macOS 14.0, *) {
                    NSApp.activate()
                }
                NSRunningApplication.current.activate(options: [.activateAllWindows, .activateIgnoringOtherApps])
                NSApp.activate(ignoringOtherApps: true)
                win.makeKeyAndOrderFront(nil)
                win.orderFrontRegardless()
                NotificationCenter.default.post(name: .xingYuSettingsWindowDidOpen, object: nil)
            }
            if let win = self.settingsWindow {
                activateWin(win)
                return
            }
            let view = MacSettingsView(engine: AppDelegate.sharedEngine)
            let hosting = NSHostingController(rootView: view)
            let win = NSWindow(contentViewController: hosting)
            win.title = "星语输入法 设置"
            win.setContentSize(NSSize(width: 880, height: 640))
            win.minSize = NSSize(width: 760, height: 540)
            win.styleMask = [.titled, .closable, .miniaturizable, .resizable]
            win.center()
            win.isReleasedWhenClosed = false
            win.delegate = self
            self.settingsWindow = win
            activateWin(win)
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        autoUpdateTimer?.invalidate()
        autoUpdateTimer = nil
        ModifierTapWatcher.shared.stop()
        XingYuInputController.removeInputSourceObserver()
        appearanceObservation?.invalidate()
        appearanceObservation = nil
        AppDelegate.persistenceQueue.sync {
            _ = AppDelegate.sharedEngine.flushUserFreq()
        }
    }
}

extension AppDelegate: NSWindowDelegate {
    func windowWillClose(_ notification: Notification) {
        // Keep LSUIElement / IMK process cleanly in its background accessory policy without mutating activationPolicy.
    }
}
