import SwiftUI
import UIKit

/// App Store compliant Universal iPhone + iPad UIInputViewController (P0-01/02/03/08/09).
/// - Runs 100% offline in private sandbox (<20MB RAM) even when `hasFullAccess == false`
/// - Strictly honors `needsInputModeSwitchKey`, `isSecureTextEntry`, and grapheme-safe deletion
/// - B15A/NEW-SYNC01: Mirrors pending offline prefs & consented user_freq into App Group on Full Access / appear / disappear
final class XingYuKeyboardViewController: UIInputViewController {
    private var engine: XingYuEngine!
    private var viewModel: KeyboardViewModel!
    private var hostingController: UIHostingController<XingYuKeyboardView>?
    private var lastDocumentId: UUID?

    override func viewDidLoad() {
        super.viewDidLoad()
        let dataDir = XingYuSharedStorage.extensionPrimaryDirectory()
        engine = XingYuEngine(dataDir: dataDir)
        viewModel = KeyboardViewModel(engine: engine, controller: self)

        engine.onAsyncStateUpdate = { [weak self] _ in
            self?.viewModel.refreshSnapshot()
        }

        let rootView = XingYuKeyboardView(vm: viewModel)
        let hc = UIHostingController(rootView: rootView)
        hc.view.backgroundColor = .clear
        hc.view.translatesAutoresizingMaskIntoConstraints = false
        addChild(hc)
        view.addSubview(hc.view)
        NSLayoutConstraint.activate([
            hc.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            hc.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            hc.view.topAnchor.constraint(equalTo: view.topAnchor),
            hc.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        hc.didMove(toParent: self)
        hostingController = hc
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        // B15A + NEW-SYNC01: Push any offline-saved prefs / consented user_freq to App Group first,
        // then pull Host's latest sanitized settings, host_meta, merged prefs & user_freq!
        _ = engine.flushUserFreq()
        XingYuSharedStorage.mirrorExtensionChangesIfAllowed(from: engine.dataDir, hasFullAccess: hasFullAccess)
        XingYuSharedStorage.syncReadOnlySnapshotFromHost(into: engine.dataDir, force: true)
        _ = engine.reloadSettings()

        let docId = textDocumentProxy.documentIdentifier
        let switched = (lastDocumentId != nil && lastDocumentId != docId)
        lastDocumentId = docId
        syncFromProxy(forceClear: switched)
    }

    override func viewWillDisappear(_ animated: Bool) {
        engine.clearComposition()
        // MEM03 + B15A + NEW-SYNC01: Persist buffered frequency updates & mirror back to App Group cleanly
        _ = engine.flushUserFreq()
        XingYuSharedStorage.mirrorExtensionChangesIfAllowed(from: engine.dataDir, hasFullAccess: hasFullAccess)
        viewModel.refreshSnapshot()
        super.viewWillDisappear(animated)
    }

    override func viewWillLayoutSubviews() {
        super.viewWillLayoutSubviews()
        if viewModel.needsGlobe != needsInputModeSwitchKey {
            viewModel.needsGlobe = needsInputModeSwitchKey
        }
        let compact = (traitCollection.verticalSizeClass == .compact) && (UIDevice.current.userInterfaceIdiom != .pad)
        if viewModel.isCompactLandscape != compact {
            viewModel.isCompactLandscape = compact
        }
    }

    override func traitCollectionDidChange(_ previousTraitCollection: UITraitCollection?) {
        super.traitCollectionDidChange(previousTraitCollection)
        let compact = (traitCollection.verticalSizeClass == .compact) && (UIDevice.current.userInterfaceIdiom != .pad)
        if viewModel.isCompactLandscape != compact {
            viewModel.isCompactLandscape = compact
        }
    }

    override func textDidChange(_ textInput: UITextInput?) {
        super.textDidChange(textInput)
        // B15A: If Full Access was just toggled on, flush & mirror any queued offline prefs/user_freq immediately
        if hasFullAccess {
            _ = engine.flushUserFreq()
            XingYuSharedStorage.mirrorExtensionChangesIfAllowed(from: engine.dataDir, hasFullAccess: true)
        }
        let docId = textDocumentProxy.documentIdentifier
        let switchedDoc = (lastDocumentId != nil && lastDocumentId != docId)
        lastDocumentId = docId
        syncFromProxy(forceClear: switchedDoc)
    }

    private func syncFromProxy(forceClear: Bool) {
        if forceClear {
            engine.clearComposition()
        }
        let isSecure = textDocumentProxy.isSecureTextEntry == true
        engine.setEphemeralMode(isSecure)
        viewModel.syncEnvironment(
            needsGlobe: needsInputModeSwitchKey,
            hasFullAccess: hasFullAccess,
            isSecure: isSecure,
            isPad: UIDevice.current.userInterfaceIdiom == .pad,
            returnKeyType: textDocumentProxy.returnKeyType ?? .default
        )
    }
}

final class KeyboardViewModel: ObservableObject {
    enum PanelMode { case letters, numbers, symbols, emoji }

    let engine: XingYuEngine
    weak var controller: XingYuKeyboardViewController?

    @Published var snapshot: CompositionSnapshot?
    @Published var revision: UInt64 = 0
    @Published var skin: ResolvedSkin = .fallback
    @Published var panelMode: PanelMode = .letters
    @Published var shiftState: Int = 0 // 0=lower, 1=upper, 2=caps
    @Published var needsGlobe: Bool = true
    @Published var hasFullAccess: Bool = false
    @Published var isSecureField: Bool = false
    @Published var isPad: Bool = false
    @Published var isCompactLandscape: Bool = false
    @Published var numbersAsciiSubPage: Bool = false
    @Published var aiEnabled: Bool = false
    @Published var aiAuthKnown: Bool = false
    @Published var aiHostRequiresToken: Bool = false
    @Published var symbolPairCompletion: Bool = false
    @Published var inputModeLabel: String = "全拼"
    @Published var returnLabel: String = "换行"
    @Published var expandedCandidates: Bool = false
    @Published var accentPopupChar: Character? = nil
    @Published var bannerNotice: String? = nil

    private var lastShiftTap: Date = .distantPast

    init(engine: XingYuEngine, controller: XingYuKeyboardViewController) {
        self.engine = engine
        self.controller = controller
        reloadConfig()
        refreshSnapshot()
    }

    func syncEnvironment(
        needsGlobe: Bool,
        hasFullAccess: Bool,
        isSecure: Bool,
        isPad: Bool,
        returnKeyType: UIReturnKeyType
    ) {
        self.needsGlobe = needsGlobe
        self.hasFullAccess = hasFullAccess
        self.isSecureField = isSecure
        self.isPad = isPad
        self.returnLabel = Self.labelForReturnKey(returnKeyType)
        if isSecure {
            engine.clearComposition()
            expandedCandidates = false
        }
        reloadConfig()
        refreshSnapshot()
    }

    func reloadConfig() {
        skin = engine.resolvedSkin()
        let meta = XingYuSharedStorage.readHostMeta(in: engine.dataDir)
        aiAuthKnown = meta.known
        aiHostRequiresToken = meta.aiRequiresToken
        let s = engine.settingsDict()
        if let ai = s["ai"] as? [String: Any] {
            let enabled = (ai["enabled"] as? Bool) ?? false
            let url = (ai["endpoint_url"] as? String) ?? ""
            aiEnabled = enabled && !url.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        } else {
            aiEnabled = false
        }
        if let inp = s["input"] as? [String: Any] {
            symbolPairCompletion = (inp["symbol_pair_completion"] as? Bool) ?? false
            let mode = (inp["input_mode"] as? String) ?? "quanpin"
            let sp = (inp["shuangpin_scheme"] as? String) ?? "xiaohe"
            if mode == "shuangpin" {
                let names: [String: String] = [
                    "xiaohe": "小鹤", "ziranma": "自然码", "sogou": "搜狗双拼", "ms": "微软双拼",
                    "abc": "智能ABC", "ziguang": "紫光", "pyjj": "拼音加加", "gb": "国标",
                ]
                inputModeLabel = names[sp] ?? "双拼"
            } else {
                inputModeLabel = "全拼"
            }
        }
    }

    func refreshSnapshot() {
        let res = engine.snapshot()
        snapshot = res.snapshot
        revision = res.revision
        if let st = res.snapshot?.aiStatus, !st.isEmpty,
           (st.contains("失败") || st.contains("401") || st.contains("403") || st.contains("超时") || st.contains("未") || st.contains("⚠")) {
            bannerNotice = st
        }
        if snapshot?.isComposing != true {
            expandedCandidates = false
        }
    }

    private static let schemeCycle: [(mode: String, sp: String, label: String)] = [
        ("quanpin", "xiaohe", "全拼"),
        ("shuangpin", "xiaohe", "小鹤"),
        ("shuangpin", "ziranma", "自然码"),
        ("shuangpin", "sogou", "搜狗"),
        ("shuangpin", "ms", "微软"),
        ("shuangpin", "abc", "ABC"),
        ("shuangpin", "ziguang", "紫光"),
        ("shuangpin", "pyjj", "加加"),
        ("shuangpin", "gb", "国标"),
    ]

    /// B14: Offline in-keyboard scheme cycling works 100% inside the private sandbox even when Full Access is OFF!
    func cycleInputScheme() {
        var s = engine.settingsDict()
        var inp = (s["input"] as? [String: Any]) ?? [:]
        let curMode = (inp["input_mode"] as? String) ?? "quanpin"
        let curSp = (inp["shuangpin_scheme"] as? String) ?? "xiaohe"
        let idx = Self.schemeCycle.firstIndex {
            $0.mode == curMode && (curMode == "quanpin" || $0.sp == curSp)
        } ?? 0
        let next = Self.schemeCycle[(idx + 1) % Self.schemeCycle.count]
        inp["input_mode"] = next.mode
        inp["shuangpin_scheme"] = next.sp
        s["input"] = inp
        if engine.updateSettingsDict(s) {
            reloadConfig()
            refreshSnapshot()
            bannerNotice = "已切换为：\(next.label)"
        }
    }

    func tapLetter(_ ch: String) {
        accentPopupChar = nil
        bannerNotice = nil
        let outChar = shiftState > 0 ? ch.uppercased() : ch
        if isSecureField || snapshot?.isAsciiMode == true {
            controller?.textDocumentProxy.insertText(outChar)
            if shiftState == 1 { shiftState = 0 }
            return
        }
        guard let scalar = outChar.unicodeScalars.first else { return }
        let mask: Int32 = shiftState > 0 ? 1 : 0
        let res = engine.processKey(keycode: Int32(scalar.value), mask: mask, sensitive: isSecureField)
        if !res.handled && (res.commit ?? "").isEmpty {
            controller?.textDocumentProxy.insertText(outChar)
        } else {
            apply(res)
        }
        if shiftState == 1 { shiftState = 0 }
    }

    func tapShift() {
        let now = Date()
        if shiftState == 1 && now.timeIntervalSince(lastShiftTap) < 0.35 {
            shiftState = 2
        } else if shiftState > 0 {
            shiftState = 0
        } else {
            shiftState = 1
        }
        lastShiftTap = now
    }

    func tapBackspace() {
        if !isSecureField && snapshot?.isComposing == true {
            apply(engine.processKey(keycode: 0xFF08, mask: 0, sensitive: isSecureField))
        } else {
            // B14: Reset smart-punct `last_was_digit` state when deleting characters directly
            engine.clearComposition()
            controller?.textDocumentProxy.deleteBackward()
        }
    }

    // B09A: Bind Space commit strictly to the SwiftUI-captured rendered snapshot & revision!
    // Never fall back to unversioned processKey on empty candidate pages!
    func tapSpace(renderedSnap: CompositionSnapshot?, renderedRev: UInt64) {
        if !isSecureField, let snap = renderedSnap, snap.isComposing {
            if !snap.candidates.isEmpty {
                let hi = min(max(0, snap.highlightedIndex), snap.candidates.count - 1)
                selectCandidate(hi, renderedRevision: renderedRev)
            }
        } else {
            engine.clearComposition()
            controller?.textDocumentProxy.insertText(" ")
        }
    }

    func tapReturn() {
        if !isSecureField && snapshot?.isComposing == true {
            apply(engine.processKey(keycode: 0xFF0D, mask: 0, sensitive: isSecureField))
        } else {
            controller?.textDocumentProxy.insertText("\n")
        }
    }

    /// B14: Route digits (`0`-`9`), scheme keys (`;`, `'`, `-`), punctuation (`.`, `:`, `,`),
    /// and paired brackets (`(`, `[`, `（`, `【`, `《`, `「`, `“`) through `engine.processKey(...)`
    /// so `smart_punct_after_number` and `symbol_pair_completion` actually take effect on iOS!
    func tapEngineAwareKey(_ sym: String) {
        if isSecureField {
            controller?.textDocumentProxy.insertText(sym)
            return
        }
        // Scheme-relevant keys while composing
        if snapshot?.isComposing == true,
           (sym == ";" || sym == "'" || sym == "-"),
           let scalar = sym.unicodeScalars.first {
            let res = engine.processKey(keycode: Int32(scalar.value), mask: 0, sensitive: false)
            if res.handled || !(res.commit ?? "").isEmpty {
                apply(res)
                return
            }
        }
        // Digits 0-9: pass through engine when not composing (tracks last_was_digit for smart_punct_after_number!)
        if sym.count == 1, let first = sym.unicodeScalars.first, first.value >= 0x30 && first.value <= 0x39 {
            flushComposingBeforeDirect()
            let res = engine.processKey(keycode: Int32(first.value), mask: 0, sensitive: false)
            if !res.handled && (res.commit ?? "").isEmpty {
                controller?.textDocumentProxy.insertText(sym)
            } else {
                apply(res)
            }
            return
        }
        // B14: Handle Japanese/TW corner bracket `「` pair completion directly in Chinese mode
        if sym == "「" && snapshot?.isAsciiMode != true {
            flushComposingBeforeDirect()
            commitDirect(symbolPairCompletion ? "「」" : "「")
            return
        }
        // Map full-width Chinese brackets / smart punctuation to engine ASCII triggers so pair completion & smart punct run
        let asciiTrigger: UnicodeScalar? = {
            switch sym {
            case "（", "(": return "("
            case "【", "[": return "["
            case "《", "<": return "<"
            case "“", "\"": return "\""
            case ".", ":", ",", "，", "。", "？", "！", "：", "；", "、":
                switch sym {
                case "，": return ","
                case "。": return "."
                case "？": return "?"
                case "！": return "!"
                case "：": return ":"
                case "；": return ";"
                case "、": return "\\"
                default: return sym.unicodeScalars.first
                }
            default: return nil
            }
        }()
        if let trig = asciiTrigger, snapshot?.isAsciiMode != true {
            flushComposingBeforeDirect()
            let res = engine.processKey(keycode: Int32(trig.value), mask: 0, sensitive: false)
            if !res.handled && (res.commit ?? "").isEmpty {
                controller?.textDocumentProxy.insertText(sym)
            } else {
                apply(res)
            }
            return
        }
        commitDirect(sym)
    }

    private func flushComposingBeforeDirect() {
        var guardCount = 0
        while !isSecureField, let snap = snapshot, snap.isComposing, guardCount < 8 {
            let prevRaw = snap.rawInput
            if !snap.candidates.isEmpty {
                let hi = min(max(0, snap.highlightedIndex), snap.candidates.count - 1)
                selectCandidate(hi, renderedRevision: revision)
            } else {
                apply(engine.processKey(keycode: 0xFF0D, mask: 0, sensitive: false))
            }
            if snapshot?.isComposing == true && snapshot?.rawInput == prevRaw {
                engine.clearComposition()
                refreshSnapshot()
                break
            }
            guardCount += 1
        }
    }

    func tapPunct(_ asciiChar: Character) {
        if isSecureField || snapshot?.isAsciiMode == true {
            controller?.textDocumentProxy.insertText(String(asciiChar))
            return
        }
        flushComposingBeforeDirect()
        if let scalar = asciiChar.unicodeScalars.first {
            let res = engine.processKey(keycode: Int32(scalar.value), mask: 0, sensitive: isSecureField)
            if !res.handled && (res.commit ?? "").isEmpty {
                controller?.textDocumentProxy.insertText(String(asciiChar))
            } else {
                apply(res)
            }
        }
    }

    func commitDirect(_ text: String) {
        flushComposingBeforeDirect()
        // B14: Direct text insertion resets smart-punct `last_was_digit` state
        engine.clearComposition()
        controller?.textDocumentProxy.insertText(text)
    }

    func selectCandidate(_ index: Int, renderedRevision: UInt64? = nil) {
        expandedCandidates = false
        let targetRev = renderedRevision ?? revision
        apply(engine.selectCandidate(index: index, revision: targetRev))
    }

    // B09A: Bind [ / ] partial-char selection strictly to the SwiftUI-captured rendered snapshot & revision!
    func selectPartialBracket(_ bracket: Character, renderedSnap: CompositionSnapshot?, renderedRev: UInt64) {
        guard !isSecureField,
              renderedRev == revision,
              let snap = renderedSnap,
              snap.isComposing,
              !snap.candidates.isEmpty else { return }
        let hi = min(max(0, snap.highlightedIndex), snap.candidates.count - 1)
        commitGrapheme(snap.candidates[hi].text, first: bracket == "[")
    }

    func toggleLanguage() {
        guard !isSecureField else { return }
        apply(engine.shiftTap())
    }

    func toggleMode(_ cmd: UInt32) {
        guard !isSecureField else { return }
        apply(engine.toggleMode(cmd))
    }

    func pageCandidates(next: Bool) {
        apply(engine.processKey(keycode: next ? 0xFF56 : 0xFF55, mask: 0, sensitive: isSecureField))
    }

    func runCandidateAction(_ action: String, renderedSnap: CompositionSnapshot, renderedRev: UInt64, idx: Int, cand: CandidateItem) {
        // B09A/B09C: Reject stale actions after async AI updates & consume core-computed global native rank + neighbors!
        guard renderedRev == revision,
              idx >= 0, idx < renderedSnap.candidates.count,
              renderedSnap.candidates[idx].text == cand.text,
              cand.kind == "native" else { return }
        guard idx < renderedSnap.candidateNativeRanks.count,
              renderedSnap.candidateNativeRanks[idx] > 0 else { return }
        let globalPos = renderedSnap.candidateNativeRanks[idx]
        let neighbor: String
        if action == "up" {
            neighbor = (idx < renderedSnap.candidatePrevWords.count ? renderedSnap.candidatePrevWords[idx] : nil) ?? ""
        } else if action == "down" {
            neighbor = (idx < renderedSnap.candidateNextWords.count ? renderedSnap.candidateNextWords[idx] : nil) ?? ""
        } else {
            neighbor = ""
        }
        apply(engine.candidateAction(
            action: action,
            schemaId: renderedSnap.schemaId,
            code: renderedSnap.rawInput,
            word: cand.text,
            fromPos: globalPos,
            neighbor: neighbor
        ))
        XingYuSharedStorage.mirrorExtensionChangesIfAllowed(from: engine.dataDir, hasFullAccess: hasFullAccess)
    }

    func commitRenderedGrapheme(
        renderedSnap: CompositionSnapshot,
        renderedRev: UInt64,
        idx: Int,
        cand: CandidateItem,
        first: Bool
    ) {
        // B09A: Validate rendered snapshot revision & candidate identity before committing first/last grapheme
        guard !isSecureField,
              renderedRev == revision,
              idx >= 0, idx < renderedSnap.candidates.count,
              renderedSnap.candidates[idx].text == cand.text else { return }
        commitGrapheme(cand.text, first: first)
    }

    func commitGrapheme(_ text: String, first: Bool) {
        let ch = first ? text.firstGrapheme : text.lastGrapheme
        guard !ch.isEmpty else { return }
        engine.clearComposition()
        controller?.textDocumentProxy.insertText(ch)
        refreshSnapshot()
    }

    func triggerAi() {
        guard !isSecureField else { return }
        // B16A + B09A: Require live Host snapshot read + engine reload to SUCCEED before allowing AI;
        // refresh snapshot immediately so candidate revision history stays valid even if AI is blocked!
        let syncedFresh = XingYuSharedStorage.syncReadOnlySnapshotFromHost(into: engine.dataDir, force: true)
        let reloaded = engine.reloadSettings()
        reloadConfig()
        refreshSnapshot()

        guard hasFullAccess else {
            bannerNotice = "AI 混输需在系统键盘设置中开启「允许完全访问」"
            return
        }
        guard syncedFresh && reloaded && aiAuthKnown else {
            bannerNotice = "无法校验宿主最新 AI 授权，请先打开星语主 App 保存一次配置"
            return
        }
        guard aiEnabled else {
            bannerNotice = "AI 混输已关闭或未配置接口地址，请在星语主 App 中开启"
            return
        }
        // B13: Preserve strict credential isolation — never silently fail when Host configured an API Token!
        if aiHostRequiresToken {
            bannerNotice = "安全隔离：键盘扩展不持有宿主 API Token，请改用免鉴权局域网自托管节点或在主 App 清空 Token"
            return
        }
        // B16: Privacy-first — send ONLY active composing pinyin (zero documentContextBeforeInput!)
        let rep = engine.triggerAi(context: "")
        if (rep["ok"] as? Bool) != true {
            bannerNotice = (rep["error"] as? String) ?? "AI 混输触发失败"
        }
        refreshSnapshot()
    }

    func advanceGlobe() {
        controller?.advanceToNextInputMode()
    }

    func dismissKeyboard() {
        controller?.dismissKeyboard()
    }

    private func apply(_ res: KeyResult) {
        if let commit = res.commit, !commit.isEmpty {
            controller?.textDocumentProxy.insertText(commit)
        }
        if let snap = res.snapshot {
            snapshot = snap
            revision = res.revision
            if !snap.isComposing {
                expandedCandidates = false
            }
        }
    }

    private static func labelForReturnKey(_ type: UIReturnKeyType) -> String {
        switch type {
        case .search: return "搜索"
        case .send: return "发送"
        case .go: return "前往"
        case .next: return "下一项"
        case .done: return "完成"
        default: return "换行"
        }
    }
}
