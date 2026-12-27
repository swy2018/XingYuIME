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

    static let sharedEngine: XingYuEngine = {
        XingYuEngine(dataDir: XingYuSharedStorage.hostPrimaryDirectory())
    }()

    static let candidatePanel = CandidatePanelController()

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

        AppDelegate.candidatePanel.updateSkin(AppDelegate.sharedEngine.resolvedSkin())

        NotificationCenter.default.addObserver(
            forName: .xingYuSettingsDidChange,
            object: nil,
            queue: .main
        ) { _ in
            _ = AppDelegate.sharedEngine.reloadSettings()
            AppDelegate.candidatePanel.updateSkin(AppDelegate.sharedEngine.resolvedSkin())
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
        _ = AppDelegate.sharedEngine.flushUserFreq()
    }
}

extension AppDelegate: NSWindowDelegate {
    func windowWillClose(_ notification: Notification) {
        // B03A: Return cleanly to .accessory (NOT .prohibited!) so NSPanel candidate UI keeps rendering
        NSApp.setActivationPolicy(.accessory)
    }
}
