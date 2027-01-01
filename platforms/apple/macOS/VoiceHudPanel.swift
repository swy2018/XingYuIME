import AVFoundation
import AppKit
import Carbon
import InputMethodKit
import SwiftUI

struct VoiceHotkeyConfig: Equatable {
    let baseEnabled: Bool
    let aiMixedEnabled: Bool
    let baseHotkey: String
    let aiHotkey: String
    let triggerMode: String
    let mandarinVariant: String
    let aiModelId: String
}

/// Shared hardware-keyCode mapper & canonicalizer for macOS hotkeys (works reliably even when Option produces accents/dead keys!).
enum MacVoiceHotkeyMapper {
    enum HotkeyScope {
        case global
        case composing
        case idleCn

        static func from(_ raw: String) -> HotkeyScope {
            switch raw {
            case "composing": return .composing
            case "idle_cn": return .idleCn
            default: return .global
            }
        }
    }

    /// R210 + R307 + R410 + R504: Canonicalize & validate modifier symbols/aliases, trailing `+`, F01-F12,
    /// punctuation aliases, OS-reserved combos (`Alt+Tab`, `Alt+F4`), and exact `HotkeyScope` matching Rust `ParsedHotkey::parse_scoped`!
    static func canonicalSpec(_ raw: String, scope: HotkeyScope = .global) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let lowFull = trimmed.lowercased()
        if trimmed.isEmpty || lowFull == "none" || lowFull == "off" || lowFull == "disabled" {
            return nil
        }
        var work = trimmed
        var trailingPlus = false
        if work == "+" {
            trailingPlus = true
            work = ""
        } else if work.hasSuffix("++") {
            trailingPlus = true
            work = String(work.dropLast(2))
        }
        var tokens: [String] = []
        if !work.isEmpty {
            for part in work.split(separator: "+", omittingEmptySubsequences: false) {
                let p = part.trimmingCharacters(in: .whitespaces)
                if p.isEmpty { return nil }
                tokens.append(p)
            }
        }
        if trailingPlus { tokens.append("+") }
        guard !tokens.isEmpty else { return nil }

        var hasCtrl = false, hasAlt = false, hasShift = false
        var keyTok: String? = nil
        for tok in tokens {
            let low = tok.lowercased()
            switch low {
            case "ctrl", "control", "⌃": hasCtrl = true
            case "alt", "option", "opt", "⌥": hasAlt = true
            case "shift", "⇧": hasShift = true
            case "meta", "cmd", "command", "win", "super", "⌘":
                return nil
            default:
                if keyTok != nil { return nil }
                keyTok = low
            }
        }
        guard let rawKey = keyTok, !rawKey.isEmpty else { return nil }
        let canonKey: String
        var isFn = false
        var isAlpha = false
        switch rawKey {
        case "tab": canonKey = "tab"
        case "space": canonKey = "space"
        case "'", "\"", "quote", "apostrophe": canonKey = "'"
        case ";", ":", "semicolon": canonKey = ";"
        case ",", "<", "comma": canonKey = ","
        case ".", ">", "period": canonKey = "."
        case "/", "?", "slash": canonKey = "/"
        case "-", "_", "minus": canonKey = "-"
        case "=", "+", "equal", "plus": canonKey = "="
        case "[", "{", "bracketleft": canonKey = "["
        case "]", "}", "bracketright": canonKey = "]"
        case "\\", "|", "backslash": canonKey = "\\"
        case "`", "~", "backquote", "grave": canonKey = "`"
        default:
            if rawKey.hasPrefix("f") && rawKey.count >= 2 && rawKey.count <= 3,
               rawKey.dropFirst().allSatisfy({ $0.isASCII && $0.isNumber }),
               let fn = Int(rawKey.dropFirst()), (1...12).contains(fn) {
                canonKey = "f\(fn)"
                isFn = true
            } else if rawKey.count == 1, let b = rawKey.utf8.first,
                      (b >= 97 && b <= 122) || (b >= 48 && b <= 57) {
                canonKey = rawKey
                isAlpha = (b >= 97 && b <= 122)
            } else {
                return nil
            }
        }
        // R504: Block OS-reserved combos (`Alt+Tab`, `Alt+F4`) & enforce exact Rust HotkeyScope!
        if hasAlt && !hasCtrl && !hasShift && (canonKey == "tab" || canonKey == "f4") {
            return nil
        }
        let hasCA = hasCtrl || hasAlt
        let allowed: Bool = switch scope {
        case .global: hasCA || isFn
        case .composing: hasCA || isFn || canonKey == "tab"
        case .idleCn: hasCA || isFn || (hasShift && !hasCtrl && !hasAlt && isAlpha)
        }
        guard allowed else { return nil }

        var out: [String] = []
        if hasCtrl { out.append("ctrl") }
        if hasAlt { out.append("alt") }
        if hasShift { out.append("shift") }
        out.append(canonKey)
        return out.joined(separator: "+")
    }

    static func token(forKeyCode keyCode: Int) -> String? {
        switch keyCode {
        case kVK_Tab: return "Tab"
        case kVK_Space: return "Space"
        case kVK_F1: return "F1"; case kVK_F2: return "F2"; case kVK_F3: return "F3"
        case kVK_F4: return "F4"; case kVK_F5: return "F5"; case kVK_F6: return "F6"
        case kVK_F7: return "F7"; case kVK_F8: return "F8"; case kVK_F9: return "F9"
        case kVK_F10: return "F10"; case kVK_F11: return "F11"; case kVK_F12: return "F12"
        case kVK_ANSI_A: return "A"; case kVK_ANSI_B: return "B"; case kVK_ANSI_C: return "C"
        case kVK_ANSI_D: return "D"; case kVK_ANSI_E: return "E"; case kVK_ANSI_F: return "F"
        case kVK_ANSI_G: return "G"; case kVK_ANSI_H: return "H"; case kVK_ANSI_I: return "I"
        case kVK_ANSI_J: return "J"; case kVK_ANSI_K: return "K"; case kVK_ANSI_L: return "L"
        case kVK_ANSI_M: return "M"; case kVK_ANSI_N: return "N"; case kVK_ANSI_O: return "O"
        case kVK_ANSI_P: return "P"; case kVK_ANSI_Q: return "Q"; case kVK_ANSI_R: return "R"
        case kVK_ANSI_S: return "S"; case kVK_ANSI_T: return "T"; case kVK_ANSI_U: return "U"
        case kVK_ANSI_V: return "V"; case kVK_ANSI_W: return "W"; case kVK_ANSI_X: return "X"
        case kVK_ANSI_Y: return "Y"; case kVK_ANSI_Z: return "Z"
        case kVK_ANSI_0: return "0"; case kVK_ANSI_1: return "1"; case kVK_ANSI_2: return "2"
        case kVK_ANSI_3: return "3"; case kVK_ANSI_4: return "4"; case kVK_ANSI_5: return "5"
        case kVK_ANSI_6: return "6"; case kVK_ANSI_7: return "7"; case kVK_ANSI_8: return "8"
        case kVK_ANSI_9: return "9"
        case kVK_ANSI_Quote: return "'"; case kVK_ANSI_Semicolon: return ";"
        case kVK_ANSI_Comma: return ","; case kVK_ANSI_Period: return "."
        case kVK_ANSI_Slash: return "/"; case kVK_ANSI_Minus: return "-"
        case kVK_ANSI_Equal: return "="; case kVK_ANSI_LeftBracket: return "["
        case kVK_ANSI_RightBracket: return "]"; case kVK_ANSI_Backslash: return "\\"
        case kVK_ANSI_Grave: return "`"
        default: return nil
        }
    }
}

final class VoiceDictationCoordinator {
    static let shared = VoiceDictationCoordinator()

    private var inlineState = VoiceInlinePresentation()
    private var pollTimer: Timer?
    private var hideWorkItem: DispatchWorkItem?
    private var isListening = false
    private var isStarting = false
    private var isTranscribing = false
    private var isRequestingPermission = false
    private var isShowingTransientError = false
    private var activeTrack = "base"
    private var preferredTrack = "base"
    private var activeVariant = "auto"
    private var lastPersistedMandarinVariant = "auto"
    private var startedViaKeyCode: UInt16? = nil
    // R208: Independently track held physical key for repeat suppression until key is physically released!
    private var suppressedHoldRepeatKeyCode: UInt16? = nil
    private var startedAtMonotonic: TimeInterval = 0
    // A03 + A09 + N19: Bind exact controller, client, activationGen, voiceSessionGen, captureId, remote flag & AI model!
    private weak var boundController: XingYuInputController?
    private weak var boundClient: AnyObject?
    private var boundActivationGen: UInt64 = 0
    private var voiceSessionGen: UInt64 = 0
    private var activeCaptureId: UInt64 = 0
    private var boundIsRemote: Bool = false
    private var boundAiModelId: String = "ai_qwen3_1_7b_gguf"
    // R411: Snapshot triggerMode at dictation start so mid-session settings reload never flips hold <-> toggle!
    private var boundTriggerMode: String = "toggle"
    private let workQueue = DispatchQueue(label: "com.xingyuime.macos.voice.work", qos: .userInitiated)
    // A03 + V07: Cross-thread lock mirroring latest live session/activation gen + hold keyCode so queued `workQueue`
    // starts abort BEFORE opening the microphone if focus was invalidated OR hold key was already released!
    private let sessionStateLock = NSLock()
    private var latestSessionGenLocked: UInt64 = 0
    private var latestActivationGenLocked: UInt64 = 0
    private var holdKeyCodeLocked: UInt16? = nil

    private func updateLiveSessionMarkers(sessionGen: UInt64, activationGen: UInt64, holdKeyCode: UInt16? = nil) {
        sessionStateLock.lock()
        latestSessionGenLocked = sessionGen
        latestActivationGenLocked = activationGen
        holdKeyCodeLocked = holdKeyCode
        sessionStateLock.unlock()
    }

    private func isQueuedStartStillCurrent(sessionGen: UInt64, activationGen: UInt64, requireHoldDown: Bool = false) -> Bool {
        sessionStateLock.lock()
        let ok = (latestSessionGenLocked == sessionGen && latestActivationGenLocked == activationGen)
        let holdKc = holdKeyCodeLocked
        sessionStateLock.unlock()
        if !ok { return false }
        if requireHoldDown, let kc = holdKc {
            return CGEventSource.keyState(.combinedSessionState, key: CGKeyCode(kc))
        }
        return true
    }

    private func isHoldKeyStillDown() -> Bool {
        guard boundTriggerMode == "hold", let kc = startedViaKeyCode else { return true }
        return CGEventSource.keyState(.combinedSessionState, key: CGKeyCode(kc))
    }

    // B17 + B18 + N08: Immutable config snapshot mutated EXCLUSIVELY on the main thread!
    private var cachedLoaded = false
    private(set) var currentHotkeyConfig = VoiceHotkeyConfig(
        baseEnabled: false,
        aiMixedEnabled: false,
        baseHotkey: "Ctrl+Alt+S",
        aiHotkey: "Ctrl+Alt+V",
        triggerMode: "toggle",
        mandarinVariant: "auto",
        aiModelId: "ai_qwen3_1_7b_gguf"
    )

    var isOverlayVisible: Bool {
        assert(Thread.isMainThread)
        return isListening || isStarting || isTranscribing || isRequestingPermission || isShowingTransientError
    }

    var isShowingErrorCard: Bool {
        assert(Thread.isMainThread)
        return isShowingTransientError && !isListening && !isStarting && !isTranscribing && !isRequestingPermission
    }

    /// R413: Dismiss transient error overlay cleanly before handling a regular typing key so CandidatePanel restores!
    func dismissTransientErrorIfShowing() {
        assert(Thread.isMainThread)
        guard isShowingErrorCard else { return }
        hidePanel()
    }

    /// V18: Covers active sessions AND transient error cards so Esc cleanly dismisses them!
    func isActiveForController(_ ctrl: XingYuInputController) -> Bool {
        assert(Thread.isMainThread)
        guard isOverlayVisible else { return false }
        return boundController === ctrl || boundController == nil
    }

    /// V08 + R208: Swallow key-repeat events for the initiating physical hold key until the physical key is actually released
    /// (even after Esc cancel or clicking ✓ Commit while the user's finger is still on the trigger key)!
    func shouldSwallowRepeatEvent(_ event: NSEvent, controller: XingYuInputController) -> Bool {
        assert(Thread.isMainThread)
        if let supKc = suppressedHoldRepeatKeyCode {
            if !CGEventSource.keyState(.combinedSessionState, key: CGKeyCode(supKc)) {
                suppressedHoldRepeatKeyCode = nil
            } else if event.keyCode == supKc {
                if event.isARepeat {
                    return true
                } else {
                    // Fresh non-repeat press of the same key starts a brand-new physical keystroke
                    suppressedHoldRepeatKeyCode = nil
                }
            }
        }
        guard event.isARepeat,
              (isListening || isStarting || isRequestingPermission),
              (boundController === controller || boundController == nil),
              let kc = startedViaKeyCode else {
            return false
        }
        return event.keyCode == kc
    }

    func ensureCachedVoiceSettingsLoaded() {
        assert(Thread.isMainThread)
        if !cachedLoaded {
            let s = AppDelegate.sharedEngine.settingsDict()
            applyParsedVoiceConfigOnMain(from: s)
        }
    }

    func refreshCachedVoiceSettings() {
        // N08: Parse off-main if called from background queue, then publish immutable struct strictly on Main thread!
        let s = AppDelegate.sharedEngine.settingsDict()
        let next = Self.extractConfig(from: s)
        if Thread.isMainThread {
            publishVoiceConfigOnMain(next)
        } else {
            DispatchQueue.main.async { [weak self] in
                self?.publishVoiceConfigOnMain(next)
            }
        }
    }

    private static func extractConfig(from s: [String: Any]) -> VoiceHotkeyConfig {
        if let v = s["voice"] as? [String: Any] {
            let trig = (v["trigger_mode"] as? String) ?? "toggle"
            let mv = (v["mandarin_variant"] as? String) ?? "auto"
            let mid = ((v["ai_model_id"] as? String) ?? "ai_qwen3_1_7b_gguf").trimmingCharacters(in: .whitespacesAndNewlines)
            return VoiceHotkeyConfig(
                baseEnabled: (v["base_enabled"] as? Bool) ?? false,
                aiMixedEnabled: (v["ai_mixed_enabled"] as? Bool) ?? false,
                baseHotkey: (v["base_hotkey"] as? String) ?? "Ctrl+Alt+S",
                aiHotkey: (v["ai_hotkey"] as? String) ?? "Ctrl+Alt+V",
                triggerMode: (trig == "hold") ? "hold" : "toggle",
                mandarinVariant: (mv == "zh_cn" || mv == "zh_tw") ? mv : "auto",
                aiModelId: mid.isEmpty ? "ai_qwen3_1_7b_gguf" : mid
            )
        }
        return VoiceHotkeyConfig(
            baseEnabled: false,
            aiMixedEnabled: false,
            baseHotkey: "Ctrl+Alt+S",
            aiHotkey: "Ctrl+Alt+V",
            triggerMode: "toggle",
            mandarinVariant: "auto",
            aiModelId: "ai_qwen3_1_7b_gguf"
        )
    }

    private func applyParsedVoiceConfigOnMain(from s: [String: Any]) {
        publishVoiceConfigOnMain(Self.extractConfig(from: s))
    }

    private func publishVoiceConfigOnMain(_ next: VoiceHotkeyConfig) {
        currentHotkeyConfig = next
        // R205: Only reset live HUD variant override on initial load OR when persisted mandarin_variant actually changes!
        if !cachedLoaded || next.mandarinVariant != lastPersistedMandarinVariant {
            activeVariant = next.mandarinVariant
            lastPersistedMandarinVariant = next.mandarinVariant
        }
        cachedLoaded = true
        if preferredTrack == "ai" && !next.aiMixedEnabled && next.baseEnabled {
            preferredTrack = "base"
        } else if preferredTrack == "base" && !next.baseEnabled && next.aiMixedEnabled {
            preferredTrack = "ai"
        } else if !next.baseEnabled && next.aiMixedEnabled {
            preferredTrack = "ai"
        }
        AppDelegate.candidatePanel.updateVoiceCapabilities(
            baseEnabled: next.baseEnabled,
            aiEnabled: next.aiMixedEnabled,
            defaultTrack: preferredTrack
        )
        if (isListening || isStarting || isRequestingPermission) && !isTrackEnabled(activeTrack) {
            cancelActiveDictation()
        }
    }

    private func currentVariantBadge() -> String {
        switch activeVariant {
        case "zh_cn": return "简"
        case "zh_tw": return "臺"
        default: return "自动"
        }
    }

    private func currentHotkeyHint(for track: String) -> String {
        if boundTriggerMode == "hold" && startedViaKeyCode != nil {
            return "松开快捷键上屏 · Esc 取消"
        }
        let raw = (track == "ai" ? currentHotkeyConfig.aiHotkey : currentHotkeyConfig.baseHotkey)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let low = raw.lowercased()
        if low.isEmpty || low == "none" || low == "off" {
            return "点 ✓ 上屏 · Esc 取消"
        }
        return "再按 \(raw) 上屏 · Esc 取消"
    }

    func cyclePreferredTrack(client: (any IMKTextInput)?, controller: XingYuInputController?, activationGen: UInt64) {
        assert(Thread.isMainThread)
        ensureCachedVoiceSettingsLoaded()
        guard currentHotkeyConfig.baseEnabled && currentHotkeyConfig.aiMixedEnabled else { return }
        // V06 + R411: Do not discard/restart hold-to-talk audio without its key binding while holding the hotkey!
        if boundTriggerMode == "hold" && startedViaKeyCode != nil && (isListening || isStarting || isRequestingPermission) {
            return
        }
        let next = (preferredTrack == "ai") ? "base" : "ai"
        preferredTrack = next
        AppDelegate.candidatePanel.updateVoiceCapabilities(
            baseEnabled: currentHotkeyConfig.baseEnabled,
            aiEnabled: currentHotkeyConfig.aiMixedEnabled,
            defaultTrack: next
        )
        if isListening && !isTranscribing && !isStarting {
            let liveClient = boundController?.liveImkClient() ?? client
            let liveCtrl = boundController ?? controller
            let liveGen = (boundActivationGen != 0) ? boundActivationGen : activationGen
            cancelActiveDictation()
            toggle(track: next, client: liveClient, controller: liveCtrl, activationGen: liveGen, triggerKeyCode: nil)
        }
    }

    func cycleVariantOverride() {
        assert(Thread.isMainThread)
        // R209: Disallow variant switching while transcription is already in-flight!
        guard !isTranscribing else { return }
        let next = (activeVariant == "auto") ? "zh_cn" : (activeVariant == "zh_cn" ? "zh_tw" : "auto")
        activeVariant = next
        workQueue.async {
            _ = AppDelegate.sharedEngine.voiceSetVariantOverride(next)
        }
        if isListening || isStarting {
            inlineState.variantBadge = currentVariantBadge()
            presentInlineAtBoundCaret()
        }
    }

    func commitActiveFromInline() {
        assert(Thread.isMainThread)
        guard isListening else { return }
        stopAndCommit(sessionGen: voiceSessionGen, activationGen: boundActivationGen)
    }

    private func isTrackEnabled(_ track: String) -> Bool {
        ensureCachedVoiceSettingsLoaded()
        return (track == "ai") ? currentHotkeyConfig.aiMixedEnabled : currentHotkeyConfig.baseEnabled
    }

    func cancelActiveDictation() {
        let cancelWork = { [weak self] in
            guard let self = self else { return }
            let cid = self.activeCaptureId
            self.voiceSessionGen &+= 1
            self.updateLiveSessionMarkers(sessionGen: self.voiceSessionGen, activationGen: 0, holdKeyCode: nil)
            self.activeCaptureId = 0
            self.boundIsRemote = false
            self.startedViaKeyCode = nil
            self.startedAtMonotonic = 0
            self.isListening = false
            self.isStarting = false
            self.isTranscribing = false
            self.isRequestingPermission = false
            self.isShowingTransientError = false
            self.boundController = nil
            self.boundClient = nil
            self.boundActivationGen = 0
            self.hidePanel()
            // A09 + N20: Cancel ONLY this HUD's capture_id on background queue (never stealing Settings test!)
            if cid != 0 {
                self.workQueue.async {
                    AppDelegate.sharedEngine.voiceCancelCapture(captureId: cid)
                }
            }
        }
        if Thread.isMainThread {
            cancelWork()
        } else {
            DispatchQueue.main.async(execute: cancelWork)
        }
    }

    func cancelForDeactivation(activationGen: UInt64) {
        let checkWork = { [weak self] in
            guard let self = self else { return }
            if (self.isListening || self.isStarting || self.isTranscribing || self.isRequestingPermission)
                && (self.boundActivationGen == 0 || self.boundActivationGen == activationGen) {
                self.cancelActiveDictation()
            }
        }
        if Thread.isMainThread {
            checkWork()
        } else {
            DispatchQueue.main.async(execute: checkWork)
        }
    }

    private func presentInlineAtBoundCaret() {
        let caretRect: NSRect? = {
            if let ctrl = boundController {
                return ctrl.caretRectForVoice(client: ctrl.liveImkClient() ?? (boundClient as? (any IMKTextInput)))
            }
            return nil
        }()
        AppDelegate.candidatePanel.showVoiceInline(inlineState, caretRect: caretRect)
    }

    func hidePanel() {
        pollTimer?.invalidate()
        pollTimer = nil
        hideWorkItem?.cancel()
        hideWorkItem = nil
        isShowingTransientError = false
        AppDelegate.candidatePanel.hideVoiceInline()
    }

    func matchesConfiguredVoiceHotkey(event: NSEvent, spec: String) -> Bool {
        // R403: Share single strict canonical parser with conflict checker (handles ⌃/⌥/⇧, Ctrl++, Ctrl+Quote, F04, rejects Meta)!
        guard let canon = MacVoiceHotkeyMapper.canonicalSpec(spec) else { return false }
        let parts = canon.split(separator: "+").map(String.init)
        guard let keyTok = parts.last, !keyTok.isEmpty else { return false }
        let mods = Set(parts.dropLast())
        let needCtrl = mods.contains("ctrl")
        let needAlt = mods.contains("alt")
        let needShift = mods.contains("shift")

        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if flags.contains(.command) { return false }
        if flags.contains(.control) != needCtrl { return false }
        if flags.contains(.option) != needAlt { return false }
        if flags.contains(.shift) != needShift { return false }

        let isFn = keyTok.hasPrefix("f") && keyTok.count >= 2 && (1...12).contains(Int(keyTok.dropFirst()) ?? 0)
        if isFn {
            if keyTok == "f4" && needAlt && !needCtrl && !needShift { return false }
        } else {
            if keyTok == "tab" && needAlt && !needCtrl && !needShift { return false }
            guard needCtrl || needAlt else { return false }
        }
        guard let eventTok = MacVoiceHotkeyMapper.token(forKeyCode: Int(event.keyCode)) else {
            return false
        }
        return eventTok.lowercased() == keyTok
    }

    private func isStillBoundOwner(controller: XingYuInputController?, activationGen: UInt64) -> Bool {
        guard let ctrl = controller else { return false }
        return AppDelegate.activeController === ctrl
            && AppDelegate.activeActivationGen == activationGen
            && !IsSecureEventInputEnabled()
    }

    /// A03: Run synchronously on Main thread (no async hop that lets deactivateServer slip in before binding!).
    func toggle(
        track: String,
        client: (any IMKTextInput)?,
        controller: XingYuInputController?,
        activationGen: UInt64,
        triggerKeyCode: UInt16? = nil
    ) {
        let perform = { [weak self] in
            guard let self = self else { return }
            if IsSecureEventInputEnabled() {
                self.cancelActiveDictation()
                return
            }
            if self.isTranscribing || self.isStarting || self.isRequestingPermission { return }

            if !self.isListening {
                // B18: Enforce track enable toggle consistently for both hotkey & menu invocation!
                guard self.isTrackEnabled(track) else {
                    let lbl = (track == "ai") ? "AI 多语/方言听写" : "基础单语听写"
                    self.showTransientError("请先在「星语设置 → 语音听写」中开启\(lbl)")
                    return
                }
                guard let c = client, let ctrl = controller,
                      self.isStillBoundOwner(controller: ctrl, activationGen: activationGen) else {
                    return
                }
                // A03 + V07: Bind initial controller + client + activationGen + hold keyCode strictly on start!
                self.voiceSessionGen &+= 1
                self.boundTriggerMode = self.currentHotkeyConfig.triggerMode
                let holdKc = (self.boundTriggerMode == "hold") ? triggerKeyCode : nil
                if let kc = holdKc {
                    self.suppressedHoldRepeatKeyCode = kc
                }
                self.updateLiveSessionMarkers(sessionGen: self.voiceSessionGen, activationGen: activationGen, holdKeyCode: holdKc)
                self.activeCaptureId = 0
                self.boundIsRemote = false
                self.boundAiModelId = self.currentHotkeyConfig.aiModelId
                self.isShowingTransientError = false
                self.boundController = ctrl
                self.boundClient = c as AnyObject
                self.boundActivationGen = activationGen
                self.activeTrack = track
                self.preferredTrack = track
                self.startedViaKeyCode = triggerKeyCode
                self.startedAtMonotonic = ProcessInfo.processInfo.systemUptime
                AppDelegate.candidatePanel.updateVoiceCapabilities(
                    baseEnabled: self.currentHotkeyConfig.baseEnabled,
                    aiEnabled: self.currentHotkeyConfig.aiMixedEnabled,
                    defaultTrack: track
                )
                self.requestMicAndStart(track: track, sessionGen: self.voiceSessionGen, activationGen: activationGen)
            } else {
                // A03: Verify the stop request comes from the SAME active controller + focus session + LIVE IMK client!
                guard let ctrl = self.boundController,
                      ctrl === controller,
                      self.boundActivationGen == activationGen,
                      self.isStillBoundOwner(controller: ctrl, activationGen: activationGen),
                      let liveClient = ctrl.liveImkClient(),
                      let boundObj = self.boundClient,
                      (liveClient as AnyObject) === boundObj else {
                    self.cancelActiveDictation()
                    return
                }
                if let argClient = client, (argClient as AnyObject) !== boundObj {
                    self.cancelActiveDictation()
                    return
                }
                self.stopAndCommit(sessionGen: self.voiceSessionGen, activationGen: self.boundActivationGen)
            }
        }
        if Thread.isMainThread {
            perform()
        } else {
            DispatchQueue.main.async(execute: perform)
        }
    }

    private func requestMicAndStart(track: String, sessionGen: UInt64, activationGen: UInt64) {
        let status = AVCaptureDevice.authorizationStatus(for: .audio)
        if status == .denied || status == .restricted {
            boundController = nil
            boundClient = nil
            boundActivationGen = 0
            showTransientError("请在「系统设置 → 隐私与安全性 → 麦克风」中允许星语输入法访问麦克风")
            return
        }
        if status == .notDetermined {
            isRequestingPermission = true
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                DispatchQueue.main.async {
                    guard let self = self else { return }
                    // N23: Check sessionGen FIRST — stale callback must NEVER mutate newer session flags or bindings!
                    guard self.voiceSessionGen == sessionGen else { return }
                    self.isRequestingPermission = false
                    guard self.boundActivationGen == activationGen,
                          self.isStillBoundOwner(controller: self.boundController, activationGen: activationGen),
                          self.boundClient != nil,
                          self.isTrackEnabled(track),
                          self.isHoldKeyStillDown() else {
                        self.boundController = nil
                        self.boundClient = nil
                        self.boundActivationGen = 0
                        self.startedViaKeyCode = nil
                        return
                    }
                    if granted {
                        self.startCaptureAsync(track: track, sessionGen: sessionGen, activationGen: activationGen)
                    } else {
                        self.boundController = nil
                        self.boundClient = nil
                        self.boundActivationGen = 0
                        self.showTransientError("未授予麦克风权限，无法进行离线语音听写")
                    }
                }
            }
            return
        }
        startCaptureAsync(track: track, sessionGen: sessionGen, activationGen: activationGen)
    }

    /// N20 + A09 + A03: Initialize cpal audio stream OFF main IMK thread and re-verify session ownership on completion!
    private func startCaptureAsync(track: String, sessionGen: UInt64, activationGen: UInt64) {
        guard voiceSessionGen == sessionGen,
              boundActivationGen == activationGen,
              isStillBoundOwner(controller: boundController, activationGen: activationGen),
              boundClient != nil else {
            boundController = nil
            boundClient = nil
            boundActivationGen = 0
            return
        }
        isStarting = true
        isShowingTransientError = false
        hideWorkItem?.cancel()
        inlineState = VoiceInlinePresentation(
            listening: false,
            processing: true,
            isError: false,
            bothTracksEnabled: currentHotkeyConfig.baseEnabled && currentHotkeyConfig.aiMixedEnabled && !(boundTriggerMode == "hold" && startedViaKeyCode != nil),
            track: track,
            trackBadge: (track == "ai") ? "AI·三语混输" : "基础·单语",
            variantBadge: currentVariantBadge(),
            statusText: "正在打开麦克风…",
            subtitleText: "正在准备语音引擎…",
            hotkeyHint: "Esc 取消",
            bars: Array(repeating: 0.16, count: 12),
            durationSec: 0
        )
        presentInlineAtBoundCaret()

        let trackPayload: String = {
            let dict: [String: Any] = [
                "track": track,
                "caller_tag": "hud",
                "owner_epoch": sessionGen,
                "allow_preempt": true,
            ]
            if let data = try? JSONSerialization.data(withJSONObject: dict),
               let s = String(data: data, encoding: .utf8) {
                return s
            }
            return track
        }()

        workQueue.async { [weak self] in
            // A03 + V07: Verify request generation, controller focus, AND hold key state BEFORE opening microphone stream!
            guard let self = self,
                  self.isQueuedStartStillCurrent(sessionGen: sessionGen, activationGen: activationGen, requireHoldDown: true) else {
                DispatchQueue.main.async { [weak self] in
                    guard let self = self, self.voiceSessionGen == sessionGen else { return }
                    self.cancelActiveDictation()
                }
                return
            }
            let res = AppDelegate.sharedEngine.voiceStartCapture(track: trackPayload, activeLangHint: "", isTraditional: -1)
            let ok = (res["ok"] as? Bool) == true
            let hud = res["hud"] as? [String: Any]
            let cid: UInt64 = {
                if let u = hud?["capture_id"] as? UInt64 { return u }
                if let i = hud?["capture_id"] as? Int, i > 0 { return UInt64(i) }
                if let n = hud?["capture_id"] as? NSNumber { return n.uint64Value }
                return 0
            }()
            let isRem = (hud?["is_remote"] as? Bool) == true
            DispatchQueue.main.async { [weak self] in
                guard let self = self else {
                    if ok && cid != 0 {
                        AppDelegate.sharedEngine.voiceCancelCapture(captureId: cid)
                    }
                    return
                }
                guard self.voiceSessionGen == sessionGen else {
                    if ok && cid != 0 {
                        self.workQueue.async {
                            AppDelegate.sharedEngine.voiceCancelCapture(captureId: cid)
                        }
                    }
                    return
                }
                self.isStarting = false
                guard ok else {
                    self.boundController = nil
                    self.boundClient = nil
                    self.boundActivationGen = 0
                    self.startedViaKeyCode = nil
                    let err = (res["error"] as? String) ?? "启动麦克风失败"
                    self.showTransientError(err)
                    return
                }
                // V07: Re-verify hold key is still pressed on Main thread before entering listening state!
                guard self.boundActivationGen == activationGen,
                      let ctrl = self.boundController,
                      self.isStillBoundOwner(controller: ctrl, activationGen: activationGen),
                      let boundObj = self.boundClient,
                      let liveClient = ctrl.liveImkClient(),
                      (liveClient as AnyObject) === boundObj,
                      self.isTrackEnabled(track),
                      self.isHoldKeyStillDown() else {
                    self.boundController = nil
                    self.boundClient = nil
                    self.boundActivationGen = 0
                    self.startedViaKeyCode = nil
                    self.hidePanel()
                    if cid != 0 {
                        self.workQueue.async {
                            AppDelegate.sharedEngine.voiceCancelCapture(captureId: cid)
                        }
                    }
                    return
                }
                self.activeCaptureId = cid
                self.boundIsRemote = isRem
                self.activeTrack = track
                self.isListening = true
                let listenSub: String = {
                    if isRem {
                        return "正在聆听… 完成后将发送至自定义语音 API"
                    }
                    if track == "ai" {
                        if self.boundAiModelId == "ai_sensevoice" {
                            return "正在聆听… SenseVoice 中英日韩粤混输（本地离线）"
                        }
                        return "正在聆听… 中英日混输 + 22 方言自适应"
                    }
                    return "正在聆听… 本地单语极速听写"
                }()
                self.inlineState = VoiceInlinePresentation(
                    listening: true,
                    processing: false,
                    isError: false,
                    bothTracksEnabled: self.currentHotkeyConfig.baseEnabled && self.currentHotkeyConfig.aiMixedEnabled && !(self.boundTriggerMode == "hold" && self.startedViaKeyCode != nil),
                    track: track,
                    trackBadge: (track == "ai") ? "AI·三语混输" : "基础·单语",
                    variantBadge: self.currentVariantBadge(),
                    statusText: listenSub,
                    subtitleText: listenSub,
                    hotkeyHint: self.currentHotkeyHint(for: track),
                    bars: Array(repeating: 0.16, count: 12),
                    durationSec: 0
                )
                self.presentInlineAtBoundCaret()

                self.pollTimer?.invalidate()
                self.pollTimer = Timer.scheduledTimer(withTimeInterval: 0.06, repeats: true) { [weak self] _ in
                    guard let self = self, self.isListening, self.voiceSessionGen == sessionGen else { return }
                    if !self.isStillBoundOwner(controller: self.boundController, activationGen: activationGen) || self.boundClient == nil {
                        self.cancelActiveDictation()
                        return
                    }
                    // Hold-to-talk key release detection when started via global hotkey (R411: uses session-bound triggerMode!)
                    if self.boundTriggerMode == "hold",
                       let kc = self.startedViaKeyCode,
                       (ProcessInfo.processInfo.systemUptime - self.startedAtMonotonic) >= 0.18,
                       !CGEventSource.keyState(.combinedSessionState, key: CGKeyCode(kc)) {
                        self.stopAndCommit(sessionGen: sessionGen, activationGen: activationGen)
                        return
                    }
                    let snap = AppDelegate.sharedEngine.voicePollHud()
                    if let badge = snap["lang_badge"] as? String, !badge.isEmpty {
                        self.inlineState.trackBadge = badge
                    }
                    // V09: Always show live in-session variant selection!
                    self.inlineState.variantBadge = self.currentVariantBadge()
                    if let dur = snap["duration_ms"] as? Double {
                        self.inlineState.durationSec = dur / 1000.0
                    } else if let durI = snap["duration_ms"] as? Int {
                        self.inlineState.durationSec = Double(durI) / 1000.0
                    }
                    if let arr = snap["bars"] as? [Any], arr.count == 12 {
                        self.inlineState.bars = arr.map { item in
                            let v = (item as? Double) ?? Double((item as? Int) ?? 10)
                            return CGFloat(min(1.0, max(0.12, v / 100.0)))
                        }
                    }
                    self.presentInlineAtBoundCaret()
                    // B09: Automatically finish and commit when 60s hard safety cap is hit!
                    if (snap["state"] as? String) == "limit_reached" {
                        self.stopAndCommit(sessionGen: sessionGen, activationGen: activationGen)
                    }
                }
            }
        }
    }

    private func stopAndCommit(sessionGen: UInt64, activationGen: UInt64) {
        // A03: Verify controller + activationGen + LIVE IMK client (no cached fallback!) BEFORE stopping/uploading audio!
        guard self.voiceSessionGen == sessionGen,
              self.boundActivationGen == activationGen,
              let ctrl = self.boundController,
              self.isStillBoundOwner(controller: ctrl, activationGen: activationGen),
              let boundObj = self.boundClient,
              let liveClient = ctrl.liveImkClient(),
              (liveClient as AnyObject) === boundObj else {
            self.cancelActiveDictation()
            return
        }
        let cid = activeCaptureId
        let isRem = boundIsRemote
        startedViaKeyCode = nil
        startedAtMonotonic = 0
        isListening = false
        isTranscribing = true
        pollTimer?.invalidate()
        pollTimer = nil
        inlineState.listening = false
        inlineState.processing = true
        inlineState.isError = false
        inlineState.bothTracksEnabled = false
        // N19 + V05: Reflect actual transcription target (remote Custom API vs local offline)!
        inlineState.statusText = isRem ? "正在上传至自定义语音 API 转写…" : "正在本地离线识别转写…"
        inlineState.subtitleText = isRem ? "正在请求外部自定义语音 API（非离线）" : "100% 本地离线推理 · 零音频上传"
        inlineState.hotkeyHint = "Esc 中止"
        presentInlineAtBoundCaret()

        workQueue.async { [weak self] in
            // A03: Re-verify session & activation generation RIGHT BEFORE calling FFI stop/upload!
            // If focus/session was cancelled while queued behind an earlier task, cancel capture instead of uploading!
            guard let self = self,
                  self.isQueuedStartStillCurrent(sessionGen: sessionGen, activationGen: activationGen) else {
                if cid != 0 {
                    AppDelegate.sharedEngine.voiceCancelCapture(captureId: cid)
                }
                return
            }
            let res = AppDelegate.sharedEngine.voiceStopAndTranscribe(captureId: cid)
            DispatchQueue.main.async { [weak self] in
                guard let self = self else { return }
                // A03 + N09: Discard result if cancelled, deactivated, secure input enabled, or LIVE client moved!
                guard self.voiceSessionGen == sessionGen,
                      self.boundActivationGen == activationGen,
                      let ctrl = self.boundController,
                      self.isStillBoundOwner(controller: ctrl, activationGen: activationGen),
                      let boundObj = self.boundClient,
                      let bound = boundObj as? (any IMKTextInput),
                      let liveClient = ctrl.liveImkClient(),
                      (liveClient as AnyObject) === boundObj else {
                    if self.voiceSessionGen == sessionGen {
                        self.activeCaptureId = 0
                        self.isTranscribing = false
                        self.boundController = nil
                        self.boundClient = nil
                        self.boundActivationGen = 0
                        self.hidePanel()
                    }
                    return
                }
                self.activeCaptureId = 0
                self.isTranscribing = false
                self.boundController = nil
                self.boundClient = nil
                self.boundActivationGen = 0
                let ok = (res["ok"] as? Bool) == true
                let text = (res["text"] as? String) ?? ""
                if ok && !text.isEmpty {
                    self.hidePanel()
                    // N09: Commit through XingYuInputController so active preedit & lastSnapshot are cleanly flushed first!
                    _ = ctrl.commitVoiceText(text, expectedActivationGen: activationGen, expectedClient: bound)
                } else {
                    let err = (res["error"] as? String) ?? "未识别到清晰语音"
                    self.showTransientError(err)
                }
            }
        }
    }

    private func showTransientError(_ msg: String) {
        isListening = false
        isStarting = false
        isShowingTransientError = true
        startedViaKeyCode = nil
        startedAtMonotonic = 0
        pollTimer?.invalidate()
        pollTimer = nil
        inlineState = VoiceInlinePresentation(
            listening: false,
            processing: false,
            isError: true,
            bothTracksEnabled: false,
            track: activeTrack,
            trackBadge: "语音",
            variantBadge: "",
            statusText: msg,
            subtitleText: "请检查语音设置或重试",
            hotkeyHint: "Esc 关闭",
            bars: Array(repeating: 0.16, count: 12),
            durationSec: 0
        )
        presentInlineAtBoundCaret()
        hideWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self] in
            self?.hidePanel()
        }
        hideWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.4, execute: item)
    }
}
