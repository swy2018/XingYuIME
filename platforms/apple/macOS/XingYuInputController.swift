import AppKit
import Carbon
import InputMethodKit

/// Commercial-grade native macOS IMKInputController (Intel x86_64 + Apple Silicon arm64).
/// - Zero telemetry, 100% offline-first; AI triggers only on explicit Tab when enabled
/// - Full Quanpin + 8 Shuangpin + Full Japanese (あ) + Taiwan Traditional (繁) + Accented letters
/// - Respects macOS Secure Event Input (passwords), Command shortcuts, Caps Lock, Shift tap,
///   and commits active composition on outside mouse clicks (B04A)
@objc(XingYuInputController)
final class XingYuInputController: IMKInputController {
    private static let zhModeId = "com.xingyuime.inputmethod.XingYu.zh"
    private static let enModeId = "com.xingyuime.inputmethod.XingYu.en"
    private static var sawNonXingYuInputSource: Bool = true
    private static var inputSourceObserver: InputSourceSwitchObserver?

    private final class InputSourceSwitchObserver: NSObject {
        @objc func handleInputSourceChanged(_ notification: Notification) {
            if Thread.isMainThread {
                XingYuInputController.recordInputSourceTransition()
            } else {
                DispatchQueue.main.async {
                    XingYuInputController.recordInputSourceTransition()
                }
            }
        }
    }

    static func installInputSourceObserver() {
        guard inputSourceObserver == nil else { return }
        let obs = InputSourceSwitchObserver()
        inputSourceObserver = obs
        DistributedNotificationCenter.default().addObserver(
            obs,
            selector: #selector(InputSourceSwitchObserver.handleInputSourceChanged(_:)),
            name: NSNotification.Name(kTISNotifySelectedKeyboardInputSourceChanged as String),
            object: nil,
            suspensionBehavior: .deliverImmediately
        )
        recordInputSourceTransition()
    }

    static func removeInputSourceObserver() {
        guard let obs = inputSourceObserver else { return }
        DistributedNotificationCenter.default().removeObserver(obs)
        inputSourceObserver = nil
    }

    private static func isXingYuInputSourceID(_ id: String) -> Bool {
        let bundleId = Bundle.main.bundleIdentifier ?? "com.xingyuime.inputmethod.XingYu"
        return id == bundleId || id == zhModeId || id == enModeId
    }

    private static func recordInputSourceTransition() {
        if let curId = currentKeyboardInputSourceID(), !isXingYuInputSourceID(curId) {
            sawNonXingYuInputSource = true
        }
    }

    private var lastSnapshot: CompositionSnapshot?
    private var lastRevision: UInt64 = 0
    private var wasComposing: Bool = false
    private var lastCompositionCaretRect: NSRect?
    private var shiftPressedAlone: Bool = false
    private var shiftDownKeyCode: UInt16 = 0
    private var shiftDownTime: TimeInterval = 0
    private var shiftDownKeyCount: UInt32 = 0
    private var shiftDownMouseScrollCount: UInt32 = 0
    private var lastImkModifiers: NSEvent.ModifierFlags = []
    private var activationGen: UInt64 = 0
    private var currentMenuModeId: String?
    private var syncingMenuModeDepth: Int = 0
    private var syncingTargetMode: String?
    private var sawSyncModeEcho: Bool = false
    private var syncModeSeq: UInt64 = 0
    private var syncModeEchoReceived: Bool = false
    private var pendingModeEchoes: [(modeId: String, expiresAt: TimeInterval)] = []
    private var activateSyncGraceUntil: TimeInterval = 0
    private var activeBundleId: String?
    private weak var activeClient: (any IMKTextInput)?

    /// R2-03: True while an interactive special overlay picker (Accent / Kaomoji / Name / Radical) is open.
    private var isOverlayPickerActive: Bool {
        guard let snap = lastSnapshot, snap.isComposing else { return false }
        return snap.rawInput == "/ac"
            || snap.modeBadge == "颜"
            || snap.modeBadge == "名"
            || snap.modeBadge == "拆"
    }

    /// AP-11: Prefer IMK's live `self.client()` over a cached weak reference so callbacks remain reliable.
    func resolvedClient(_ sender: Any? = nil) -> (any IMKTextInput)? {
        if let c = sender as? (any IMKTextInput) { return c }
        if let c = self.client() { return c }
        return activeClient
    }

    /// A03: Strict live IMK client query WITHOUT falling back to cached `activeClient` (for voice security checks!).
    func liveImkClient() -> (any IMKTextInput)? {
        return self.client()
    }

    /// AP06-R1/R2/R3: Verify that this controller AND exact activation generation still own the shared IMK session.
    private func ownsSharedSession(_ gen: UInt64) -> Bool {
        return AppDelegate.activeController === self && AppDelegate.activeActivationGen == gen
    }

    override init!(server: IMKServer!, delegate: Any!, client inputClient: Any!) {
        super.init(server: server, delegate: delegate, client: inputClient)
    }

    // Match Squirrel/fcitx5-macos: subscribe to keyDown & flagsChanged so IMK preserves default outside-click commit
    // while ModifierTapWatcher also covers Chromium/Electron apps whose NSView drops flagsChanged before IMK.
    override func recognizedEvents(_ sender: Any!) -> Int {
        return Int(
            NSEvent.EventTypeMask.keyDown.rawValue
            | NSEvent.EventTypeMask.flagsChanged.rawValue
        )
    }

    private func syncMenuBarMode(isAscii: Bool, client: any IMKTextInput) {
        guard !IsSecureEventInputEnabled() else { return }
        let myGen = activationGen
        let target = isAscii ? Self.enModeId : Self.zhModeId
        guard currentMenuModeId != target else { return }
        let now = ProcessInfo.processInfo.systemUptime
        pendingModeEchoes.removeAll { $0.expiresAt < now }
        syncModeSeq &+= 1
        let mySeq = syncModeSeq
        syncModeEchoReceived = false
        let prevTarget = syncingTargetMode
        let prevSawEcho = sawSyncModeEcho
        syncingMenuModeDepth += 1
        syncingTargetMode = target
        sawSyncModeEcho = false
        currentMenuModeId = target
        client.selectMode(target)
        let echoedSync = sawSyncModeEcho
        syncingMenuModeDepth -= 1
        syncingTargetMode = prevTarget
        sawSyncModeEcho = prevSawEcho
        guard ownsSharedSession(myGen), syncModeSeq == mySeq else { return }
        if echoedSync {
            // R4-F4: Only remove echoes for `target`, preserving any still-in-flight opposite-mode echo
            pendingModeEchoes.removeAll { $0.modeId == target }
            syncModeEchoReceived = true
            return
        }
        // R2-02 + M2: Only queue an async echo expectation when selectMode did NOT already echo synchronously
        if pendingModeEchoes.count >= 8 {
            pendingModeEchoes.removeFirst(pendingModeEchoes.count - 7)
        }
        pendingModeEchoes.append((target, ProcessInfo.processInfo.systemUptime + 0.35))
        // Fallback for clients/apps where IMK client.selectMode(_:) does not propagate to TSM menu bar icon:
        // check after 15ms only if an async setValue echo has not already confirmed this transition.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.015) { [weak self] in
            guard let self = self,
                  !IsSecureEventInputEnabled(),
                  self.ownsSharedSession(myGen),
                  self.syncModeSeq == mySeq,
                  !self.syncModeEchoReceived,
                  self.currentMenuModeId == target else { return }
            guard let curId = Self.currentKeyboardInputSourceID(),
                  Self.isXingYuInputSourceID(curId) else { return }
            if curId == target {
                // R4-F4 + R5-F4: TSM already reflects target; tighten all in-flight echo windows to 80ms
                // so delayed async setValue deliveries are not misread as manual clicks, without lingering.
                let tightened = ProcessInfo.processInfo.systemUptime + 0.08
                for i in self.pendingModeEchoes.indices {
                    if self.pendingModeEchoes[i].expiresAt > tightened {
                        self.pendingModeEchoes[i].expiresAt = tightened
                    }
                }
                self.syncModeEchoReceived = true
                return
            }
            // includeAllInstalled: false resolves in ~0.01ms (vs ~6.9ms for full installed scan)
            let filter = [kTISPropertyInputSourceID as String: target] as CFDictionary
            if let list = TISCreateInputSourceList(filter, false)?.takeRetainedValue() as? [TISInputSource],
               let desired = list.first {
                let fbPrevTarget = self.syncingTargetMode
                let fbPrevSawEcho = self.sawSyncModeEcho
                self.syncingMenuModeDepth += 1
                self.syncingTargetMode = target
                self.sawSyncModeEcho = false
                let st = TISSelectInputSource(desired)
                let fbEchoedSync = self.sawSyncModeEcho
                self.syncingMenuModeDepth -= 1
                self.syncingTargetMode = fbPrevTarget
                self.sawSyncModeEcho = fbPrevSawEcho
                if st == noErr && self.ownsSharedSession(myGen) && self.syncModeSeq == mySeq && self.currentMenuModeId == target {
                    self.pendingModeEchoes.removeAll { $0.modeId == target }
                    if fbEchoedSync {
                        self.syncModeEchoReceived = true
                    } else {
                        self.pendingModeEchoes.append((target, ProcessInfo.processInfo.systemUptime + 0.35))
                    }
                }
            }
        }
    }

    override func setValue(_ value: Any!, forTag tag: Int, client sender: Any!) {
        super.setValue(value, forTag: tag, client: sender)
        let myGen = activationGen
        guard ownsSharedSession(myGen),
              !IsSecureEventInputEnabled(),
              tag == Int(kTextServiceInputModePropertyTag),
              let modeId = value as? String,
              (modeId == Self.zhModeId || modeId == Self.enModeId) else {
            return
        }
        // R2-02: Handle synchronous echo during client.selectMode without leaving a ghost entry in pendingModeEchoes
        if syncingMenuModeDepth > 0 {
            if modeId == syncingTargetMode {
                sawSyncModeEcho = true
            }
            return
        }
        let now = ProcessInfo.processInfo.systemUptime
        pendingModeEchoes.removeAll { $0.expiresAt < now }
        // D1 + R3-F1: Consume delayed async XPC echoes from our own client.selectMode(...) calls without clobbering currentMenuModeId
        if let idx = pendingModeEchoes.firstIndex(where: { $0.modeId == modeId }) {
            pendingModeEchoes.removeFirst(idx + 1)
            if pendingModeEchoes.isEmpty && modeId == currentMenuModeId {
                syncModeEchoReceived = true
            }
            return
        }
        // D1: Ignore stale initial TSM mode deliveries right after activateServer so per-app CN/EN state is never clobbered
        if now < activateSyncGraceUntil {
            let curAscii = (AppDelegate.sharedEngine.snapshot().snapshot ?? lastSnapshot)?.isAsciiMode ?? false
            let expectedMode = curAscii ? Self.enModeId : Self.zhModeId
            if modeId != expectedMode && pendingModeEchoes.isEmpty, let c = resolvedClient(sender) {
                currentMenuModeId = modeId
                syncMenuBarMode(isAscii: curAscii, client: c)
            }
            return
        }
        pendingModeEchoes.removeAll()
        currentMenuModeId = modeId
        let wantAscii = (modeId == Self.enModeId)
        let curSnap = AppDelegate.sharedEngine.snapshot().snapshot ?? lastSnapshot
        let curAscii = curSnap?.isAsciiMode ?? false
        if curAscii != wantAscii {
            if let c = resolvedClient(sender), (wasComposing || lastSnapshot?.isComposing == true) {
                commitComposition(c)
                guard ownsSharedSession(myGen) else { return }
            }
            // R2-04: Re-check ascii_mode AFTER commitComposition (closing Accent Picker may have already restored ascii_mode!)
            let postSnap = AppDelegate.sharedEngine.snapshot()
            let postAscii = postSnap.snapshot?.isAsciiMode ?? curAscii
            let res = (postAscii != wantAscii) ? AppDelegate.sharedEngine.toggleMode(0) : postSnap
            lastSnapshot = res.snapshot
            lastRevision = res.revision
            if let c = resolvedClient(sender) {
                applyState(res, to: c)
            }
        }
    }

    override func mouseDown(
        onCharacterIndex index: Int,
        coordinate point: NSPoint,
        withModifier flags: Int,
        continueTracking keepTracking: UnsafeMutablePointer<ObjCBool>!,
        client sender: Any!
    ) -> Bool {
        if wasComposing || lastSnapshot?.isComposing == true {
            commitComposition(sender)
        }
        keepTracking?.pointee = false
        return false
    }

    private static func currentKeyboardInputSourceID() -> String? {
        guard let cur = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
              let ptr = TISGetInputSourceProperty(cur, kTISPropertyInputSourceID) else {
            return nil
        }
        return Unmanaged<CFString>.fromOpaque(ptr).takeUnretainedValue() as String
    }

    private func bindSharedSessionCallbacks(gen: UInt64) {
        bindPanelCallbacks()
        // AP-05 + AP06 + B04/B05 + R5-F2: Bind async wake strictly to active controller + generation & guard SecureEventInput!
        AppDelegate.sharedEngine.onAsyncStateUpdate = { [weak self] _ in
            guard let self = self,
                  AppDelegate.activeController === self,
                  AppDelegate.activeActivationGen == gen,
                  !self.clearOnSecureInputIfNeeded(),
                  let client = self.resolvedClient() else { return }
            let res = AppDelegate.sharedEngine.snapshot()
            self.applyState(res, to: client)
        }
    }

    /// Unified session activation / reclaim path (used by `activateServer`, keyboard-event reclaim, and menu-action reclaim).
    /// Ensures `sawNonXingYuInputSource` is consumed only after synchronous IMK IPC re-entrancy guards pass (R4-F5) and
    /// `ModifierTapWatcher` starts only after `focusApp` and `syncMenuBarMode` complete.
    @discardableResult
    private func reclaimSharedSession(
        client: (any IMKTextInput)?,
        preserveLastImkModifiers: Bool = false
    ) -> Bool {
        let now = ProcessInfo.processInfo.systemUptime
        // A03: Even if macOS skipped `deactivateServer` before reclaiming focus, immediately invalidate
        // any prior activationGen's voice dictation session BEFORE advancing `activeActivationGen`!
        let prevGlobalGen = AppDelegate.activeActivationGen
        if prevGlobalGen != 0 {
            VoiceDictationCoordinator.shared.cancelForDeactivation(activationGen: prevGlobalGen)
        }
        AppDelegate.nextActivationGen &+= 1
        let myGen = AppDelegate.nextActivationGen
        AppDelegate.activeActivationGen = myGen
        activationGen = myGen
        AppDelegate.activeController = self
        activeClient = client
        shiftPressedAlone = false
        currentMenuModeId = nil
        syncModeEchoReceived = false
        pendingModeEchoes.removeAll()
        activateSyncGraceUntil = now + 0.35
        activeBundleId = nil
        lastSnapshot = nil
        if !preserveLastImkModifiers {
            lastImkModifiers = Self.currentDeviceIndependentModifiers()
        }
        AppDelegate.sharedEngine.clearComposition()
        AppDelegate.candidatePanel.hide()
        if wasComposing {
            wasComposing = false
            client?.setMarkedText(
                "",
                selectionRange: NSRange(location: 0, length: 0),
                replacementRange: NSRange(location: NSNotFound, length: 0)
            )
            guard ownsSharedSession(myGen) else { return false }
        }
        // AP05 + AP06-R3-02 + R4-F5: Re-verify ownership after synchronous IMK client query BEFORE consuming sawNonXingYuInputSource
        let bundleId = client?.bundleIdentifier() ?? ""
        guard ownsSharedSession(myGen) else { return false }
        activeBundleId = (client != nil) ? bundleId.lowercased() : nil
        let switchedFromNonXingYu = Self.sawNonXingYuInputSource
        Self.sawNonXingYuInputSource = false
        var res = AppDelegate.sharedEngine.focusApp(bundleId)
        // F8 + R2-F1: If user switched directly from a non-XingYu source to XingYu.en, honor .en instead of snapping back to .zh.
        if switchedFromNonXingYu,
           Self.currentKeyboardInputSourceID() == Self.enModeId,
           res.snapshot?.isAsciiMode == false {
            res = AppDelegate.sharedEngine.toggleMode(0)
        }
        lastSnapshot = res.snapshot
        lastRevision = res.revision
        if !IsSecureEventInputEnabled(), let c = client, let snap = res.snapshot {
            syncMenuBarMode(isAscii: snap.isAsciiMode, client: c)
            guard ownsSharedSession(myGen) else { return false }
        }
        bindSharedSessionCallbacks(gen: myGen)
        ModifierTapWatcher.shared.start(for: self, gen: myGen)
        return true
    }

    override func activateServer(_ sender: Any!) {
        super.activateServer(sender)
        lastCompositionCaretRect = nil
        _ = reclaimSharedSession(client: resolvedClient(sender), preserveLastImkModifiers: false)
    }

    override func deactivateServer(_ sender: Any!) {
        let myGen = activationGen
        let ownedBeforeDeactivate = ownsSharedSession(myGen)
        // A03 + R305: Allocate a globally unique generation from `nextActivationGen` so re-entrant
        // `reclaimSharedSession` can NEVER collide with `deactivatedGen`, while ONLY advancing
        // `AppDelegate.activeActivationGen` when THIS controller was the active owner!
        AppDelegate.nextActivationGen &+= 1
        let deactivatedGen = AppDelegate.nextActivationGen
        activationGen = deactivatedGen
        if ownedBeforeDeactivate {
            AppDelegate.activeActivationGen = deactivatedGen
            VoiceDictationCoordinator.shared.cancelForDeactivation(activationGen: myGen)
        }
        // AP06-R1/R3: Commit client text FIRST (consuming local state beforehand), then re-check ownership
        // AFTER insertText/setMarkedText returns so re-entrant activateServer on self or another controller is NEVER clobbered!
        if let client = resolvedClient(sender) {
            commitCompositionInternal(client, clearSharedEngine: false)
        }
        if ownedBeforeDeactivate
            && AppDelegate.activeController === self
            && AppDelegate.activeActivationGen == deactivatedGen {
            ModifierTapWatcher.shared.stop()
            AppDelegate.sharedEngine.onAsyncStateUpdate = nil
            AppDelegate.sharedEngine.clearComposition()
            AppDelegate.candidatePanel.hide()
            AppDelegate.activeController = nil
        }
        if activationGen == deactivatedGen {
            shiftPressedAlone = false
            pendingModeEchoes.removeAll()
            activateSyncGraceUntil = 0
            activeBundleId = nil
            activeClient = nil
            wasComposing = false
            lastSnapshot = nil
        }
        // AP-10: Offload disk persistence so app switching stays instantaneous.
        AppDelegate.persistenceQueue.async {
            _ = AppDelegate.sharedEngine.flushUserFreq()
        }
        super.deactivateServer(sender)
    }

    /// N09 + A03: Commit voice transcript through controller ONLY if live `self.client()` matches `expectedClient`!
    func commitVoiceText(_ text: String, expectedActivationGen: UInt64, expectedClient: any IMKTextInput) -> Bool {
        guard !text.isEmpty,
              !IsSecureEventInputEnabled(),
              ownsSharedSession(expectedActivationGen),
              let liveBefore = self.client(),
              (liveBefore as AnyObject) === (expectedClient as AnyObject) else {
            return false
        }
        if wasComposing || lastSnapshot?.isComposing == true {
            commitCompositionInternal(expectedClient, clearSharedEngine: true)
            guard ownsSharedSession(expectedActivationGen),
                  !IsSecureEventInputEnabled(),
                  let liveAfter = self.client(),
                  (liveAfter as AnyObject) === (expectedClient as AnyObject) else {
                return false
            }
        }
        expectedClient.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
        return true
    }

    override func commitComposition(_ sender: Any!) {
        let isCurrent = ownsSharedSession(activationGen) || AppDelegate.activeController == nil
        commitCompositionInternal(resolvedClient(sender), clearSharedEngine: isCurrent)
    }

    private func commitCompositionInternal(_ client: (any IMKTextInput)?, clearSharedEngine: Bool) {
        let myGen = activationGen
        // AP06-R1: Consume local snapshot/composing state BEFORE calling synchronous IMK client callbacks
        // so re-entrant deactivateServer/commitComposition/activateServer can never double-commit or wipe new state!
        let snapToCommit = lastSnapshot
        let hadMarked = wasComposing
        lastCompositionCaretRect = nil
        lastSnapshot = nil
        wasComposing = false

        if let client = client {
            // B05 + B07A + MAC01 + R2-03: Never insert stale composition in SecureEventInput or virtual `/ac` / Kaomoji `/ywz`;
            // when F6-F10 Japanese script conversion is active, commit the converted text instead of rawInput!
            if !IsSecureEventInputEnabled(),
               let snap = snapToCommit,
               snap.isComposing,
               !snap.rawInput.isEmpty,
               snap.rawInput != "/ac",
               snap.modeBadge != "颜",
               !snap.rawInput.hasPrefix("/ywz") {
                let textToCommit: String = {
                    // JA07: Preserve active converted Bunsetsu clauses on blur/deactivate instead of dumping raw Romaji!
                    if !snap.jaClauses.isEmpty {
                        return snap.jaClauses.joined()
                    }
                    if let first = snap.candidates.first,
                       first.kind == "ja_convert",
                       !first.text.isEmpty {
                        return first.text
                    }
                    return snap.selectedPrefix + snap.rawInput
                }()
                client.insertText(textToCommit, replacementRange: NSRange(location: NSNotFound, length: 0))
            } else if hadMarked {
                client.setMarkedText(
                    "",
                    selectionRange: NSRange(location: 0, length: 0),
                    replacementRange: NSRange(location: NSNotFound, length: 0)
                )
            }
        }
        // AP06-R1/R3: Re-verify ownership after synchronous IMK client callbacks before mutating shared engine/panel.
        let stillOwnsShared = (AppDelegate.activeController === nil) || ownsSharedSession(myGen)
        if clearSharedEngine && stillOwnsShared {
            AppDelegate.sharedEngine.clearComposition()
            AppDelegate.candidatePanel.hide()
        }
        if activationGen == myGen {
            lastSnapshot = nil
            wasComposing = false
        }
    }

    private static func formatMenuShortcut(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return "未设置" }
        var out = trimmed
        out = out.replacingOccurrences(of: "Ctrl+", with: "⌃")
        out = out.replacingOccurrences(of: "Alt+", with: "⌥")
        out = out.replacingOccurrences(of: "Shift+", with: "⇧")
        return out
    }

    override func menu() -> NSMenu! {
        let menu = NSMenu(title: "星语输入法")
        let snap = AppDelegate.sharedEngine.snapshot().snapshot ?? lastSnapshot
        let hk = AppDelegate.cachedHotkeys
        let swLabel: String = switch AppDelegate.cachedCnEnSwitch {
        case "lshift": "左 Shift"
        case "rshift": "右 Shift"
        case "ctrl": "Control"
        case "none": "菜单切换"
        default: "Shift"
        }

        let cnEnTitle = (snap?.isAsciiMode == true) ? "切换为中文输入 (\(swLabel))" : "切换为英文直输 (\(swLabel))"
        menu.addItem(withTitle: cnEnTitle, action: #selector(menuToggleAscii(_:)), keyEquivalent: "")

        let punctItem = NSMenuItem(title: (snap?.isAsciiPunct == true) ? "切换为中文标点" : "切换为英文半角标点", action: #selector(menuTogglePunct(_:)), keyEquivalent: "")
        menu.addItem(punctItem)

        let shapeItem = NSMenuItem(title: "全角字符模式", action: #selector(menuToggleFullShape(_:)), keyEquivalent: "")
        shapeItem.state = (snap?.isFullShape == true) ? .on : .off
        menu.addItem(shapeItem)

        menu.addItem(.separator())

        let twItem = NSMenuItem(title: "台湾繁体模式 (\(Self.formatMenuShortcut(hk["toggle_tw"] ?? "Ctrl+Shift+F")))", action: #selector(menuToggleTw(_:)), keyEquivalent: "")
        twItem.state = (snap?.isTraditional == true) ? .on : .off
        menu.addItem(twItem)

        let jaItem = NSMenuItem(title: "完整日语输入法 (\(Self.formatMenuShortcut(hk["toggle_ja"] ?? "Ctrl+Shift+J")))", action: #selector(menuToggleJa(_:)), keyEquivalent: "")
        jaItem.state = (snap?.isJaMode == true) ? .on : .off
        menu.addItem(jaItem)

        menu.addItem(withTitle: "人名模式 (\(Self.formatMenuShortcut(hk["toggle_name_mode"] ?? "Ctrl+Shift+R")))", action: #selector(menuToggleNameMode(_:)), keyEquivalent: "")
        menu.addItem(withTitle: "拆字与五笔画反查 (\(Self.formatMenuShortcut(hk["toggle_radical"] ?? "Shift+U")))", action: #selector(menuToggleRadicalMode(_:)), keyEquivalent: "")
        menu.addItem(withTitle: "变音欧洲字母选择器 (\(Self.formatMenuShortcut(hk["accent_picker"] ?? "Ctrl+Shift+'")))", action: #selector(menuToggleAccent(_:)), keyEquivalent: "")
        menu.addItem(.separator())
        menu.addItem(withTitle: "基础离线听写", action: #selector(menuVoiceBase(_:)), keyEquivalent: "")
        menu.addItem(withTitle: "AI 语音听写", action: #selector(menuVoiceAi(_:)), keyEquivalent: "")
        menu.addItem(.separator())
        menu.addItem(withTitle: "偏好设置…", action: #selector(menuOpenSettings(_:)), keyEquivalent: "")
        return menu
    }

    private func clearOnSecureInputIfNeeded() -> Bool {
        guard IsSecureEventInputEnabled() else { return false }
        let myGen = activationGen
        let hadMarked = wasComposing
        lastSnapshot = nil
        wasComposing = false
        if hadMarked, let c = resolvedClient() {
            c.setMarkedText(
                "",
                selectionRange: NSRange(location: 0, length: 0),
                replacementRange: NSRange(location: NSNotFound, length: 0)
            )
        }
        if ownsSharedSession(myGen) {
            AppDelegate.sharedEngine.clearComposition()
            AppDelegate.candidatePanel.hide()
        }
        return true
    }

    /// R4-F2: Gate all menu mode-toggle actions on shared session ownership (reviving when activeController is nil,
    /// refusing to corrupt a different active controller's shared engine).
    private func performMenuToggle(_ cmd: UInt32) {
        guard !clearOnSecureInputIfNeeded() else { return }
        let client = resolvedClient()
        if !ownsSharedSession(activationGen) {
            guard AppDelegate.activeController == nil else { return }
            guard reclaimSharedSession(client: client, preserveLastImkModifiers: false) else { return }
        }
        let res = AppDelegate.sharedEngine.toggleMode(cmd)
        lastSnapshot = res.snapshot
        lastRevision = res.revision
        if let c = client { applyState(res, to: c) }
    }

    @objc func menuToggleAscii(_ sender: Any?) { performMenuToggle(0) }
    @objc func menuTogglePunct(_ sender: Any?) { performMenuToggle(3) }
    @objc func menuToggleFullShape(_ sender: Any?) { performMenuToggle(5) }
    @objc func menuToggleTw(_ sender: Any?) { performMenuToggle(1) }
    @objc func menuToggleJa(_ sender: Any?) { performMenuToggle(2) }
    @objc func menuToggleNameMode(_ sender: Any?) { performMenuToggle(6) }
    @objc func menuToggleRadicalMode(_ sender: Any?) { performMenuToggle(7) }
    @objc func menuToggleAccent(_ sender: Any?) { performMenuToggle(4) }
    @objc func menuVoiceBase(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        VoiceDictationCoordinator.shared.toggle(track: "base", client: liveImkClient(), controller: self, activationGen: activationGen)
    }
    @objc func menuVoiceAi(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        VoiceDictationCoordinator.shared.toggle(track: "ai", client: liveImkClient(), controller: self, activationGen: activationGen)
    }

    @objc func menuOpenSettings(_ sender: Any?) {
        AppDelegate.shared?.openSettingsWindow()
    }

    @objc override func showPreferences(_ sender: Any!) {
        AppDelegate.shared?.openSettingsWindow()
    }

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event = event, let client = sender as? (any IMKTextInput) else {
            return false
        }
        activeClient = client

        // B05 + AP06-R2 + R2-F3 + R5-F5: Strict password & secure input bypass BEFORE session reclaim so
        // password fields never start ModifierTapWatcher or delete selected text with setMarkedText("").
        if IsSecureEventInputEnabled() {
            VoiceDictationCoordinator.shared.cancelForDeactivation(activationGen: activationGen)
            shiftPressedAlone = false
            ModifierTapWatcher.shared.cancelPendingTap()
            let myGen = activationGen
            let hadMarked = wasComposing
            lastSnapshot = nil
            wasComposing = false
            if hadMarked {
                client.setMarkedText(
                    "",
                    selectionRange: NSRange(location: 0, length: 0),
                    replacementRange: NSRange(location: NSNotFound, length: 0)
                )
            }
            if ownsSharedSession(myGen) || AppDelegate.activeController == nil {
                AppDelegate.sharedEngine.clearComposition()
                AppDelegate.candidatePanel.hide()
            }
            return false
        }

        // B04A + AP-12 + R4-F3: Explicit mouse-click handling BEFORE keyboard session reclaim so
        // stray clicks on inactive controllers never steal ownership or corrupt an active session.
        if event.type == .leftMouseDown || event.type == .rightMouseDown || event.type == .otherMouseDown {
            shiftPressedAlone = false
            if ownsSharedSession(activationGen) {
                ModifierTapWatcher.shared.cancelPendingTap()
                if event.type == .leftMouseDown && (wasComposing || lastSnapshot?.isComposing == true) {
                    commitComposition(client)
                }
            } else {
                lastSnapshot = nil
                if wasComposing {
                    wasComposing = false
                    client.setMarkedText(
                        "",
                        selectionRange: NSRange(location: 0, length: 0),
                        replacementRange: NSRange(location: NSNotFound, length: 0)
                    )
                }
            }
            return false
        }

        guard event.type == .flagsChanged || event.type == .keyDown else {
            return false
        }

        // R4-F3: Reclaim shared session ownership if `activeController` is nil OR stale (missed deactivateServer)
        if !ownsSharedSession(activationGen) {
            guard reclaimSharedSession(
                client: client,
                preserveLastImkModifiers: (event.type == .flagsChanged)
            ) else {
                return false
            }
        }

        if event.type == .flagsChanged {
            return handleFlagsChanged(event, client: client)
        }

        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)

        // Any key down cancels a pending solo Shift tap (R2-F2: preserve newer Shift/Ctrl press on delayed Electron keyDown IPC)
        shiftPressedAlone = false
        ModifierTapWatcher.shared.cancelPendingTap(eventTimestamp: event.timestamp, modifiers: flags)

        // AP-12: Commit active composition cleanly before Command (⌘) shortcuts so the candidate panel never orphans
        if flags.contains(.command) {
            if wasComposing || lastSnapshot?.isComposing == true {
                commitComposition(client)
            }
            return false
        }

        // V08: Swallow key-repeat events for the active hold-to-talk physical key BEFORE any IME/host routing!
        let vc = VoiceDictationCoordinator.shared
        if vc.shouldSwallowRepeatEvent(event, controller: self) {
            return true
        }
        // Dual-Track Voice Dictation Hotkeys & Esc cancel (B17 + N08 + V18: covers starting/listening/transcribing/error!)
        if !event.isARepeat {
            if Int(event.keyCode) == kVK_Escape && vc.isActiveForController(self) {
                vc.cancelActiveDictation()
                return true
            }
            vc.ensureCachedVoiceSettingsLoaded()
            let cfg = vc.currentHotkeyConfig
            if cfg.baseEnabled && vc.matchesConfiguredVoiceHotkey(event: event, spec: cfg.baseHotkey) {
                vc.toggle(track: "base", client: client, controller: self, activationGen: activationGen, triggerKeyCode: event.keyCode)
                return true
            }
            if cfg.aiMixedEnabled && vc.matchesConfiguredVoiceHotkey(event: event, spec: cfg.aiHotkey) {
                vc.toggle(track: "ai", client: client, controller: self, activationGen: activationGen, triggerKeyCode: event.keyCode)
                return true
            }
        }
        // R413 + R506 + R604: While inline voice card covers CandidatePanel, dismiss transient error cards first and
        // ONLY absorb actual translated candidate selection/paging keys (never Shift+1 '!', AZERTY letters, or normal typing)!
        if vc.isShowingErrorCard {
            vc.dismissTransientErrorIfShowing()
            if (wasComposing || lastSnapshot?.isComposing == true),
               let (txKey, txMask) = translateKeyEvent(event, flags: flags) {
                let noCtrlAlt = (txMask & ((1 << 2) | (1 << 3))) == 0
                let isCandSelectionKey = noCtrlAlt && (
                    txKey == 0x20 ||
                    (txKey >= 0x30 && txKey <= 0x39) ||
                    txKey == 0x5B || txKey == 0x5D ||
                    txKey == 0x3B || txKey == 0x27 ||
                    txKey == 0x2C || txKey == 0x2E ||
                    txKey == 0x2D || txKey == 0x3D ||
                    txKey == 0xFF55 || txKey == 0xFF56 ||
                    txKey == 0xFF52 || txKey == 0xFF54
                )
                if isCandSelectionKey {
                    return true
                }
            }
        } else if vc.isOverlayVisible {
            return true
        }

        // Windows-style Caps Lock: pass plain uppercase English straight through,
        // while keeping Ctrl/Option/F1-F12 global hotkeys and active overlay pickers (Accent/Kaomoji/Name/Radical) usable!
        if flags.contains(.capsLock) && !isOverlayPickerActive
            && !flags.contains(.control) && !flags.contains(.option)
            && !Self.isFunctionKeyCode(Int(event.keyCode)) {
            if wasComposing || lastSnapshot?.isComposing == true {
                commitComposition(client)
            }
            return false
        }

        guard let (keycode, mask) = translateKeyEvent(event, flags: flags) else {
            return false
        }

        // B09B + CORE02: Bind Space, Shift+Space, digits 1-9 (including CapsLock/AZERTY Shift+1..9), and [ / ]
        // strictly to the snapshot & revision ACTUALLY PRESENTED in CandidatePanel!
        let renderedSnap = AppDelegate.candidatePanel.presentedSnapshot ?? lastSnapshot
        let renderedRev = (AppDelegate.candidatePanel.presentedSnapshot != nil) ? AppDelegate.candidatePanel.presentedRevision : lastRevision
        let noCtrlAlt = (mask & ((1 << 2) | (1 << 3))) == 0
        if noCtrlAlt, let snap = renderedSnap, snap.isComposing {
            // JA01: In Japanese mode, route plain Space to Rust core so Bunsetsu clause entry/cycling works natively!
            if keycode == 0x20 && !(snap.isJaMode && (mask & 1) == 0) { // Space / Shift+Space -> select rendered highlighted candidate at rendered revision
                if !snap.candidates.isEmpty {
                    let hi = min(max(0, snap.highlightedIndex), snap.candidates.count - 1)
                    let res = AppDelegate.sharedEngine.selectCandidate(index: hi, revision: renderedRev)
                    applyState(res, to: client)
                }
                return true
            }
            let isUrlRaw = snap.isRawPassthrough || snap.digitAppends || snap.candidates.first?.kind == "raw_url"
            let rawBytes = Array(snap.rawInput.utf8)
            let trailingUpperTechStem: Bool = {
                let n = rawBytes.count
                guard n >= 1 else { return false }
                let isUpper: (UInt8) -> Bool = { $0 >= 65 && $0 <= 90 }
                let isLower: (UInt8) -> Bool = { $0 >= 97 && $0 <= 122 }
                return isUpper(rawBytes[n - 1])
                    || (n >= 3 && isLower(rawBytes[n - 1]) && isUpper(rawBytes[n - 2]) && isUpper(rawBytes[n - 3]))
            }()
            // D09 + R2-D06: Defer to authoritative Rust `snap.digitAppends` (covering ALL EXTRA_DOMAIN_STEMS
            // like charlie18@, noreply1@, foxmail1@) plus trailing_upper_tech_stem (`RTX5080`, `M4`, `IPv6`).
            let isTechDigitCont = keycode >= 0x30 && keycode <= 0x39
                && snap.rawInput.contains(where: { $0.isUppercase })
                && snap.rawInput.utf8.allSatisfy { b in
                    (b >= 48 && b <= 57) || (b >= 65 && b <= 90) || (b >= 97 && b <= 122)
                        || b == 45 || b == 95 || b == 43 || b == 35 || b == 47
                }
                && (keycode == 0x30
                    || trailingUpperTechStem
                    || Int(keycode - 0x31) >= snap.candidates.count
                    || snap.rawInput.last.map { $0.isNumber || $0 == "-" || $0 == "_" || $0 == "/" } == true
                    || (snap.rawInput.count >= 2 && snap.rawInput.allSatisfy { $0.isUppercase } && snap.candidates.allSatisfy { $0.text.allSatisfy { $0.isASCII } }))
            if keycode >= 0x31 && keycode <= 0x39 && !isUrlRaw && !isTechDigitCont && snap.modeBadge != "V" && !(snap.modeBadge == "拆" && snap.rawInput.count == 1 && snap.rawInput.first?.isUppercase == true) { // Digits 1-9 (skip URL/tech-alnum/email-stem, VMagic & Shift+letter Radical anti-acronym!)
                let idx = Int(keycode - 0x31)
                if idx < snap.candidates.count {
                    let res = AppDelegate.sharedEngine.selectCandidate(index: idx, revision: renderedRev)
                    applyState(res, to: client)
                }
                // Consume out-of-bounds digit cleanly instead of falling back to unversioned processKey!
                return true
            }
            // Note: `[` / `]` (partial_commit_brackets vs page_brackets) route straight to core processKey below
            // so Rust precedence AND frequency/bigram learning stay 100% consistent with Windows!
        }

        let res = AppDelegate.sharedEngine.processKey(keycode: keycode, mask: mask, sensitive: false)
        applyState(res, to: client)
        return res.handled
    }

    private static func currentDeviceIndependentModifiers() -> NSEvent.ModifierFlags {
        let cg = CGEventSource.flagsState(.combinedSessionState)
        var out: NSEvent.ModifierFlags = []
        if cg.contains(.maskAlphaShift) { out.insert(.capsLock) }
        if cg.contains(.maskShift) { out.insert(.shift) }
        if cg.contains(.maskControl) { out.insert(.control) }
        if cg.contains(.maskAlternate) { out.insert(.option) }
        if cg.contains(.maskCommand) { out.insert(.command) }
        return out
    }

    func triggerModifierTapFromWatcher(isCtrl: Bool, expectedGen: UInt64) {
        guard ownsSharedSession(expectedGen),
              !IsSecureEventInputEnabled(),
              let client = resolvedClient() else { return }
        shiftPressedAlone = false
        let res = isCtrl
            ? AppDelegate.sharedEngine.ctrlTap()
            : AppDelegate.sharedEngine.shiftTap()
        applyState(res, to: client)
    }

    func triggerCapsLockOnFromWatcher(expectedGen: UInt64) {
        guard ownsSharedSession(expectedGen),
              !IsSecureEventInputEnabled(),
              !isOverlayPickerActive,
              (wasComposing || lastSnapshot?.isComposing == true),
              let client = resolvedClient() else { return }
        shiftPressedAlone = false
        commitComposition(client)
    }

    private func handleFlagsChanged(_ event: NSEvent, client: any IMKTextInput) -> Bool {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let changes = lastImkModifiers.symmetricDifference(flags)
        lastImkModifiers = flags
        let now = ProcessInfo.processInfo.systemUptime
        let ts = event.timestamp > 0 ? event.timestamp : now
        var kc = event.keyCode
        // F5: Infer modifier keyCode when remote desktop / Universal Control / synthetic events pass keyCode == 0.
        // On release, reuse armed shiftDownKeyCode so right-side modifiers (60/62) match after device flags clear.
        if kc == 0 {
            if changes.contains(.capsLock) {
                kc = UInt16(kVK_CapsLock)
            } else if changes.contains(.shift) {
                if !flags.contains(.shift), shiftPressedAlone, (shiftDownKeyCode == 56 || shiftDownKeyCode == 60) {
                    kc = shiftDownKeyCode
                } else {
                    let isRight = ((event.modifierFlags.rawValue & 0x0000_0004) != 0)
                        || CGEventSource.keyState(.combinedSessionState, key: 60)
                    kc = isRight ? 60 : 56
                }
            } else if changes.contains(.control) {
                if !flags.contains(.control), shiftPressedAlone, (shiftDownKeyCode == 59 || shiftDownKeyCode == 62) {
                    kc = shiftDownKeyCode
                } else {
                    let isRight = ((event.modifierFlags.rawValue & 0x0000_2000) != 0)
                        || CGEventSource.keyState(.combinedSessionState, key: 62)
                    kc = isRight ? 62 : 59
                }
            }
        }

        // Windows-style Caps Lock: toggling Caps Lock ON commits any active composition (except overlay pickers) so uppercase letters pass straight through
        if kc == UInt16(kVK_CapsLock) {
            shiftPressedAlone = false
            ModifierTapWatcher.shared.cancelPendingTap()
            if flags.contains(.capsLock) && !isOverlayPickerActive
                && (wasComposing || lastSnapshot?.isComposing == true) {
                commitComposition(client)
            }
            return false
        }

        if NSEvent.pressedMouseButtons != 0 {
            shiftPressedAlone = false
            ModifierTapWatcher.shared.cancelPendingTap()
            return false
        }

        let mode = AppDelegate.cachedCnEnSwitch
        if mode == "ctrl" {
            guard kc == 59 || kc == 62 else {
                shiftPressedAlone = false
                return false
            }
            if flags.contains(.control) && !flags.contains(.command) && !flags.contains(.shift) && !flags.contains(.option) {
                if shiftPressedAlone && shiftDownKeyCode != kc {
                    shiftPressedAlone = false
                    return false
                }
                // R2-F4: Reject arming if a key/mouse/scroll already fired between physical Control DOWN and XPC delivery
                let sinceFlags = CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: .flagsChanged)
                let sinceDown = event.timestamp > 0 ? max(0, now - event.timestamp) : sinceFlags
                if ModifierTapWatcher.anyNonModEventWithin(sinceDown) {
                    shiftPressedAlone = false
                    return false
                }
                shiftPressedAlone = true
                shiftDownKeyCode = kc
                shiftDownTime = ts
                shiftDownKeyCount = ModifierTapWatcher.keyDownCounter()
                shiftDownMouseScrollCount = ModifierTapWatcher.mouseAndScrollCounter()
                return false
            }
            if !flags.contains(.control) && shiftPressedAlone && shiftDownKeyCode == kc {
                shiftPressedAlone = false
                let elapsed = ts - shiftDownTime
                if elapsed >= 0 && elapsed < 0.45
                    && ModifierTapWatcher.keyDownCounter() == shiftDownKeyCount
                    && ModifierTapWatcher.mouseAndScrollCounter() == shiftDownMouseScrollCount
                    && ModifierTapWatcher.shared.claimNativeSwitch(eventTimestamp: event.timestamp) {
                    let res = AppDelegate.sharedEngine.ctrlTap()
                    applyState(res, to: client)
                }
            } else {
                shiftPressedAlone = false
            }
            return false
        }
        guard mode == "shift" || mode == "lshift" || mode == "rshift" else {
            shiftPressedAlone = false
            return false
        }
        let isAllowedShift: Bool = switch mode {
        case "lshift": kc == 56
        case "rshift": kc == 60
        default: kc == 56 || kc == 60
        }
        guard isAllowedShift else {
            shiftPressedAlone = false
            return false
        }
        if flags.contains(.shift) && !flags.contains(.command) && !flags.contains(.control) && !flags.contains(.option) {
            if shiftPressedAlone && shiftDownKeyCode != kc {
                // Pressing opposite Shift while holding one Shift cancels solo tap
                shiftPressedAlone = false
                return false
            }
            // R2-F4: Reject arming if a key/mouse/scroll already fired between physical Shift DOWN and XPC delivery
            let sinceFlags = CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: .flagsChanged)
            let sinceDown = event.timestamp > 0 ? max(0, now - event.timestamp) : sinceFlags
            if ModifierTapWatcher.anyNonModEventWithin(sinceDown) {
                shiftPressedAlone = false
                return false
            }
            shiftPressedAlone = true
            shiftDownKeyCode = kc
            shiftDownTime = ts
            shiftDownKeyCount = ModifierTapWatcher.keyDownCounter()
            shiftDownMouseScrollCount = ModifierTapWatcher.mouseAndScrollCounter()
            return false
        }
        if !flags.contains(.shift) && shiftPressedAlone && shiftDownKeyCode == kc {
            shiftPressedAlone = false
            let elapsed = ts - shiftDownTime
            if elapsed >= 0 && elapsed < 0.45
                && ModifierTapWatcher.keyDownCounter() == shiftDownKeyCount
                && ModifierTapWatcher.mouseAndScrollCounter() == shiftDownMouseScrollCount
                && ModifierTapWatcher.shared.claimNativeSwitch(eventTimestamp: event.timestamp) {
                let res = AppDelegate.sharedEngine.shiftTap()
                applyState(res, to: client)
            }
        } else {
            shiftPressedAlone = false
        }
        return false
    }

    private static func isFunctionKeyCode(_ keyCode: Int) -> Bool {
        switch keyCode {
        case kVK_F1, kVK_F2, kVK_F3, kVK_F4, kVK_F5, kVK_F6,
             kVK_F7, kVK_F8, kVK_F9, kVK_F10, kVK_F11, kVK_F12:
            return true
        default:
            return false
        }
    }

    private static func ansiKeyCodeToAscii(_ keyCode: Int) -> Int32? {
        switch keyCode {
        case kVK_ANSI_A: return 0x61; case kVK_ANSI_B: return 0x62; case kVK_ANSI_C: return 0x63
        case kVK_ANSI_D: return 0x64; case kVK_ANSI_E: return 0x65; case kVK_ANSI_F: return 0x66
        case kVK_ANSI_G: return 0x67; case kVK_ANSI_H: return 0x68; case kVK_ANSI_I: return 0x69
        case kVK_ANSI_J: return 0x6A; case kVK_ANSI_K: return 0x6B; case kVK_ANSI_L: return 0x6C
        case kVK_ANSI_M: return 0x6D; case kVK_ANSI_N: return 0x6E; case kVK_ANSI_O: return 0x6F
        case kVK_ANSI_P: return 0x70; case kVK_ANSI_Q: return 0x71; case kVK_ANSI_R: return 0x72
        case kVK_ANSI_S: return 0x73; case kVK_ANSI_T: return 0x74; case kVK_ANSI_U: return 0x75
        case kVK_ANSI_V: return 0x76; case kVK_ANSI_W: return 0x77; case kVK_ANSI_X: return 0x78
        case kVK_ANSI_Y: return 0x79; case kVK_ANSI_Z: return 0x7A
        case kVK_ANSI_0: return 0x30; case kVK_ANSI_1: return 0x31; case kVK_ANSI_2: return 0x32
        case kVK_ANSI_3: return 0x33; case kVK_ANSI_4: return 0x34; case kVK_ANSI_5: return 0x35
        case kVK_ANSI_6: return 0x36; case kVK_ANSI_7: return 0x37; case kVK_ANSI_8: return 0x38
        case kVK_ANSI_9: return 0x39
        case kVK_ANSI_Quote: return 0x27; case kVK_ANSI_Semicolon: return 0x3B
        case kVK_ANSI_Comma: return 0x2C; case kVK_ANSI_Period: return 0x2E
        case kVK_ANSI_Slash: return 0x2F; case kVK_ANSI_Minus: return 0x2D
        case kVK_ANSI_Equal: return 0x3D; case kVK_ANSI_LeftBracket: return 0x5B
        case kVK_ANSI_RightBracket: return 0x5D; case kVK_ANSI_Backslash: return 0x5C
        case kVK_ANSI_Grave: return 0x60
        default: return nil
        }
    }

    private func translateKeyEvent(_ event: NSEvent, flags: NSEvent.ModifierFlags) -> (Int32, Int32)? {
        var mask: Int32 = 0
        if flags.contains(.shift) { mask |= (1 << 0) }
        if flags.contains(.capsLock) { mask |= (1 << 1) }
        if flags.contains(.control) { mask |= (1 << 2) }
        if flags.contains(.option) { mask |= (1 << 3) }

        switch Int(event.keyCode) {
        case kVK_Delete: return (0xFF08, mask)
        case kVK_ForwardDelete: return (0xFFFF, mask)
        case kVK_Return, kVK_ANSI_KeypadEnter: return (0xFF0D, mask)
        case kVK_Escape: return (0xFF1B, mask)
        case kVK_Tab: return (0xFF09, mask)
        case kVK_Space: return (0x20, mask)
        case kVK_Home: return (0xFF50, mask)
        case kVK_End: return (0xFF57, mask)
        case kVK_LeftArrow: return (0xFF51, mask)
        case kVK_UpArrow: return (0xFF52, mask)
        case kVK_RightArrow: return (0xFF53, mask)
        case kVK_DownArrow: return (0xFF54, mask)
        case kVK_PageUp: return (0xFF55, mask)
        case kVK_PageDown: return (0xFF56, mask)
        case kVK_F1: return (0xFFBE, mask)
        case kVK_F2: return (0xFFBF, mask)
        case kVK_F3: return (0xFFC0, mask)
        case kVK_F4: return (0xFFC1, mask)
        case kVK_F5: return (0xFFC2, mask)
        case kVK_F6: return (0xFFC3, mask)
        case kVK_F7: return (0xFFC4, mask)
        case kVK_F8: return (0xFFC5, mask)
        case kVK_F9: return (0xFFC6, mask)
        case kVK_F10: return (0xFFC7, mask)
        case kVK_F11: return (0xFFC8, mask)
        case kVK_F12: return (0xFFC9, mask)
        default: break
        }

        // NUMPAD01: Map hardware Keypad digits & operators to canonical X11 keypad keysyms BEFORE
        // event.characters fallback so Numpad enters active composition without selecting candidates 1..9!
        if !flags.contains(.control) && !flags.contains(.option) && !flags.contains(.shift) {
            switch Int(event.keyCode) {
            case kVK_ANSI_Keypad0: return (0xFFB0, mask)
            case kVK_ANSI_Keypad1: return (0xFFB1, mask)
            case kVK_ANSI_Keypad2: return (0xFFB2, mask)
            case kVK_ANSI_Keypad3: return (0xFFB3, mask)
            case kVK_ANSI_Keypad4: return (0xFFB4, mask)
            case kVK_ANSI_Keypad5: return (0xFFB5, mask)
            case kVK_ANSI_Keypad6: return (0xFFB6, mask)
            case kVK_ANSI_Keypad7: return (0xFFB7, mask)
            case kVK_ANSI_Keypad8: return (0xFFB8, mask)
            case kVK_ANSI_Keypad9: return (0xFFB9, mask)
            case kVK_ANSI_KeypadDecimal: return (0xFFAE, mask)
            case kVK_ANSI_KeypadMultiply: return (0xFFAA, mask)
            case kVK_ANSI_KeypadPlus: return (0xFFAB, mask)
            case kVK_ANSI_KeypadMinus: return (0xFFAD, mask)
            case kVK_ANSI_KeypadDivide: return (0xFFAF, mask)
            case kVK_ANSI_KeypadEquals: return (0xFFBD, mask)
            default: break
            }
        }

        // For Control/Option custom hotkeys, resolve physical ANSI keyCode first so Option-key diacritics never break matching
        if flags.contains(.control) || flags.contains(.option),
           let baseAscii = Self.ansiKeyCodeToAscii(Int(event.keyCode)) {
            return (baseAscii, mask)
        }

        let chars: String? = (flags.contains(.control) || flags.contains(.option))
            ? event.charactersIgnoringModifiers
            : event.characters
        guard let firstScalar = chars?.unicodeScalars.first, firstScalar.isASCII else {
            return nil
        }
        let code = Int32(firstScalar.value)
        if code >= 0x20 && code <= 0x7E {
            return (code, mask)
        }
        return nil
    }

    private func bindPanelCallbacks() {
        let boundGen = activationGen
        AppDelegate.candidatePanel.onOpenSettings = {
            AppDelegate.shared?.openSettingsWindow()
        }
        AppDelegate.candidatePanel.onVoiceStart = { [weak self] track in
            guard let self = self,
                  AppDelegate.activeController === self,
                  AppDelegate.activeActivationGen == boundGen,
                  !self.clearOnSecureInputIfNeeded() else { return }
            VoiceDictationCoordinator.shared.toggle(
                track: track,
                client: self.liveImkClient(),
                controller: self,
                activationGen: boundGen,
                triggerKeyCode: nil
            )
        }
        AppDelegate.candidatePanel.onVoiceCycleTrack = { [weak self] in
            guard let self = self,
                  AppDelegate.activeController === self,
                  AppDelegate.activeActivationGen == boundGen else { return }
            VoiceDictationCoordinator.shared.cyclePreferredTrack(
                client: self.liveImkClient(),
                controller: self,
                activationGen: boundGen
            )
        }
        AppDelegate.candidatePanel.onVoiceCycleVariant = {
            VoiceDictationCoordinator.shared.cycleVariantOverride()
        }
        AppDelegate.candidatePanel.onVoiceCommit = {
            VoiceDictationCoordinator.shared.commitActiveFromInline()
        }
        AppDelegate.candidatePanel.onVoiceCancel = {
            VoiceDictationCoordinator.shared.cancelActiveDictation()
        }
        AppDelegate.candidatePanel.onScrollPage = { [weak self] next in
            guard AppDelegate.cachedPageMouseWheel,
                  !VoiceDictationCoordinator.shared.isOverlayVisible,
                  let self = self,
                  AppDelegate.activeController === self,
                  AppDelegate.activeActivationGen == boundGen,
                  !self.clearOnSecureInputIfNeeded(),
                  let client = self.resolvedClient() else { return }
            let kc: Int32 = next ? 0xFF56 : 0xFF55
            let res = AppDelegate.sharedEngine.processKey(keycode: kc, mask: 0, sensitive: false)
            self.applyState(res, to: client)
        }
        AppDelegate.candidatePanel.onSelectCandidate = { [weak self] idx, renderedRev in
            guard let self = self,
                  AppDelegate.activeController === self,
                  AppDelegate.activeActivationGen == boundGen,
                  !self.clearOnSecureInputIfNeeded(),
                  let client = self.resolvedClient() else { return }
            // B09B: Pass the exact rendered revision from the panel so async AI shifts cannot commit an unseen word
            let res = AppDelegate.sharedEngine.selectCandidate(index: idx, revision: renderedRev)
            self.applyState(res, to: client)
        }
        AppDelegate.candidatePanel.onCandidateAction = { [weak self] action, snap, renderedRev, idx, cand in
            guard let self = self,
                  AppDelegate.activeController === self,
                  AppDelegate.activeActivationGen == boundGen,
                  !self.clearOnSecureInputIfNeeded(),
                  let client = self.resolvedClient() else { return }
            guard renderedRev == self.lastRevision,
                  idx >= 0, idx < snap.candidates.count,
                  snap.candidates[idx].text == cand.text,
                  cand.kind == "native" else { return }
            // B09C: Consume core-computed global native rank & adjacent native neighbors directly
            let globalPos: Int
            if idx < snap.candidateNativeRanks.count, snap.candidateNativeRanks[idx] > 0 {
                globalPos = snap.candidateNativeRanks[idx]
            } else {
                return
            }
            let neighbor: String
            if action == "up" {
                neighbor = (idx < snap.candidatePrevWords.count ? snap.candidatePrevWords[idx] : nil) ?? ""
            } else if action == "down" {
                neighbor = (idx < snap.candidateNextWords.count ? snap.candidateNextWords[idx] : nil) ?? ""
            } else {
                neighbor = ""
            }
            let res = AppDelegate.sharedEngine.candidateAction(
                action: action,
                schemaId: snap.schemaId,
                code: snap.rawInput,
                word: cand.text,
                fromPos: globalPos,
                neighbor: neighbor
            )
            self.applyState(res, to: client)
        }
    }

    private static func utf16Offset(in text: String, utf8ByteOffset: Int) -> Int {
        let clamped = min(max(0, utf8ByteOffset), text.utf8.count)
        let utf8Idx = text.utf8.index(text.utf8.startIndex, offsetBy: clamped)
        let utf16Idx = utf8Idx.samePosition(in: text.utf16) ?? text.utf16.endIndex
        return text.utf16.distance(from: text.utf16.startIndex, to: utf16Idx)
    }

    private static func isValidScreenRect(_ rect: NSRect) -> Bool {
        guard rect.origin.x.isFinite, rect.origin.y.isFinite,
              rect.size.width.isFinite, rect.size.height.isFinite,
              !(rect.origin == .zero && rect.size == .zero) else {
            return false
        }
        return NSScreen.screens.contains { screen in
            let expanded = screen.frame.insetBy(dx: -80, dy: -80)
            return expanded.intersects(rect) || expanded.contains(rect.origin)
        }
    }

    func caretRectForVoice(client: (any IMKTextInput)?) -> NSRect {
        if let c = client {
            let r = resolveCaretRect(for: c, relIdx: 0)
            if Self.isValidScreenRect(r) {
                return r
            }
        }
        if let cached = lastCompositionCaretRect, Self.isValidScreenRect(cached) {
            return cached
        }
        let mouse = NSEvent.mouseLocation
        return NSRect(x: mouse.x, y: mouse.y - 24, width: 2, height: 20)
    }

    private func resolveCaretRect(for client: any IMKTextInput, relIdx: Int) -> NSRect {
        var lineRect = NSRect.zero
        client.attributes(forCharacterIndex: relIdx, lineHeightRectangle: &lineRect)
        if Self.isValidScreenRect(lineRect) {
            return lineRect
        }
        if relIdx != 0 {
            lineRect = .zero
            client.attributes(forCharacterIndex: 0, lineHeightRectangle: &lineRect)
            if Self.isValidScreenRect(lineRect) {
                return lineRect
            }
        }
        // AP13: `firstRect(forCharacterRange:)` takes an absolute document UTF-16 offset, never composition-relative relIdx!
        let marked = client.markedRange()
        let absLocation: Int
        if marked.location != NSNotFound {
            let clampedRel = min(max(0, relIdx), marked.length)
            absLocation = marked.location + clampedRel
        } else {
            let sel = client.selectedRange()
            absLocation = (sel.location != NSNotFound) ? sel.location : 0
        }
        let firstRect = client.firstRect(forCharacterRange: NSRange(location: absLocation, length: 0), actualRange: nil)
        if Self.isValidScreenRect(firstRect) {
            return firstRect
        }
        if marked.location != NSNotFound && absLocation != marked.location {
            let markedStartRect = client.firstRect(forCharacterRange: NSRange(location: marked.location, length: 0), actualRange: nil)
            if Self.isValidScreenRect(markedStartRect) {
                return markedStartRect
            }
        }
        let mouse = NSEvent.mouseLocation
        return NSRect(x: mouse.x, y: mouse.y - 24, width: 2, height: 20)
    }

    private static func inlinePreeditForEditorWithOffset(_ snap: CompositionSnapshot) -> (text: String, strippedPrefixUtf8: Int) {
        guard snap.isComposing,
              snap.rawInput != "/ac",
              !snap.preedit.hasPrefix("变音字母"),
              !snap.preedit.hasPrefix("〔人名模式〕") else {
            return ("", 0)
        }
        var s = snap.preedit.isEmpty ? snap.rawInput : snap.preedit
        var strippedUtf8 = 0
        if s.hasPrefix("〔人名〕 ") {
            strippedUtf8 = "〔人名〕 ".utf8.count
            s.removeFirst(5)
        } else if s.hasPrefix("〔人名〕") {
            strippedUtf8 = "〔人名〕".utf8.count
            s.removeFirst(4)
        }
        if let range = s.range(of: "  [") {
            s = String(s[..<range.lowerBound])
        }
        if let range = s.range(of: "〔") {
            s = String(s[..<range.lowerBound])
        }
        let leadingTrimmed = s.drop(while: { $0.isWhitespace })
        strippedUtf8 += s.utf8.count - leadingTrimmed.utf8.count
        return (String(leadingTrimmed).trimmingCharacters(in: .whitespaces), strippedUtf8)
    }

    private func applyState(_ res: KeyResult, to client: any IMKTextInput) {
        let myGen = activationGen
        let hadCommit = !(res.commit ?? "").isEmpty
        if hadCommit {
            lastCompositionCaretRect = nil
        }
        if let commit = res.commit, !commit.isEmpty {
            // AP-06 + AP06-R2 + AP06-R3-01 + R5-F3: Update local composing snapshot BEFORE synchronous insertText
            // so re-entrant deactivateServer/commitComposition cannot double-commit rawInput or an already-committed prefix!
            if res.snapshot?.isComposing != true {
                wasComposing = false
                lastSnapshot = nil
            } else {
                lastSnapshot = res.snapshot
                lastRevision = res.revision
            }
            client.insertText(commit, replacementRange: NSRange(location: NSNotFound, length: 0))
            guard ownsSharedSession(myGen) else { return }
        }
        guard let snap = res.snapshot else {
            if ownsSharedSession(myGen) {
                lastSnapshot = nil
                AppDelegate.candidatePanel.hide()
            }
            return
        }
        lastSnapshot = snap
        lastRevision = res.revision
        syncMenuBarMode(isAscii: snap.isAsciiMode, client: client)
        guard ownsSharedSession(myGen) else { return }

        if snap.isComposing {
            let wasAlreadyComposing = wasComposing
            let bundleId: String
            if let cached = activeBundleId {
                bundleId = cached
            } else {
                let fetched = (client.bundleIdentifier() ?? "").lowercased()
                guard ownsSharedSession(myGen) else { return }
                activeBundleId = fetched
                bundleId = fetched
            }
            let suppressInline = !bundleId.isEmpty && AppDelegate.cachedNonInlineApps.contains(bundleId)
            let (inlineText, strippedPrefixUtf8) = suppressInline ? ("", 0) : Self.inlinePreeditForEditorWithOffset(snap)
            let utf16Len = inlineText.utf16.count
            // R21: Both Rime and BuiltinEngine now emit cursorPos in UTF-8 bytes of snap.preedit;
            // adjust by any stripped leading tag ("〔人名〕 ") and map via utf16Offset so mid-composition
            // Rime cursor movement stays accurate AND BuiltinEngine caret lands at end of inlineText!
            let adjCursor = snap.cursorPos - strippedPrefixUtf8
            let relIdx: Int
            if inlineText.isEmpty || adjCursor <= 0 {
                relIdx = 0
            } else if adjCursor >= inlineText.utf8.count {
                relIdx = utf16Len
            } else {
                relIdx = Self.utf16Offset(in: inlineText, utf8ByteOffset: adjCursor)
            }
            if !inlineText.isEmpty {
                wasComposing = true
                let marked: NSAttributedString
                if snap.isJaMode && !snap.jaClauses.isEmpty && snap.jaActiveClause >= 0 {
                    let attr = NSMutableAttributedString()
                    for (ci, seg) in snap.jaClauses.enumerated() {
                        let isAct = (ci == snap.jaActiveClause)
                        var segAttrs: [NSAttributedString.Key: Any] = [
                            .underlineStyle: isAct ? NSUnderlineStyle.thick.rawValue : NSUnderlineStyle.single.rawValue,
                            .markedClauseSegment: ci,
                        ]
                        if isAct {
                            segAttrs[.underlineColor] = NSColor.controlAccentColor
                        }
                        attr.append(NSAttributedString(string: seg, attributes: segAttrs))
                    }
                    marked = attr
                } else {
                    marked = NSAttributedString(
                        string: inlineText,
                        attributes: [.underlineStyle: NSUnderlineStyle.single.rawValue]
                    )
                }
                client.setMarkedText(
                    marked,
                    selectionRange: NSRange(location: min(relIdx, utf16Len), length: 0),
                    replacementRange: NSRange(location: NSNotFound, length: 0)
                )
                guard ownsSharedSession(myGen) else { return }
            } else if wasComposing {
                wasComposing = false
                client.setMarkedText(
                    "",
                    selectionRange: NSRange(location: 0, length: 0),
                    replacementRange: NSRange(location: NSNotFound, length: 0)
                )
                guard ownsSharedSession(myGen) else { return }
            }
            // B07 + AP-09 + AP06-R2: Reuse cached composition-start caret rect mid-composition (avoiding
            // redundant synchronous IMK XPC round-trips & candidate-box horizontal jitter on every keystroke!).
            let lineRect: NSRect
            if wasAlreadyComposing && !hadCommit, let cached = lastCompositionCaretRect {
                lineRect = cached
            } else {
                let resolved = resolveCaretRect(for: client, relIdx: relIdx)
                guard ownsSharedSession(myGen) else { return }
                lastCompositionCaretRect = resolved
                lineRect = resolved
            }
            AppDelegate.candidatePanel.show(snapshot: snap, revision: res.revision, caretRect: lineRect)
        } else {
            lastCompositionCaretRect = nil
            // B06: Only clear marked text when exiting active composition without a commit (e.g. Backspace/Esc)
            if wasComposing {
                wasComposing = false
                client.setMarkedText(
                    "",
                    selectionRange: NSRange(location: 0, length: 0),
                    replacementRange: NSRange(location: NSNotFound, length: 0)
                )
                guard ownsSharedSession(myGen) else { return }
            }
            AppDelegate.candidatePanel.hide()
        }
    }
}

/// Unprivileged session-wide modifier tap watcher for apps (Chromium, Electron, VS Code, Antigravity, etc.)
/// whose NSView consumes `flagsChanged` without forwarding it to `NSTextInputContext` / `IMKInputController`.
/// Runs strictly on the main queue ONLY while XingYu IME owns the active IMK session, requires zero Accessibility
/// or Input Monitoring permissions, and deduplicates cleanly against native IMK `handleFlagsChanged`.
final class ModifierTapWatcher {
    static let shared = ModifierTapWatcher()

    private var timer: DispatchSourceTimer?
    private weak var targetController: XingYuInputController?
    private var targetGen: UInt64 = 0

    private var lastObservedFlagsCounter: UInt32 = 0
    private var prevShiftHeld: Bool = false
    private var prevCtrlHeld: Bool = false
    private var prevCapsHeld: Bool = false

    private var armed: Bool = false
    private var armedIsCtrl: Bool = false
    private var armedDownUptime: TimeInterval = 0
    private var armedFlagsCounter: UInt32 = 0
    private var armedKeyDownCount: UInt32 = 0
    private var armedMouseScrollCount: UInt32 = 0
    private var armedGen: UInt64 = 0

    private var lastHandledFlagsCounter: UInt32 = 0
    private var lastHandledUptime: TimeInterval = 0
    // A09: Adaptive timer cadence (5ms active when modifier armed/recently active; 60ms/20ms leeway when idle)
    private var lastActivityUptime: TimeInterval = 0
    private var isFastCadence: Bool = false

    private init() {}

    private func updateTimerCadence(fast: Bool) {
        guard let t = timer, isFastCadence != fast else { return }
        isFastCadence = fast
        if fast {
            t.schedule(deadline: .now() + .milliseconds(5), repeating: .milliseconds(5), leeway: .milliseconds(1))
        } else {
            // D08: Keep focused idle poll <= 15ms (2ms leeway) so 35-75ms Shift/Ctrl taps in Electron/VS Code
            // always straddle at least one tick while down (avoiding 60-80ms blind windows).
            t.schedule(deadline: .now() + .milliseconds(15), repeating: .milliseconds(15), leeway: .milliseconds(2))
        }
    }

    func start(for controller: XingYuInputController, gen: UInt64) {
        targetController = controller
        targetGen = gen
        seedCurrentHardwareState()
        lastActivityUptime = ProcessInfo.processInfo.systemUptime
        if timer == nil {
            let t = DispatchSource.makeTimerSource(queue: .main)
            isFastCadence = true
            t.schedule(deadline: .now() + .milliseconds(5), repeating: .milliseconds(5), leeway: .milliseconds(1))
            t.setEventHandler { [weak self] in
                self?.pollTick()
            }
            timer = t
            t.resume()
        } else {
            updateTimerCadence(fast: true)
        }
    }

    func stop() {
        armed = false
        isFastCadence = false
        targetController = nil
        targetGen = 0
        if let t = timer {
            t.cancel()
            timer = nil
        }
    }

    /// F3 + R2-F2: Re-seed hardware state on keyDown/mouse cancel so a sub-tick Shift+Key/Click cannot arm,
    /// while preserving a newer Shift/Ctrl press when delayed Electron keyDown IPC arrives after fast letter->Shift rollover.
    func cancelPendingTap(eventTimestamp: TimeInterval = 0, modifiers: NSEvent.ModifierFlags = []) {
        let watchingCtrl = (AppDelegate.cachedCnEnSwitch == "ctrl")
        let carriesWatched = watchingCtrl ? modifiers.contains(.control) : modifiers.contains(.shift)
        if !carriesWatched && eventTimestamp > 0 {
            let now = ProcessInfo.processInfo.systemUptime
            let keyAge = now - eventTimestamp
            let sinceFlags = CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: .flagsChanged)
            if keyAge > 0 && keyAge > sinceFlags {
                if armed && eventTimestamp >= armedDownUptime {
                    armed = false
                }
                return
            }
        }
        seedCurrentHardwareState()
    }

    /// F4: Called by native IMK `handleFlagsChanged` right before triggering a CN/EN switch so the watcher
    /// and native IMK never double-toggle (including delayed XPC replay after another modifier bumps `fc`).
    func claimNativeSwitch(eventTimestamp: TimeInterval) -> Bool {
        let now = ProcessInfo.processInfo.systemUptime
        let fc = Self.flagsChangedCounter()
        if eventTimestamp > 0 && lastHandledUptime > 0 && eventTimestamp <= lastHandledUptime {
            seedCurrentHardwareState()
            return false
        }
        if fc == lastHandledFlagsCounter && (now - lastHandledUptime) < 0.08 {
            seedCurrentHardwareState()
            return false
        }
        lastHandledFlagsCounter = fc
        lastHandledUptime = eventTimestamp > 0 ? max(now, eventTimestamp) : now
        seedCurrentHardwareState()
        return true
    }

    private func seedCurrentHardwareState() {
        armed = false
        lastObservedFlagsCounter = Self.flagsChangedCounter()
        let cg = CGEventSource.flagsState(.combinedSessionState)
        prevShiftHeld = cg.contains(.maskShift)
        prevCtrlHeld = cg.contains(.maskControl)
        prevCapsHeld = cg.contains(.maskAlphaShift)
    }

    static func flagsChangedCounter() -> UInt32 {
        CGEventSource.counterForEventType(.combinedSessionState, eventType: .flagsChanged)
    }

    static func keyDownCounter() -> UInt32 {
        CGEventSource.counterForEventType(.combinedSessionState, eventType: .keyDown)
    }

    static func mouseAndScrollCounter() -> UInt32 {
        CGEventSource.counterForEventType(.combinedSessionState, eventType: .leftMouseDown)
            &+ CGEventSource.counterForEventType(.combinedSessionState, eventType: .rightMouseDown)
            &+ CGEventSource.counterForEventType(.combinedSessionState, eventType: .otherMouseDown)
            &+ CGEventSource.counterForEventType(.combinedSessionState, eventType: .scrollWheel)
    }

    /// F3 + R2-F4: True if any keyDown/mouse/scroll happened within `window` seconds of now
    /// (blocks arming on sub-tick Shift+Key / Shift+Click / Shift+Scroll before pollTick or XPC delivery).
    static func anyNonModEventWithin(_ window: TimeInterval) -> Bool {
        guard window >= 0 else { return false }
        for evType: CGEventType in [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel] {
            if CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: evType) <= window {
                return true
            }
        }
        return false
    }

    private static func isXingYuCurrentInputSource() -> Bool {
        guard let cur = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
              let ptr = TISGetInputSourceProperty(cur, kTISPropertyInputSourceID) else {
            return false
        }
        let curId = Unmanaged<CFString>.fromOpaque(ptr).takeUnretainedValue() as String
        let bundleId = Bundle.main.bundleIdentifier ?? "com.xingyuime.inputmethod.XingYu"
        return curId == bundleId || curId.hasPrefix(bundleId + ".")
    }

    private func pollTick() {
        let myGen = targetGen
        guard let controller = targetController,
              AppDelegate.activeController === controller,
              AppDelegate.activeActivationGen == myGen else {
            stop()
            return
        }

        if IsSecureEventInputEnabled() {
            seedCurrentHardwareState()
            return
        }

        let fc = Self.flagsChangedCounter()
        // Fast path: 1 C call when no modifier event has happened and nothing is armed; drop to 60ms idle cadence after 500ms quiet.
        if fc == lastObservedFlagsCounter && !armed {
            if isFastCadence && (ProcessInfo.processInfo.systemUptime - lastActivityUptime) > 0.5 {
                updateTimerCadence(fast: false)
            }
            return
        }
        lastObservedFlagsCounter = fc
        lastActivityUptime = ProcessInfo.processInfo.systemUptime
        if !isFastCadence {
            updateTimerCadence(fast: true)
        }

        let cg = CGEventSource.flagsState(.combinedSessionState)
        let raw = cg.rawValue
        let shiftHeld = cg.contains(.maskShift)
        let ctrlHeld = cg.contains(.maskControl)
        let optHeld = cg.contains(.maskAlternate)
        let cmdHeld = cg.contains(.maskCommand)
        let capsHeld = cg.contains(.maskAlphaShift)

        // F6: Update prevCapsHeld BEFORE synchronous IMK IPC and re-verify ownership after IPC.
        let capsChanged = (prevCapsHeld != capsHeld)
        let capsTurnedOn = (!prevCapsHeld && capsHeld)
        prevCapsHeld = capsHeld
        if capsChanged {
            armed = false
        }
        if capsTurnedOn && Self.isXingYuCurrentInputSource() {
            controller.triggerCapsLockOnFromWatcher(expectedGen: myGen)
            guard targetController === controller, targetGen == myGen else { return }
        }

        let mode = AppDelegate.cachedCnEnSwitch
        let watchingCtrl = (mode == "ctrl")
        let watchingShift = (mode == "shift" || mode == "lshift" || mode == "rshift")
        if !watchingCtrl && !watchingShift {
            armed = false
            prevShiftHeld = shiftHeld
            prevCtrlHeld = ctrlHeld
            return
        }

        let targetHeld = watchingCtrl ? ctrlHeld : shiftHeld
        let prevTargetHeld = watchingCtrl ? prevCtrlHeld : prevShiftHeld
        let otherMods = watchingCtrl
            ? (shiftHeld || optHeld || cmdHeld)
            : (ctrlHeld || optHeld || cmdHeld)

        // F1: Rely solely on device-dependent CGEventFlags bits + CGEventSource.keyState (never Carbon shiftKey/controlKey).
        let leftShift = ((raw & 0x0000_0002) != 0) || CGEventSource.keyState(.combinedSessionState, key: 56)
        let rightShift = ((raw & 0x0000_0004) != 0) || CGEventSource.keyState(.combinedSessionState, key: 60)
        let leftCtrl = ((raw & 0x0000_0001) != 0) || CGEventSource.keyState(.combinedSessionState, key: 59)
        let rightCtrl = ((raw & 0x0000_2000) != 0) || CGEventSource.keyState(.combinedSessionState, key: 62)

        let sideAllowed: Bool = {
            if watchingCtrl {
                return !(leftCtrl && rightCtrl)
            }
            if leftShift && rightShift { return false }
            switch mode {
            case "lshift": return leftShift && !rightShift
            case "rshift": return rightShift && !leftShift
            default: return true
            }
        }()

        let now = ProcessInfo.processInfo.systemUptime
        let mouseDownNow = (NSEvent.pressedMouseButtons != 0)

        var shouldFireRelease = false
        if !prevTargetHeld && targetHeld {
            let sinceFlags = CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: .flagsChanged)
            if !otherMods && !mouseDownNow && !capsChanged && sideAllowed && !Self.anyNonModEventWithin(sinceFlags) {
                armed = true
                armedIsCtrl = watchingCtrl
                armedDownUptime = now - min(max(0, sinceFlags), 0.05)
                armedFlagsCounter = fc
                armedKeyDownCount = Self.keyDownCounter()
                armedMouseScrollCount = Self.mouseAndScrollCounter()
                armedGen = myGen
            } else {
                armed = false
            }
        } else if targetHeld && armed {
            if otherMods
                || mouseDownNow
                || capsChanged
                || !sideAllowed
                || armedIsCtrl != watchingCtrl
                || armedGen != myGen
                || fc != armedFlagsCounter
                || Self.keyDownCounter() != armedKeyDownCount
                || Self.mouseAndScrollCounter() != armedMouseScrollCount {
                armed = false
            }
        } else if prevTargetHeld && !targetHeld {
            shouldFireRelease = armed
                && armedIsCtrl == watchingCtrl
                && armedGen == myGen
                && !otherMods
                && !mouseDownNow
                && !capsChanged
                && (now - armedDownUptime) < 0.45
                && Self.keyDownCounter() == armedKeyDownCount
                && Self.mouseAndScrollCounter() == armedMouseScrollCount
                && !(fc == lastHandledFlagsCounter && (now - lastHandledUptime) < 0.08)
            armed = false
        } else if !targetHeld {
            armed = false
        }

        // F6: Commit prevShiftHeld/prevCtrlHeld BEFORE synchronous IMK IPC so re-entrant activateServer state is never clobbered.
        prevShiftHeld = shiftHeld
        prevCtrlHeld = ctrlHeld

        if shouldFireRelease && Self.isXingYuCurrentInputSource() {
            lastHandledFlagsCounter = fc
            lastHandledUptime = now
            controller.triggerModifierTapFromWatcher(isCtrl: watchingCtrl, expectedGen: myGen)
        }
    }
}
