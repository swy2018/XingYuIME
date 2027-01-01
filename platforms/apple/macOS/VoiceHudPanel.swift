import AVFoundation
import AppKit
import Carbon
import InputMethodKit
import SwiftUI

/// Non-activating AppKit floating Voice Capsule HUD for macOS IMK.
final class VoiceHudState: ObservableObject {
    @Published var badge: String = "语音"
    @Published var message: String = "正在聆听…"
    @Published var listening: Bool = false
    @Published var isError: Bool = false
    @Published var bars: [CGFloat] = Array(repeating: 0.15, count: 12)
    @Published var durationSec: Double = 0.0
}

private struct VoiceHudCapsuleView: View {
    @ObservedObject var state: VoiceHudState

    var body: some View {
        HStack(spacing: 10) {
            Text(state.badge)
                .font(.system(size: 11.5, weight: .semibold))
                .foregroundColor(.white)
                .padding(.horizontal, 9)
                .padding(.vertical, 4)
                .background(state.isError ? Color.red : Color.accentColor)
                .cornerRadius(10)

            if state.listening {
                HStack(alignment: .center, spacing: 3) {
                    ForEach(0..<state.bars.count, id: \.self) { i in
                        Capsule()
                            .fill(Color.accentColor)
                            .frame(width: 3.5, height: max(4, state.bars[i] * 22))
                    }
                }
                .frame(height: 24)
                Text(String(format: "%.1fs · 再按快捷键上屏", state.durationSec))
                    .font(.system(size: 12.5).monospacedDigit())
                    .foregroundColor(.primary)
                    .lineLimit(1)
            } else {
                if !state.isError {
                    ProgressView().controlSize(.small)
                }
                Text(state.message)
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundColor(state.isError ? .red : .primary)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(.regularMaterial)
        .clipShape(Capsule())
        .overlay(
            Capsule().stroke(
                state.isError ? Color.red.opacity(0.6) : Color.accentColor.opacity(0.45),
                lineWidth: 1.5
            )
        )
        .shadow(color: .black.opacity(0.18), radius: 10, x: 0, y: 4)
    }
}

struct VoiceHotkeyConfig: Equatable {
    let baseEnabled: Bool
    let aiMixedEnabled: Bool
    let baseHotkey: String
    let aiHotkey: String
}

final class VoiceDictationCoordinator {
    static let shared = VoiceDictationCoordinator()

    private let hudState = VoiceHudState()
    private var panel: NSPanel?
    private var pollTimer: Timer?
    private var hideWorkItem: DispatchWorkItem?
    private var isListening = false
    private var isStarting = false
    private var isTranscribing = false
    private var isRequestingPermission = false
    private var activeTrack = "base"
    // A03 + A09 + N19: Bind exact controller, client, activationGen, voiceSessionGen, captureId, and remote flag!
    private weak var boundController: XingYuInputController?
    private weak var boundClient: AnyObject?
    private var boundActivationGen: UInt64 = 0
    private var voiceSessionGen: UInt64 = 0
    private var activeCaptureId: UInt64 = 0
    private var boundIsRemote: Bool = false
    private let workQueue = DispatchQueue(label: "com.xingyuime.macos.voice.work", qos: .userInitiated)
    // A03: Cross-thread lock mirroring latest live session/activation gen so queued `workQueue` starts
    // abort BEFORE opening the microphone if focus/session was already invalidated!
    private let sessionStateLock = NSLock()
    private var latestSessionGenLocked: UInt64 = 0
    private var latestActivationGenLocked: UInt64 = 0

    private func updateLiveSessionMarkers(sessionGen: UInt64, activationGen: UInt64) {
        sessionStateLock.lock()
        latestSessionGenLocked = sessionGen
        latestActivationGenLocked = activationGen
        sessionStateLock.unlock()
    }

    private func isQueuedStartStillCurrent(sessionGen: UInt64, activationGen: UInt64) -> Bool {
        sessionStateLock.lock()
        let ok = (latestSessionGenLocked == sessionGen && latestActivationGenLocked == activationGen)
        sessionStateLock.unlock()
        return ok
    }

    // B17 + B18 + N08: Immutable config snapshot mutated EXCLUSIVELY on the main thread!
    private var cachedLoaded = false
    private(set) var currentHotkeyConfig = VoiceHotkeyConfig(
        baseEnabled: false,
        aiMixedEnabled: false,
        baseHotkey: "Ctrl+Alt+S",
        aiHotkey: "Ctrl+Alt+V"
    )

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
            return VoiceHotkeyConfig(
                baseEnabled: (v["base_enabled"] as? Bool) ?? false,
                aiMixedEnabled: (v["ai_mixed_enabled"] as? Bool) ?? false,
                baseHotkey: (v["base_hotkey"] as? String) ?? "Ctrl+Alt+S",
                aiHotkey: (v["ai_hotkey"] as? String) ?? "Ctrl+Alt+V"
            )
        }
        return VoiceHotkeyConfig(
            baseEnabled: false,
            aiMixedEnabled: false,
            baseHotkey: "Ctrl+Alt+S",
            aiHotkey: "Ctrl+Alt+V"
        )
    }

    private func applyParsedVoiceConfigOnMain(from s: [String: Any]) {
        publishVoiceConfigOnMain(Self.extractConfig(from: s))
    }

    private func publishVoiceConfigOnMain(_ next: VoiceHotkeyConfig) {
        currentHotkeyConfig = next
        cachedLoaded = true
        if (isListening || isStarting || isRequestingPermission) && !isTrackEnabled(activeTrack) {
            cancelActiveDictation()
        }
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
            self.updateLiveSessionMarkers(sessionGen: self.voiceSessionGen, activationGen: 0)
            self.activeCaptureId = 0
            self.boundIsRemote = false
            self.isListening = false
            self.isStarting = false
            self.isTranscribing = false
            self.isRequestingPermission = false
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

    private func ensurePanel() -> NSPanel {
        if let p = panel { return p }
        let p = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 340, height: 48),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        p.isFloatingPanel = true
        p.level = .statusBar
        p.backgroundColor = .clear
        p.isOpaque = false
        p.hasShadow = false
        p.ignoresMouseEvents = true
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        p.contentView = NSHostingView(rootView: VoiceHudCapsuleView(state: hudState))
        panel = p
        return p
    }

    private func showPanelCenteredBottom() {
        let p = ensurePanel()
        let screen = NSScreen.main ?? NSScreen.screens.first
        let vf = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1280, height: 800)
        let size = NSSize(width: 356, height: 50)
        let origin = NSPoint(x: vf.midX - size.width / 2, y: vf.minY + 64)
        p.setFrame(NSRect(origin: origin, size: size), display: true)
        p.orderFrontRegardless()
    }

    func hidePanel() {
        pollTimer?.invalidate()
        pollTimer = nil
        hideWorkItem?.cancel()
        hideWorkItem = nil
        panel?.orderOut(nil)
    }

    func matchesConfiguredVoiceHotkey(event: NSEvent, spec: String) -> Bool {
        let trimmed = spec.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if trimmed.isEmpty || trimmed == "none" || trimmed == "off" { return false }
        let tokens = trimmed.split(separator: "+").map { $0.trimmingCharacters(in: .whitespaces) }
        var needCtrl = false, needAlt = false, needShift = false
        var keyTok = ""
        for t in tokens {
            switch t {
            case "ctrl", "control": needCtrl = true
            case "alt", "option", "opt": needAlt = true
            case "shift": needShift = true
            default: keyTok = t
            }
        }
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if flags.contains(.command) { return false }
        if flags.contains(.control) != needCtrl { return false }
        if flags.contains(.option) != needAlt { return false }
        if flags.contains(.shift) != needShift { return false }

        if keyTok.count == 1, let chars = event.charactersIgnoringModifiers?.lowercased(), chars == keyTok {
            return needCtrl || needAlt
        }
        if keyTok.hasPrefix("f"), let fnum = Int(keyTok.dropFirst()), (1...12).contains(fnum) {
            let fnMap: [Int: UInt16] = [
                1: 122, 2: 120, 3: 99, 4: 118, 5: 96, 6: 97,
                7: 98, 8: 100, 9: 101, 10: 109, 11: 103, 12: 111
            ]
            return fnMap[fnum] == event.keyCode
        }
        return false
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
        activationGen: UInt64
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
                // A03: Bind initial controller + client + activationGen strictly on start!
                self.voiceSessionGen &+= 1
                self.updateLiveSessionMarkers(sessionGen: self.voiceSessionGen, activationGen: activationGen)
                self.activeCaptureId = 0
                self.boundIsRemote = false
                self.boundController = ctrl
                self.boundClient = c as AnyObject
                self.boundActivationGen = activationGen
                self.activeTrack = track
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
                          self.isTrackEnabled(track) else {
                        self.boundController = nil
                        self.boundClient = nil
                        self.boundActivationGen = 0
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
        hideWorkItem?.cancel()
        hudState.isError = false
        hudState.listening = false
        hudState.badge = (track == "ai") ? "AI混输" : "基础"
        hudState.message = "正在打开麦克风…"
        showPanelCenteredBottom()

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
            // A03: Verify request generation & controller focus BEFORE opening microphone stream!
            guard let self = self,
                  self.isQueuedStartStillCurrent(sessionGen: sessionGen, activationGen: activationGen) else {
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
                    let err = (res["error"] as? String) ?? "启动麦克风失败"
                    self.showTransientError(err)
                    return
                }
                guard self.boundActivationGen == activationGen,
                      let ctrl = self.boundController,
                      self.isStillBoundOwner(controller: ctrl, activationGen: activationGen),
                      let boundObj = self.boundClient,
                      let liveClient = ctrl.liveImkClient(),
                      (liveClient as AnyObject) === boundObj,
                      self.isTrackEnabled(track) else {
                    self.boundController = nil
                    self.boundClient = nil
                    self.boundActivationGen = 0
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
                self.hudState.isError = false
                self.hudState.listening = true
                self.hudState.badge = (track == "ai") ? "AI混输" : "基础"
                self.hudState.message = "正在聆听…"
                self.hudState.durationSec = 0
                self.showPanelCenteredBottom()

                self.pollTimer?.invalidate()
                self.pollTimer = Timer.scheduledTimer(withTimeInterval: 0.08, repeats: true) { [weak self] _ in
                    guard let self = self, self.isListening, self.voiceSessionGen == sessionGen else { return }
                    if !self.isStillBoundOwner(controller: self.boundController, activationGen: activationGen) || self.boundClient == nil {
                        self.cancelActiveDictation()
                        return
                    }
                    let snap = AppDelegate.sharedEngine.voicePollHud()
                    if let badge = snap["lang_badge"] as? String, !badge.isEmpty {
                        self.hudState.badge = badge
                    }
                    if let dur = snap["duration_ms"] as? Double {
                        self.hudState.durationSec = dur / 1000.0
                    } else if let durI = snap["duration_ms"] as? Int {
                        self.hudState.durationSec = Double(durI) / 1000.0
                    }
                    if let arr = snap["bars"] as? [Any], arr.count == 12 {
                        self.hudState.bars = arr.map { item in
                            let v = (item as? Double) ?? Double((item as? Int) ?? 10)
                            return CGFloat(min(1.0, max(0.12, v / 100.0)))
                        }
                    }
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
        isListening = false
        isTranscribing = true
        pollTimer?.invalidate()
        pollTimer = nil
        hudState.listening = false
        hudState.isError = false
        // N19: Reflect actual transcription target (remote Custom API vs local offline)!
        hudState.message = isRem ? "正在上传至自定义语音 API 转写…" : "正在离线识别转写…"
        showPanelCenteredBottom()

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
        pollTimer?.invalidate()
        pollTimer = nil
        hudState.listening = false
        hudState.isError = true
        hudState.badge = "语音"
        hudState.message = msg
        showPanelCenteredBottom()
        hideWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self] in
            self?.hidePanel()
        }
        hideWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.5, execute: item)
    }
}
