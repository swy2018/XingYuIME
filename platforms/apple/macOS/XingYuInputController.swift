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
    private var lastSnapshot: CompositionSnapshot?
    private var lastRevision: UInt64 = 0
    private var wasComposing: Bool = false
    private var shiftPressedAlone: Bool = false
    private var shiftDownKeyCode: UInt16 = 0
    private var shiftDownTime: TimeInterval = 0
    private var activationGen: UInt64 = 0
    private weak var activeClient: (any IMKTextInput)?

    /// AP-11: Prefer IMK's live `self.client()` over a cached weak reference so callbacks remain reliable.
    private func resolvedClient(_ sender: Any? = nil) -> (any IMKTextInput)? {
        if let c = sender as? (any IMKTextInput) { return c }
        if let c = self.client() { return c }
        return activeClient
    }

    /// AP06-R1/R2/R3: Verify that this controller AND exact activation generation still own the shared IMK session.
    private func ownsSharedSession(_ gen: UInt64) -> Bool {
        return AppDelegate.activeController === self && AppDelegate.activeActivationGen == gen
    }

    override init!(server: IMKServer!, delegate: Any!, client inputClient: Any!) {
        super.init(server: server, delegate: delegate, client: inputClient)
    }

    // B04A: Subscribe to keyDown, flagsChanged (solo Shift tap), AND leftMouseDown
    // so clicking outside the marked composition range explicitly commits active composition!
    override func recognizedEvents(_ sender: Any!) -> Int {
        return Int(
            NSEvent.EventTypeMask.keyDown.rawValue
            | NSEvent.EventTypeMask.flagsChanged.rawValue
            | NSEvent.EventTypeMask.leftMouseDown.rawValue
        )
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

    override func activateServer(_ sender: Any!) {
        super.activateServer(sender)
        AppDelegate.activeActivationGen &+= 1
        activationGen = AppDelegate.activeActivationGen
        AppDelegate.activeController = self
        let client = resolvedClient(sender)
        activeClient = client
        wasComposing = false
        shiftPressedAlone = false
        // AP05 + AP06-R3-02: Capture generation and re-verify ownership after synchronous IMK client query!
        let myGen = activationGen
        AppDelegate.sharedEngine.clearComposition()
        AppDelegate.candidatePanel.hide()
        let bundleId = client?.bundleIdentifier() ?? ""
        guard ownsSharedSession(myGen) else { return }
        let res = AppDelegate.sharedEngine.focusApp(bundleId)
        lastSnapshot = res.snapshot
        lastRevision = res.revision
        bindPanelCallbacks()
        // AP-05 + AP06 + B04/B05: Bind async wake strictly to active controller + generation & guard SecureEventInput!
        let boundGen = myGen
        AppDelegate.sharedEngine.onAsyncStateUpdate = { [weak self] _ in
            guard let self = self,
                  AppDelegate.activeController === self,
                  AppDelegate.activeActivationGen == boundGen,
                  let client = self.resolvedClient() else { return }
            if IsSecureEventInputEnabled() {
                AppDelegate.sharedEngine.clearComposition()
                self.lastSnapshot = nil
                self.wasComposing = false
                AppDelegate.candidatePanel.hide()
                return
            }
            let res = AppDelegate.sharedEngine.snapshot()
            self.applyState(res, to: client)
        }
    }

    override func deactivateServer(_ sender: Any!) {
        let myGen = activationGen
        // AP06-R1/R3: Commit client text FIRST (consuming local state beforehand), then re-check ownership
        // AFTER insertText/setMarkedText returns so re-entrant activateServer on self or another controller is NEVER clobbered!
        if let client = resolvedClient(sender) {
            commitCompositionInternal(client, clearSharedEngine: false)
        }
        if ownsSharedSession(myGen) {
            AppDelegate.sharedEngine.onAsyncStateUpdate = nil
            AppDelegate.sharedEngine.clearComposition()
            AppDelegate.candidatePanel.hide()
            AppDelegate.activeController = nil
        }
        if activationGen == myGen {
            shiftPressedAlone = false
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
        lastSnapshot = nil
        wasComposing = false

        if let client = client {
            // B05 + B07A + MAC01: Never insert stale composition in SecureEventInput or virtual `/ac`;
            // when F6-F10 Japanese script conversion is active, commit the converted text instead of rawInput!
            if !IsSecureEventInputEnabled(),
               let snap = snapToCommit,
               snap.isComposing,
               !snap.rawInput.isEmpty,
               snap.rawInput != "/ac" {
                let textToCommit: String = {
                    if let first = snap.candidates.first,
                       first.kind == "ja_convert",
                       !first.text.isEmpty {
                        return first.text
                    }
                    return snap.rawInput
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

    override func menu() -> NSMenu! {
        let menu = NSMenu(title: "星语输入法")
        let snap = AppDelegate.sharedEngine.snapshot().snapshot ?? lastSnapshot

        let cnEnTitle = (snap?.isAsciiMode == true) ? "切换为中文输入 (Shift)" : "切换为英文直输 (Shift)"
        menu.addItem(withTitle: cnEnTitle, action: #selector(menuToggleAscii(_:)), keyEquivalent: "")

        let punctItem = NSMenuItem(title: (snap?.isAsciiPunct == true) ? "切换为中文标点" : "切换为英文半角标点", action: #selector(menuTogglePunct(_:)), keyEquivalent: "")
        menu.addItem(punctItem)

        let shapeItem = NSMenuItem(title: "全角字符模式", action: #selector(menuToggleFullShape(_:)), keyEquivalent: "")
        shapeItem.state = (snap?.isFullShape == true) ? .on : .off
        menu.addItem(shapeItem)

        menu.addItem(.separator())

        let twItem = NSMenuItem(title: "台湾繁体模式 (⌃⇧F)", action: #selector(menuToggleTw(_:)), keyEquivalent: "")
        twItem.state = (snap?.isTraditional == true) ? .on : .off
        menu.addItem(twItem)

        let jaItem = NSMenuItem(title: "完整日语输入法 (⌃⇧J)", action: #selector(menuToggleJa(_:)), keyEquivalent: "")
        jaItem.state = (snap?.isJaMode == true) ? .on : .off
        menu.addItem(jaItem)

        menu.addItem(withTitle: "人名模式 (⌃⇧R)", action: #selector(menuToggleNameMode(_:)), keyEquivalent: "")
        menu.addItem(withTitle: "拆字与五笔画反查 (⇧U)", action: #selector(menuToggleRadicalMode(_:)), keyEquivalent: "")
        menu.addItem(withTitle: "变音欧洲字母选择器 (⌃⇧')", action: #selector(menuToggleAccent(_:)), keyEquivalent: "")
        menu.addItem(.separator())
        menu.addItem(withTitle: "打开星语设置中心…", action: #selector(menuOpenSettings(_:)), keyEquivalent: "")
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

    @objc func menuToggleAscii(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(0)
        lastSnapshot = res.snapshot
        if let c = resolvedClient() { applyState(res, to: c) }
    }

    @objc func menuTogglePunct(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(3)
        lastSnapshot = res.snapshot
        if let c = resolvedClient() { applyState(res, to: c) }
    }

    @objc func menuToggleFullShape(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(5)
        lastSnapshot = res.snapshot
        if let c = resolvedClient() { applyState(res, to: c) }
    }

    @objc func menuToggleTw(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(1)
        lastSnapshot = res.snapshot
        if let c = resolvedClient() { applyState(res, to: c) }
    }

    @objc func menuToggleJa(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(2)
        lastSnapshot = res.snapshot
        if let c = resolvedClient() { applyState(res, to: c) }
    }

    @objc func menuToggleNameMode(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(6)
        lastSnapshot = res.snapshot
        if let c = resolvedClient() { applyState(res, to: c) }
    }

    @objc func menuToggleRadicalMode(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(7)
        lastSnapshot = res.snapshot
        if let c = resolvedClient() { applyState(res, to: c) }
    }

    @objc func menuToggleAccent(_ sender: Any?) {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(4)
        lastSnapshot = res.snapshot
        if let c = resolvedClient() { applyState(res, to: c) }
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

        // B05 + AP06-R2: Strict password & secure input bypass (consume local state before client callback + verify ownership)
        if IsSecureEventInputEnabled() {
            let myGen = activationGen
            let hadComp = wasComposing || lastSnapshot?.isComposing == true
            lastSnapshot = nil
            wasComposing = false
            if hadComp {
                client.setMarkedText(
                    "",
                    selectionRange: NSRange(location: 0, length: 0),
                    replacementRange: NSRange(location: NSNotFound, length: 0)
                )
            }
            if ownsSharedSession(myGen) {
                AppDelegate.sharedEngine.clearComposition()
                AppDelegate.candidatePanel.hide()
            }
            return false
        }

        // B04A + AP-12: Explicit mouse-click commit & clear any pending solo-Shift tap
        if event.type == .leftMouseDown {
            shiftPressedAlone = false
            if wasComposing || lastSnapshot?.isComposing == true {
                commitComposition(client)
            }
            return false
        }

        if event.type == .flagsChanged {
            return handleFlagsChanged(event, client: client)
        }

        guard event.type == .keyDown else {
            return false
        }

        // Any key down cancels a pending solo Shift tap
        shiftPressedAlone = false

        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)

        // AP-12: Commit active composition cleanly before Command (⌘) shortcuts so the candidate panel never orphans
        if flags.contains(.command) {
            if wasComposing || lastSnapshot?.isComposing == true {
                commitComposition(client)
            }
            return false
        }

        // Caps Lock -> instant direct English passthrough when idle
        if flags.contains(.capsLock) && !(lastSnapshot?.isComposing ?? false) {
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
            if keycode == 0x20 { // Space / Shift+Space -> select rendered highlighted candidate at rendered revision
                if !snap.candidates.isEmpty {
                    let hi = min(max(0, snap.highlightedIndex), snap.candidates.count - 1)
                    let res = AppDelegate.sharedEngine.selectCandidate(index: hi, revision: renderedRev)
                    applyState(res, to: client)
                }
                return true
            }
            let isUrlRaw = snap.isRawPassthrough || snap.candidates.first?.kind == "raw_url"
            let isTechDigitCont = keycode >= 0x30 && keycode <= 0x39
                && snap.rawInput.contains(where: { $0.isUppercase })
                && snap.rawInput.utf8.allSatisfy { b in
                    (b >= 48 && b <= 57) || (b >= 65 && b <= 90) || (b >= 97 && b <= 122)
                        || b == 45 || b == 95 || b == 43 || b == 35 || b == 47
                }
                && (keycode == 0x30
                    || Int(keycode - 0x31) >= snap.candidates.count
                    || snap.rawInput.last.map { $0.isNumber || $0 == "-" || $0 == "_" || $0 == "/" } == true
                    || (snap.rawInput.count >= 2 && snap.rawInput.allSatisfy { $0.isUppercase } && snap.candidates.allSatisfy { $0.text.allSatisfy { $0.isASCII } }))
            if keycode >= 0x31 && keycode <= 0x39 && !isUrlRaw && !isTechDigitCont && snap.modeBadge != "V" && !(snap.modeBadge == "拆" && snap.rawInput == "U") { // Digits 1-9 (skip URL/tech-alnum, VMagic & U+digit anti-acronym!)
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

    private func handleFlagsChanged(_ event: NSEvent, client: any IMKTextInput) -> Bool {
        let mode = AppDelegate.cachedCnEnSwitch
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let kc = event.keyCode
        if mode == "ctrl" {
            guard kc == 59 || kc == 62 else {
                shiftPressedAlone = false
                return false
            }
            if flags.contains(.control) && !flags.contains(.command) && !flags.contains(.shift) && !flags.contains(.option) {
                shiftPressedAlone = true
                shiftDownKeyCode = kc
                shiftDownTime = event.timestamp
                return false
            }
            if !flags.contains(.control) && shiftPressedAlone && shiftDownKeyCode == kc {
                shiftPressedAlone = false
                if (event.timestamp - shiftDownTime) < 0.45 {
                    let res = AppDelegate.sharedEngine.toggleMode(0)
                    applyState(res, to: client)
                }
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
            shiftPressedAlone = true
            shiftDownKeyCode = kc
            shiftDownTime = event.timestamp
            return false
        }
        if !flags.contains(.shift) && shiftPressedAlone && shiftDownKeyCode == kc {
            shiftPressedAlone = false
            let elapsed = event.timestamp - shiftDownTime
            if elapsed < 0.45 {
                let res = AppDelegate.sharedEngine.shiftTap()
                applyState(res, to: client)
            }
        }
        return false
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
        case kVK_F2: return (0xFFBF, mask)
        case kVK_F6: return (0xFFC3, mask)
        case kVK_F7: return (0xFFC4, mask)
        case kVK_F8: return (0xFFC5, mask)
        case kVK_F9: return (0xFFC6, mask)
        case kVK_F10: return (0xFFC7, mask)
        default: break
        }

        // Ctrl+Shift+F / J / ' shortcuts use unshifted base character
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
        AppDelegate.candidatePanel.onScrollPage = { [weak self] next in
            guard AppDelegate.cachedPageMouseWheel,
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
        if let commit = res.commit, !commit.isEmpty {
            // AP-06 + AP06-R2 + AP06-R3-01: Clear local composing state BEFORE synchronous insertText so re-entrant
            // deactivateServer/commitComposition cannot double-commit rawInput, then re-verify session ownership!
            if res.snapshot?.isComposing != true {
                wasComposing = false
                lastSnapshot = nil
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

        if snap.isComposing {
            let bundleId = (client.bundleIdentifier() ?? "").lowercased()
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
                let marked = NSAttributedString(
                    string: inlineText,
                    attributes: [.underlineStyle: NSUnderlineStyle.single.rawValue]
                )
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
            // B07 + AP-09 + AP06-R2: Resolve caret rect and re-verify session ownership before showing shared panel!
            let lineRect = resolveCaretRect(for: client, relIdx: relIdx)
            guard ownsSharedSession(myGen) else { return }
            AppDelegate.candidatePanel.show(snapshot: snap, revision: res.revision, caretRect: lineRect)
        } else {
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
