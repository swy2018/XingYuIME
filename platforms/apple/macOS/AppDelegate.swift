import AppKit
import InputMethodKit
import SwiftUI

extension Notification.Name {
    static let xingYuSettingsDidChange = Notification.Name("com.xingyuime.macos.settingsDidChange")
}

@main
@objc(AppDelegate)
final class AppDelegate: NSObject, NSApplicationDelegate {
    private static var retainedDelegate: AppDelegate?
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
    static var cachedCnEnSwitch: String = "shift"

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
        cachedPartialCommitBrackets = (inp?["partial_commit_brackets"] as? Bool) ?? true
        cachedPageBrackets = (hk?["page_brackets"] as? Bool) ?? false
        cachedCnEnSwitch = (hk?["cn_en_switch"] as? String) ?? "shift"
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

    func openSettingsWindow() {
        DispatchQueue.main.async {
            if let win = self.settingsWindow {
                NSApp.setActivationPolicy(.regular)
                win.makeKeyAndOrderFront(nil)
                NSApp.activate(ignoringOtherApps: true)
                return
            }
            let view = MacSettingsView(engine: AppDelegate.sharedEngine)
            let hosting = NSHostingController(rootView: view)
            let win = NSWindow(contentViewController: hosting)
            win.title = "星语输入法 · 设置中心 (macOS Universal)"
            win.setContentSize(NSSize(width: 820, height: 600))
            win.styleMask = [.titled, .closable, .miniaturizable, .resizable]
            win.center()
            win.isReleasedWhenClosed = false
            win.delegate = self
            self.settingsWindow = win
            NSApp.setActivationPolicy(.regular)
            win.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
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
        // B03A: Return cleanly to .accessory (NOT .prohibited!) so NSPanel candidate UI keeps rendering
        NSApp.setActivationPolicy(.accessory)
    }
}
