import AppKit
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

    static let sharedEngine: XingYuEngine = {
        XingYuEngine(dataDir: XingYuSharedStorage.hostPrimaryDirectory())
    }()

    static let candidatePanel = CandidatePanelController()
    // AP-05 + AP05/AP06: Track active IMKInputController & monotonic activation generation so late/re-entrant
    // deactivateServer never clobbers a newly activated session.
    weak static var activeController: XingYuInputController?
    static var activeActivationGen: UInt64 = 0
    // AP-10: Offload user-frequency persistence from synchronous focus-switch deactivateServer.
    static let persistenceQueue = DispatchQueue(label: "com.xingyuime.macos.persistence", qos: .utility)

    static var cachedPartialCommitBrackets: Bool = true
    static var cachedPageBrackets: Bool = false
    static var cachedPageMouseWheel: Bool = true
    static var cachedCnEnSwitch: String = "shift"
    static var cachedNonInlineApps: Set<String> = []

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
        cachedPartialCommitBrackets = (inp?["partial_commit_brackets"] as? Bool) ?? true
        cachedPageBrackets = (hk?["page_brackets"] as? Bool) ?? false
        cachedPageMouseWheel = (hk?["page_mouse_wheel"] as? Bool) ?? true
        cachedCnEnSwitch = (hk?["cn_en_switch"] as? String) ?? "shift"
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

        AppDelegate.refreshResolvedSkin()
        AppDelegate.refreshCachedInputFlags()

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
        }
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
            win.title = "星语输入法 · 设置中心 (macOS Universal)"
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
