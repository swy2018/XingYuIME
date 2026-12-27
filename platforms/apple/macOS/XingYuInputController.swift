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
    private var shiftDownTime: TimeInterval = 0
    private weak var activeClient: (any IMKTextInput)?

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
        let client = sender as? (any IMKTextInput)
        activeClient = client
        wasComposing = false
        let bundleId = client?.bundleIdentifier() ?? ""
        let res = AppDelegate.sharedEngine.focusApp(bundleId)
        lastSnapshot = res.snapshot
        lastRevision = res.revision
        AppDelegate.candidatePanel.updateSkin(AppDelegate.sharedEngine.resolvedSkin())
        bindPanelCallbacks()
        // B04/B05: Bind async wake strictly to the active controller & guard SecureEventInput!
        AppDelegate.sharedEngine.onAsyncStateUpdate = { [weak self] _ in
            guard let self = self, let client = self.activeClient else { return }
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
        if let client = sender as? (any IMKTextInput) {
            commitComposition(client)
        }
        _ = AppDelegate.sharedEngine.flushUserFreq()
        AppDelegate.sharedEngine.onAsyncStateUpdate = nil
        AppDelegate.candidatePanel.hide()
        activeClient = nil
        wasComposing = false
        super.deactivateServer(sender)
    }

    override func commitComposition(_ sender: Any!) {
        guard let client = (sender as? (any IMKTextInput)) ?? activeClient else { return }
        // B05 + B07A: Never insert stale composition in SecureEventInput or virtual `/ac` accent picker placeholder!
        if !IsSecureEventInputEnabled(),
           let snap = lastSnapshot,
           snap.isComposing,
           !snap.rawInput.isEmpty,
           snap.rawInput != "/ac" {
            client.insertText(snap.rawInput, replacementRange: NSRange(location: NSNotFound, length: 0))
        } else if wasComposing {
            client.setMarkedText(
                "",
                selectionRange: NSRange(location: 0, length: 0),
                replacementRange: NSRange(location: NSNotFound, length: 0)
            )
        }
        AppDelegate.sharedEngine.clearComposition()
        lastSnapshot = nil
        wasComposing = false
        AppDelegate.candidatePanel.hide()
    }

    override func menu() -> NSMenu! {
        let menu = NSMenu(title: "星语输入法")
        let snap = lastSnapshot

        let cnEnTitle = (snap?.isAsciiMode == true) ? "切换为中文输入 (Shift)" : "切换为英文直输 (Shift)"
        menu.addItem(withTitle: cnEnTitle, action: #selector(menuToggleAscii), keyEquivalent: "")

        let twItem = NSMenuItem(title: "台湾繁体模式 (⌃⇧F)", action: #selector(menuToggleTw), keyEquivalent: "")
        twItem.state = (snap?.isTraditional == true) ? .on : .off
        menu.addItem(twItem)

        let jaItem = NSMenuItem(title: "完整日语输入法 (⌃⇧J)", action: #selector(menuToggleJa), keyEquivalent: "")
        jaItem.state = (snap?.isJaMode == true) ? .on : .off
        menu.addItem(jaItem)

        menu.addItem(withTitle: "变音欧洲字母选择器 (⌃⇧')", action: #selector(menuToggleAccent), keyEquivalent: "")
        menu.addItem(.separator())
        menu.addItem(withTitle: "打开星语设置中心…", action: #selector(menuOpenSettings), keyEquivalent: "")
        return menu
    }

    private func clearOnSecureInputIfNeeded() -> Bool {
        guard IsSecureEventInputEnabled() else { return false }
        AppDelegate.sharedEngine.clearComposition()
        if wasComposing, let c = activeClient {
            c.setMarkedText(
                "",
                selectionRange: NSRange(location: 0, length: 0),
                replacementRange: NSRange(location: NSNotFound, length: 0)
            )
        }
        lastSnapshot = nil
        wasComposing = false
        AppDelegate.candidatePanel.hide()
        return true
    }

    @objc private func menuToggleAscii() {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(0)
        if let c = activeClient { applyState(res, to: c) }
    }

    @objc private func menuToggleTw() {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(1)
        if let c = activeClient { applyState(res, to: c) }
    }

    @objc private func menuToggleJa() {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(2)
        if let c = activeClient { applyState(res, to: c) }
    }

    @objc private func menuToggleAccent() {
        guard !clearOnSecureInputIfNeeded() else { return }
        let res = AppDelegate.sharedEngine.toggleMode(4)
        if let c = activeClient { applyState(res, to: c) }
    }

    @objc private func menuOpenSettings() {
        (NSApp.delegate as? AppDelegate)?.openSettingsWindow()
    }

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event = event, let client = sender as? (any IMKTextInput) else {
            return false
        }
        activeClient = client

        // B05: Strict password & secure input bypass (clear active composition + hide panel + zero state leak)
        if IsSecureEventInputEnabled() {
            if wasComposing || lastSnapshot?.isComposing == true {
                AppDelegate.sharedEngine.clearComposition()
                client.setMarkedText(
                    "",
                    selectionRange: NSRange(location: 0, length: 0),
                    replacementRange: NSRange(location: NSNotFound, length: 0)
                )
            }
            lastSnapshot = nil
            wasComposing = false
            AppDelegate.candidatePanel.hide()
            return false
        }

        // B04A: Explicit mouse-click commit when user clicks outside the composition area
        if event.type == .leftMouseDown {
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

        // Never intercept macOS Command (⌘) or Function shortcuts
        if flags.contains(.command) {
            return false
        }

        // Caps Lock -> instant direct English passthrough
        if flags.contains(.capsLock) && !(lastSnapshot?.isComposing ?? false) {
            return false
        }

        guard let (keycode, mask) = translateKeyEvent(event, flags: flags) else {
            return false
        }

        // B09B: Bind Space, digits 1-9, and [ / ] partial-char selection strictly to the snapshot & revision
        // ACTUALLY PRESENTED in CandidatePanel, and NEVER fall back to unversioned processKey on empty/out-of-bounds!
        let renderedSnap = AppDelegate.candidatePanel.presentedSnapshot ?? lastSnapshot
        let renderedRev = (AppDelegate.candidatePanel.presentedSnapshot != nil) ? AppDelegate.candidatePanel.presentedRevision : lastRevision
        if mask == 0, let snap = renderedSnap, snap.isComposing {
            if keycode == 0x20 { // Space -> select rendered highlighted candidate at rendered revision
                if !snap.candidates.isEmpty {
                    let hi = min(max(0, snap.highlightedIndex), snap.candidates.count - 1)
                    let res = AppDelegate.sharedEngine.selectCandidate(index: hi, revision: renderedRev)
                    applyState(res, to: client)
                }
                return true
            }
            if keycode >= 0x31 && keycode <= 0x39 { // Digits 1-9
                let idx = Int(keycode - 0x31)
                if idx < snap.candidates.count {
                    let res = AppDelegate.sharedEngine.selectCandidate(index: idx, revision: renderedRev)
                    applyState(res, to: client)
                }
                // Consume out-of-bounds digit cleanly instead of falling back to unversioned processKey!
                return true
            }
            if (keycode == 0x5B || keycode == 0x5D) && snap.rawInput != "/ac" {
                let sdict = AppDelegate.sharedEngine.settingsDict()
                let inp = sdict["input"] as? [String: Any]
                let hk = sdict["hotkeys"] as? [String: Any]
                let partialBrackets = (inp?["partial_commit_brackets"] as? Bool) ?? true
                let pageBrackets = (hk?["page_brackets"] as? Bool) ?? false
                if partialBrackets && !pageBrackets {
                    if !snap.candidates.isEmpty {
                        let hi = min(max(0, snap.highlightedIndex), snap.candidates.count - 1)
                        let text = snap.candidates[hi].text
                        let chosen = (keycode == 0x5B) ? text.firstGrapheme : text.lastGrapheme
                        if !chosen.isEmpty {
                            client.insertText(chosen, replacementRange: NSRange(location: NSNotFound, length: 0))
                            AppDelegate.sharedEngine.clearComposition()
                            let res = AppDelegate.sharedEngine.snapshot()
                            applyState(res, to: client)
                        }
                    }
                    return true
                }
            }
        }

        let res = AppDelegate.sharedEngine.processKey(keycode: keycode, mask: mask, sensitive: false)
        applyState(res, to: client)
        return res.handled
    }

    private func handleFlagsChanged(_ event: NSEvent, client: any IMKTextInput) -> Bool {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let isShiftKey = event.keyCode == 56 || event.keyCode == 60 // Left/Right Shift
        guard isShiftKey else {
            shiftPressedAlone = false
            return false
        }
        if flags.contains(.shift) && !flags.contains(.command) && !flags.contains(.control) && !flags.contains(.option) {
            shiftPressedAlone = true
            shiftDownTime = event.timestamp
            return false
        }
        if !flags.contains(.shift) && shiftPressedAlone {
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
        if flags.contains(.control) { mask |= (1 << 2) }
        if flags.contains(.option) { mask |= (1 << 3) }

        switch Int(event.keyCode) {
        case kVK_Delete: return (0xFF08, mask)
        case kVK_Return, kVK_ANSI_KeypadEnter: return (0xFF0D, mask)
        case kVK_Escape: return (0xFF1B, mask)
        case kVK_Tab: return (0xFF09, mask)
        case kVK_Space: return (0x20, mask)
        case kVK_LeftArrow: return (0xFF51, mask)
        case kVK_UpArrow: return (0xFF52, mask)
        case kVK_RightArrow: return (0xFF53, mask)
        case kVK_DownArrow: return (0xFF54, mask)
        case kVK_PageUp: return (0xFF55, mask)
        case kVK_PageDown: return (0xFF56, mask)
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
        AppDelegate.candidatePanel.onSelectCandidate = { [weak self] idx, renderedRev in
            guard let self = self, !self.clearOnSecureInputIfNeeded(), let client = self.activeClient else { return }
            // B09B: Pass the exact rendered revision from the panel so async AI shifts cannot commit an unseen word
            let res = AppDelegate.sharedEngine.selectCandidate(index: idx, revision: renderedRev)
            self.applyState(res, to: client)
        }
        AppDelegate.candidatePanel.onCandidateAction = { [weak self] action, snap, renderedRev, idx, cand in
            guard let self = self, !self.clearOnSecureInputIfNeeded(), let client = self.activeClient else { return }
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

    private func applyState(_ res: KeyResult, to client: any IMKTextInput) {
        if let commit = res.commit, !commit.isEmpty {
            client.insertText(commit, replacementRange: NSRange(location: NSNotFound, length: 0))
        }
        guard let snap = res.snapshot else {
            lastSnapshot = nil
            AppDelegate.candidatePanel.hide()
            return
        }
        lastSnapshot = snap
        lastRevision = res.revision

        if snap.isComposing {
            let isPicker = (snap.rawInput == "/ac")
            if !isPicker {
                wasComposing = true
                let marked = NSAttributedString(
                    string: snap.rawInput,
                    attributes: [.underlineStyle: NSUnderlineStyle.single.rawValue]
                )
                client.setMarkedText(
                    marked,
                    selectionRange: NSRange(location: snap.rawInput.utf16.count, length: 0),
                    replacementRange: NSRange(location: NSNotFound, length: 0)
                )
            }
            // B07: IMKTextInput.attributes(forCharacterIndex:lineHeightRectangle:) expects a composition-relative UTF-16 index!
            var lineRect = NSRect.zero
            let relIdx = isPicker ? 0 : min(max(0, snap.cursorPos), snap.rawInput.utf16.count)
            client.attributes(forCharacterIndex: relIdx, lineHeightRectangle: &lineRect)
            if lineRect.origin == .zero && lineRect.size == .zero {
                client.attributes(forCharacterIndex: 0, lineHeightRectangle: &lineRect)
            }
            if lineRect.origin == .zero && lineRect.size == .zero {
                let mouse = NSEvent.mouseLocation
                lineRect = NSRect(x: mouse.x, y: mouse.y - 24, width: 2, height: 20)
            }
            AppDelegate.candidatePanel.show(snapshot: snap, revision: res.revision, caretRect: lineRect)
        } else {
            // B06: Only clear marked text when exiting active composition so idle text selections are NEVER clobbered!
            if wasComposing {
                wasComposing = false
                client.setMarkedText(
                    "",
                    selectionRange: NSRange(location: 0, length: 0),
                    replacementRange: NSRange(location: NSNotFound, length: 0)
                )
            }
            AppDelegate.candidatePanel.hide()
        }
    }
}
