import AppKit
import SwiftUI

/// P0-1: Always accept first-mouse clicks inside `.nonactivatingPanel` so tapping a candidate,
/// the settings gear, or hover pill buttons NEVER drops the first click; also support trackpad/mouse-wheel paging!
final class FirstMouseHostingView<Content: View>: NSHostingView<Content> {
    var onScrollPage: ((Bool) -> Void)?
    private var lastWheelTime: CFTimeInterval = 0

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool {
        true
    }

    override func scrollWheel(with event: NSEvent) {
        guard event.momentumPhase.isEmpty else { return }
        let dy = event.scrollingDeltaY
        let dx = event.scrollingDeltaX
        let delta = abs(dy) >= abs(dx) ? dy : dx
        if abs(delta) < 1.5 { return }
        let now = CACurrentMediaTime()
        if now - lastWheelTime < 0.14 { return }
        lastWheelTime = now
        onScrollPage?(delta < 0)
    }
}

struct PanelPresentation: Equatable {
    let snapshot: CompositionSnapshot
    let revision: UInt64
}

struct HoverActionPayload: Equatable {
    let snapshot: CompositionSnapshot
    let revision: UInt64
    let index: Int
    let candidate: CandidateItem
    let hasPrev: Bool
    let hasNext: Bool
}

private struct PanelMeasuredSizeKey: PreferenceKey {
    static var defaultValue: CGSize = .zero
    static func reduce(value: inout CGSize, nextValue: () -> CGSize) {
        let next = nextValue()
        if next.width > 0 && next.height > 0 {
            value = next
        }
    }
}

private struct CandidateRectsKey: PreferenceKey {
    static var defaultValue: [Int: CGRect] = [:]
    static func reduce(value: inout [Int: CGRect], nextValue: () -> [Int: CGRect]) {
        value.merge(nextValue(), uniquingKeysWith: { _, new in new })
    }
}

final class CandidatePanelState: ObservableObject {
    // AP-08: Single batched published value avoids multiple SwiftUI invalidations per keystroke.
    @Published var presentation: PanelPresentation? = nil
    // AP-07: Precomputed palette eliminates per-keystroke hex parsing inside SwiftUI body.
    @Published var palette: ResolvedSkinPalette = .fallback
    @Published var hoveredIndex: Int? = nil
    @Published var aiEnabled: Bool = false

    var candidateRects: [Int: CGRect] = [:]
    var onMeasuredSize: ((CGSize) -> Void)?
    var onHoverCandidate: ((Int, Bool) -> Void)?
}

final class HoverPillState: ObservableObject {
    @Published var payload: HoverActionPayload? = nil
    @Published var palette: ResolvedSkinPalette = .fallback
    var onPillHoverChanged: ((Bool) -> Void)?
}

/// Non-activating borderless NSPanel rendering all 13 XingYu skins (horizontal & vertical, all 5 highlight styles,
/// full font/spacing/padding/gradient/shadow parity with Windows) and a separate zero-jitter floating hover pill.
final class CandidatePanelController {
    private let state = CandidatePanelState()
    private let hoverState = HoverPillState()
    private let panel: NSPanel
    private let hosting: FirstMouseHostingView<CandidatePanelView>
    private let hoverPanel: NSPanel
    private let hoverHosting: FirstMouseHostingView<HoverActionPillView>
    private var lastCaretRect: NSRect = .zero
    private var lastMeasuredSize: CGSize = .zero
    private var isPointerOnPill: Bool = false
    private var showHoverWork: DispatchWorkItem?
    private var hideHoverWork: DispatchWorkItem?
    private var showSeq: UInt64 = 0

    // B09B: Track the exact snapshot & revision currently presented in the panel synchronously on main thread
    private(set) var presentedSnapshot: CompositionSnapshot?
    private(set) var presentedRevision: UInt64 = 0

    // B09B: Callbacks carry the exact rendered (snapshot, revision, candidate) so async AI updates never hit the wrong word!
    var onSelectCandidate: ((Int, UInt64) -> Void)?
    var onCandidateAction: ((String, CompositionSnapshot, UInt64, Int, CandidateItem) -> Void)?
    var onOpenSettings: (() -> Void)?
    var onScrollPage: ((Bool) -> Void)?

    init() {
        let view = CandidatePanelView(
            state: state,
            onSelect: { _, _ in },
            onOpenSettings: {}
        )
        hosting = FirstMouseHostingView(rootView: view)
        hosting.sizingOptions = [.intrinsicContentSize]
        panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 76),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        // AP-09 + P0-1: Float above pop-up menus/fullscreen overlays and NEVER auto-hide on app deactivate!
        let baseLevel = Int(CGWindowLevelForKey(.popUpMenuWindow)) + 1
        panel.level = NSWindow.Level(rawValue: baseLevel)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = false
        panel.ignoresMouseEvents = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        panel.contentView = hosting

        let pillView = HoverActionPillView(state: hoverState, onAction: { _, _, _, _, _ in })
        hoverHosting = FirstMouseHostingView(rootView: pillView)
        hoverHosting.sizingOptions = [.intrinsicContentSize]
        hoverPanel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 136, height: 28),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        hoverPanel.level = NSWindow.Level(rawValue: baseLevel + 1)
        hoverPanel.isOpaque = false
        hoverPanel.backgroundColor = .clear
        hoverPanel.hasShadow = true
        hoverPanel.hidesOnDeactivate = false
        hoverPanel.ignoresMouseEvents = false
        hoverPanel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        hoverPanel.contentView = hoverHosting

        hosting.onScrollPage = { [weak self] next in
            self?.onScrollPage?(next)
        }
        state.onMeasuredSize = { [weak self] size in
            guard let self = self else { return }
            self.lastMeasuredSize = size
            DispatchQueue.main.async { [weak self] in
                guard let self = self, self.panel.isVisible, self.presentedSnapshot != nil else { return }
                self.updatePanelFrame(caretRect: self.lastCaretRect, measuredSize: size)
            }
        }
        state.onHoverCandidate = { [weak self] idx, hovering in
            self?.handleCandidateHover(index: idx, hovering: hovering)
        }
        hoverState.onPillHoverChanged = { [weak self] inside in
            guard let self = self else { return }
            self.isPointerOnPill = inside
            if inside {
                self.hideHoverWork?.cancel()
                self.hideHoverWork = nil
            } else {
                self.scheduleHoverHide()
            }
        }
        rebuildRootViews()
    }

    private func rebuildRootViews() {
        hosting.rootView = CandidatePanelView(
            state: state,
            onSelect: { [weak self] idx, rev in self?.onSelectCandidate?(idx, rev) },
            onOpenSettings: { [weak self] in self?.onOpenSettings?() }
        )
        hoverHosting.rootView = HoverActionPillView(
            state: hoverState,
            onAction: { [weak self] act, snap, rev, idx, cand in
                self?.hideHoverPillImmediately()
                self?.onCandidateAction?(act, snap, rev, idx, cand)
            }
        )
    }

    func updateAiEnabled(_ enabled: Bool) {
        let apply = {
            if self.state.aiEnabled != enabled {
                self.state.aiEnabled = enabled
            }
        }
        if Thread.isMainThread { apply() } else { DispatchQueue.main.async(execute: apply) }
    }

    func updateSkin(_ skin: ResolvedSkin) {
        let newPalette = ResolvedSkinPalette(skin: skin)
        let apply = {
            if self.state.palette != newPalette {
                self.state.palette = newPalette
            }
            if self.hoverState.palette != newPalette {
                self.hoverState.palette = newPalette
            }
            self.panel.hasShadow = skin.shadowStrength > 0.01
            self.hoverPanel.hasShadow = skin.shadowStrength > 0.01
            if !skin.hoverToolbarEnabled {
                self.hideHoverPillImmediately()
            }
        }
        if Thread.isMainThread {
            apply()
        } else {
            DispatchQueue.main.async(execute: apply)
        }
    }

    private static func nearestScreen(for caretRect: NSRect) -> NSScreen? {
        let screens = NSScreen.screens
        if let exact = screens.first(where: { $0.frame.contains(caretRect.origin) }) {
            return exact
        }
        if let intersecting = screens.first(where: { $0.frame.intersects(caretRect) }) {
            return intersecting
        }
        let pt = caretRect.origin
        return screens.min { a, b in
            let distSq: (NSRect) -> CGFloat = { f in
                let cx = min(max(pt.x, f.minX), f.maxX)
                let cy = min(max(pt.y, f.minY), f.maxY)
                let dx = pt.x - cx
                let dy = pt.y - cy
                return dx * dx + dy * dy
            }
            return distSq(a.frame) < distSq(b.frame)
        } ?? NSScreen.main
    }

    private func updatePanelFrame(caretRect: NSRect, measuredSize: CGSize? = nil) {
        let visible = Self.nearestScreen(for: caretRect)?.visibleFrame
            ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

        let rawSize: CGSize
        if let m = measuredSize, m.width > 1, m.height > 1 {
            rawSize = m
        } else {
            hosting.invalidateIntrinsicContentSize()
            hosting.layoutSubtreeIfNeeded()
            let fit = hosting.fittingSize
            rawSize = (fit.width > 1 && fit.height > 1) ? fit : lastMeasuredSize
        }
        let maxW = max(260, visible.width - 16)
        let size = NSSize(
            width: min(maxW, max(240, ceil(rawSize.width) + 2)),
            height: max(78, ceil(rawSize.height) + 2)
        )

        var originX = caretRect.minX
        var originY = caretRect.minY - size.height - 6
        if originX + size.width > visible.maxX - 8 {
            originX = max(visible.minX + 8, visible.maxX - size.width - 8)
        }
        if originX < visible.minX + 8 {
            originX = visible.minX + 8
        }
        if originY < visible.minY + 8 {
            originY = min(visible.maxY - size.height - 8, caretRect.maxY + 6)
        }
        originY = max(visible.minY + 8, min(originY, visible.maxY - size.height - 8))

        let targetFrame = NSRect(origin: NSPoint(x: originX, y: originY), size: size)
        let cur = panel.frame
        if abs(cur.origin.x - targetFrame.origin.x) > 0.5
            || abs(cur.origin.y - targetFrame.origin.y) > 0.5
            || abs(cur.size.width - targetFrame.size.width) > 0.5
            || abs(cur.size.height - targetFrame.size.height) > 0.5 {
            // PERF: Use display: false so WindowServer/CoreAnimation composites cleanly on vsync instead of stalling IMK keystrokes.
            panel.setFrame(targetFrame, display: false)
            hosting.frame = NSRect(origin: .zero, size: size)
        }
    }

    private func handleCandidateHover(index idx: Int, hovering: Bool) {
        let skin = state.palette.skin
        guard skin.hoverToolbarEnabled else {
            hideHoverPillImmediately()
            return
        }
        if hovering {
            hideHoverWork?.cancel()
            hideHoverWork = nil
            showHoverWork?.cancel()
            showHoverWork = nil
            guard panel.isVisible,
                  let snap = presentedSnapshot,
                  idx >= 0, idx < snap.candidates.count else { return }
            let cand = snap.candidates[idx]
            guard cand.kind == "native" else {
                hideHoverPillImmediately()
                return
            }
            if state.hoveredIndex != idx {
                state.hoveredIndex = idx
            }
            let delaySec = hoverPanel.isVisible ? 0.0 : Double(min(max(skin.hoverDelayMs, 0), 600)) / 1000.0
            let showBlock = DispatchWorkItem { [weak self] in
                guard let self = self,
                      self.panel.isVisible,
                      self.state.hoveredIndex == idx,
                      let liveSnap = self.presentedSnapshot,
                      idx < liveSnap.candidates.count else { return }
                let liveCand = liveSnap.candidates[idx]
                let hasPrev = idx < liveSnap.candidatePrevWords.count && liveSnap.candidatePrevWords[idx] != nil
                let hasNext = idx < liveSnap.candidateNextWords.count && liveSnap.candidateNextWords[idx] != nil
                let payload = HoverActionPayload(
                    snapshot: liveSnap,
                    revision: self.presentedRevision,
                    index: idx,
                    candidate: liveCand,
                    hasPrev: hasPrev,
                    hasNext: hasNext
                )
                if self.hoverState.payload != payload {
                    self.hoverState.payload = payload
                }
                self.positionAndShowHoverPill(forIndex: idx)
            }
            showHoverWork = showBlock
            if delaySec <= 0.005 {
                showBlock.perform()
            } else {
                DispatchQueue.main.asyncAfter(deadline: .now() + delaySec, execute: showBlock)
            }
        } else {
            if state.hoveredIndex == idx {
                showHoverWork?.cancel()
                showHoverWork = nil
                scheduleHoverHide()
            }
        }
    }

    private func positionAndShowHoverPill(forIndex idx: Int) {
        guard panel.isVisible else { return }
        hoverHosting.invalidateIntrinsicContentSize()
        hoverHosting.layoutSubtreeIfNeeded()
        let fit = hoverHosting.fittingSize
        let pillSize = NSSize(width: max(96, ceil(fit.width) + 2), height: max(26, ceil(fit.height) + 2))
        let visible = Self.nearestScreen(for: panel.frame)?.visibleFrame
            ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

        let isVertical = state.palette.skin.orientation == "vertical"
        let pillX: CGFloat
        let pillY: CGFloat
        let centerX: CGFloat
        if isVertical {
            // B11: In vertical orientation, anchor the hover pill beside the hovered row's vertical midpoint!
            let rowMidY: CGFloat
            if let rect = state.candidateRects[idx] {
                rowMidY = panel.frame.maxY - rect.midY
            } else {
                rowMidY = panel.frame.midY
            }
            var xRight = panel.frame.maxX - 4
            if xRight + pillSize.width > visible.maxX - 6 {
                xRight = panel.frame.minX - pillSize.width + 4
            }
            pillX = max(visible.minX + 6, min(xRight, visible.maxX - pillSize.width - 6))
            pillY = max(visible.minY + 6, min(rowMidY - pillSize.height / 2.0, visible.maxY - pillSize.height - 6))
            centerX = pillX + pillSize.width / 2.0
        } else {
            if let rect = state.candidateRects[idx] {
                // P0-1: `rect` is measured in `"panelRoot"` coordinate space (including any min-width centering!).
                let contentOffsetX = max(0, (panel.frame.width - lastMeasuredSize.width) / 2.0)
                centerX = panel.frame.minX + contentOffsetX + rect.midX
            } else {
                centerX = panel.frame.midX
            }
            var xHoriz = centerX - pillSize.width / 2.0
            xHoriz = max(visible.minX + 6, min(xHoriz, visible.maxX - pillSize.width - 6))
            var yHoriz = panel.frame.maxY - 6
            if yHoriz + pillSize.height > visible.maxY - 4 {
                yHoriz = panel.frame.minY - pillSize.height + 6
            }
            pillX = xHoriz
            pillY = yHoriz
        }

        let targetFrame = NSRect(origin: NSPoint(x: pillX, y: pillY), size: pillSize)
        hoverPanel.setFrame(targetFrame, display: true)
        hoverHosting.frame = NSRect(origin: .zero, size: pillSize)
        if !hoverPanel.isVisible {
            hoverPanel.orderFrontRegardless()
        }
        DispatchQueue.main.async { [weak self] in
            guard let self = self, self.hoverPanel.isVisible, self.state.hoveredIndex == idx else { return }
            self.hoverHosting.invalidateIntrinsicContentSize()
            self.hoverHosting.layoutSubtreeIfNeeded()
            let f2 = self.hoverHosting.fittingSize
            let s2 = NSSize(width: max(96, ceil(f2.width) + 2), height: max(26, ceil(f2.height) + 2))
            if abs(self.hoverPanel.frame.width - s2.width) > 1 || abs(self.hoverPanel.frame.height - s2.height) > 1 {
                var x2 = isVertical ? pillX : (centerX - s2.width / 2.0)
                x2 = max(visible.minX + 6, min(x2, visible.maxX - s2.width - 6))
                let frame2 = NSRect(origin: NSPoint(x: x2, y: pillY), size: s2)
                self.hoverPanel.setFrame(frame2, display: true)
                self.hoverHosting.frame = NSRect(origin: .zero, size: s2)
            }
        }
    }

    private func scheduleHoverHide() {
        hideHoverWork?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self = self, !self.isPointerOnPill else { return }
            self.hideHoverPillImmediately()
        }
        hideHoverWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.18, execute: work)
    }

    private func hideHoverPillImmediately() {
        showHoverWork?.cancel()
        showHoverWork = nil
        hideHoverWork?.cancel()
        hideHoverWork = nil
        isPointerOnPill = false
        if state.hoveredIndex != nil {
            state.hoveredIndex = nil
        }
        if hoverState.payload != nil {
            hoverState.payload = nil
        }
        if hoverPanel.isVisible {
            hoverPanel.orderOut(nil)
        }
    }

    func show(snapshot: CompositionSnapshot, revision: UInt64, caretRect: NSRect) {
        let apply = {
            // B09B: Record presented snapshot/revision synchronously so click/hover/selection immediately binds
            // the latest engine state, while coalescing & deferring SwiftUI layout + NSPanel repaint off the
            // synchronous IMK XPC keystroke handler (slashing P95 per-key latency from ~133ms to <10ms!).
            self.hideHoverPillImmediately()
            self.presentedSnapshot = snapshot
            self.presentedRevision = revision
            self.lastCaretRect = caretRect
            self.showSeq &+= 1
            let mySeq = self.showSeq
            let next = PanelPresentation(snapshot: snapshot, revision: revision)
            DispatchQueue.main.async { [weak self] in
                guard let self = self, self.showSeq == mySeq, self.presentedRevision == revision else { return }
                if self.state.presentation != next {
                    self.state.presentation = next
                }
                self.updatePanelFrame(caretRect: self.lastCaretRect)
                if !self.panel.isVisible {
                    self.panel.orderFrontRegardless()
                }
            }
        }
        if Thread.isMainThread {
            apply()
        } else {
            DispatchQueue.main.async(execute: apply)
        }
    }

    func hide() {
        let clear = {
            self.showSeq &+= 1
            self.hideHoverPillImmediately()
            self.presentedSnapshot = nil
            self.presentedRevision = 0
            if self.panel.isVisible {
                self.panel.orderOut(nil)
            }
        }
        if Thread.isMainThread {
            clear()
        } else {
            DispatchQueue.main.async(execute: clear)
        }
    }

    /// Testing helper: exposes active NSPanel frame for automated macOS geometry verification.
    func debugPanelFrame() -> NSRect { panel.frame }
    func debugHoverPanelFrame() -> NSRect { hoverPanel.frame }
    func debugHostingView() -> NSView { hosting }
}

struct CandidatePanelView: View {
    @ObservedObject var state: CandidatePanelState
    let onSelect: (Int, UInt64) -> Void
    let onOpenSettings: () -> Void

    private func swiftFont(size: CGFloat, weight: Font.Weight, family: String) -> Font {
        let f = family.trimmingCharacters(in: .whitespacesAndNewlines)
        if f.isEmpty || f.caseInsensitiveCompare("system") == .orderedSame {
            return .system(size: size, weight: weight)
        }
        return .custom(f, size: size).weight(weight)
    }

    private func resolvedWeight(_ w: Int, highlighted: Bool) -> Font.Weight {
        if highlighted {
            return w >= 600 ? .bold : .semibold
        }
        switch w {
        case ..<350: return .light
        case 350..<475: return .regular
        case 475..<575: return .medium
        case 575..<675: return .semibold
        default: return .bold
        }
    }

    var body: some View {
        let pal = state.palette
        let skin = pal.skin
        // Match Windows DirectWrite visual sizing (pt * 96 / 72 = 1.333x) so macOS candidate bar & preedit
        // render at the exact same comfortable readable scale as Windows (e.g. 13.5pt -> 18pt, 14.5pt -> 19.3pt).
        let baseFontSize = CGFloat(min(max(skin.fontSize * (96.0 / 72.0), 16.0), 32.0))
        let preeditFontSize = max(15.5, baseFontSize - 1.5)
        let labelFontSize = skin.labelSameSize ? baseFontSize : max(14.0, baseFontSize - 2.0)
        let padX = CGFloat(min(max(skin.paddingX + 4.0, 14.0), 28.0))
        let padY = CGFloat(min(max(skin.paddingY + 3.0, 10.0), 24.0))
        let candGap = CGFloat(min(max(skin.candidateSpacing * 0.85, 8.0), 22.0))
        let labelGap = CGFloat(min(max(skin.labelSpacing + 1.0, 2.5), 10.0))
        let isVertical = skin.orientation == "vertical"

        if let pres = state.presentation, pres.snapshot.isComposing {
            let snap = pres.snapshot
            let renderedRev = pres.revision
            VStack(alignment: .leading, spacing: 8) {
                // Preedit + Mode Badge + quick Settings gear
                HStack(spacing: 10) {
                    Text(snap.preedit)
                        .font(swiftFont(size: preeditFontSize, weight: .medium, family: skin.fontFamily))
                        .foregroundColor(pal.preeditText)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: true)

                    if snap.aiLoading {
                        Text(snap.aiStatus.isEmpty ? "AI 思考中..." : snap.aiStatus)
                            .font(.system(size: 13.0, weight: .medium))
                            .foregroundColor(pal.accentColor)
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: true)
                    } else if !snap.aiStatus.isEmpty {
                        Text(snap.aiStatus)
                            .font(.system(size: 12.5))
                            .foregroundColor(pal.commentColor)
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: true)
                    }

                    Spacer(minLength: 14)

                    Text(snap.modeBadge)
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundColor(pal.accentColor)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: true)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 2.5)
                        .background(pal.accentBadgeBg)
                        .cornerRadius(6)

                    Button(action: onOpenSettings) {
                        Image(systemName: "gearshape")
                            .font(.system(size: 14.0, weight: .medium))
                            .foregroundColor(pal.labelColor)
                            .frame(width: 24, height: 24)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help("打开星语设置中心")
                }

                if skin.dividerVisible {
                    Rectangle()
                        .fill(pal.dividerColor)
                        .frame(height: 1)
                }

                // Candidates container (horizontal OR vertical, honoring all ResolvedSkin fields)
                if snap.candidates.isEmpty {
                    Text(state.aiEnabled ? "按 Enter 上屏原文 · Tab 触发 AI" : "按 Enter 上屏原文")
                        .font(.system(size: 13.5))
                        .foregroundColor(pal.commentColor)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: true)
                        .padding(.vertical, 4)
                } else if isVertical {
                    VStack(alignment: .leading, spacing: max(4, candGap * 0.45)) {
                        ForEach(Array(snap.candidates.enumerated()), id: \.offset) { idx, cand in
                            candidateRowItem(
                                idx: idx, cand: cand, snap: snap, renderedRev: renderedRev,
                                pal: pal, skin: skin, baseFontSize: baseFontSize,
                                labelFontSize: labelFontSize, labelGap: labelGap, fullWidth: true
                            )
                        }
                    }
                    .fixedSize(horizontal: true, vertical: true)
                } else {
                    HStack(spacing: candGap) {
                        ForEach(Array(snap.candidates.enumerated()), id: \.offset) { idx, cand in
                            candidateRowItem(
                                idx: idx, cand: cand, snap: snap, renderedRev: renderedRev,
                                pal: pal, skin: skin, baseFontSize: baseFontSize,
                                labelFontSize: labelFontSize, labelGap: labelGap, fullWidth: false
                            )
                        }
                    }
                    .fixedSize(horizontal: true, vertical: true)
                }
            }
            .fixedSize(horizontal: true, vertical: true)
            .padding(.horizontal, padX)
            .padding(.vertical, padY)
            .background(panelBackground(pal))
            .overlay(
                RoundedRectangle(cornerRadius: skin.cornerRadius)
                    .stroke(pal.panelBorder, lineWidth: skin.borderWidth)
            )
            .cornerRadius(skin.cornerRadius)
            .padding(6)
            .coordinateSpace(name: "panelRoot")
            .fixedSize(horizontal: true, vertical: true)
            .background(
                GeometryReader { geo in
                    Color.clear.preference(key: PanelMeasuredSizeKey.self, value: geo.size)
                }
            )
            .onPreferenceChange(PanelMeasuredSizeKey.self) { size in
                if size.width > 1 && size.height > 1 {
                    state.onMeasuredSize?(size)
                }
            }
            .onPreferenceChange(CandidateRectsKey.self) { rects in
                state.candidateRects = rects
            }
        }
    }

    @ViewBuilder
    private func candidateRowItem(
        idx: Int,
        cand: CandidateItem,
        snap: CompositionSnapshot,
        renderedRev: UInt64,
        pal: ResolvedSkinPalette,
        skin: ResolvedSkin,
        baseFontSize: CGFloat,
        labelFontSize: CGFloat,
        labelGap: CGFloat,
        fullWidth: Bool
    ) -> some View {
        let isHi = idx == snap.highlightedIndex
        let isHovered = state.hoveredIndex == idx
        let showComment = !cand.comment.isEmpty
            && (skin.showCommentBadges || snap.chaifenActive || cand.kind == "ai_mixed" || cand.kind == "radical" || cand.kind == "ja_convert")
        let radius: CGFloat = (skin.highlightStyle == "pill") ? 999 : CGFloat(skin.highlightRadius)
        let bgColor: Color = {
            if isHi {
                return (skin.highlightStyle == "outline" || skin.highlightStyle == "underline")
                    ? Color.clear
                    : pal.hiliteBg
            }
            return isHovered ? pal.hiliteBg.opacity(0.45) : Color.clear
        }()
        let borderColor: Color = {
            if !isHi { return Color.clear }
            switch skin.highlightStyle {
            case "outline": return pal.accentColor
            case "underline": return Color.clear
            default: return pal.hiliteBorder
            }
        }()

        HStack(spacing: labelGap) {
            if isHi && skin.highlightStyle == "bar" {
                RoundedRectangle(cornerRadius: 2)
                    .fill(pal.accentColor)
                    .frame(width: 3, height: max(14, baseFontSize))
            }
            Text("\(idx + 1).")
                .font(swiftFont(size: labelFontSize, weight: .regular, family: skin.fontFamily))
                .foregroundColor(isHi ? pal.hiliteLabel : pal.labelColor)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: true)
            Text(cand.text)
                .font(swiftFont(size: baseFontSize, weight: resolvedWeight(skin.fontWeight, highlighted: isHi), family: skin.fontFamily))
                .foregroundColor(isHi ? pal.hiliteText : pal.textColor)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: true)
            if showComment {
                Text(cand.comment)
                    .font(.system(size: max(12.5, baseFontSize - 4.0)))
                    .foregroundColor(pal.commentColor)
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: true)
            }
            if fullWidth {
                Spacer(minLength: 10)
            }
        }
        .fixedSize(horizontal: !fullWidth, vertical: true)
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(bgColor)
        .overlay(
            RoundedRectangle(cornerRadius: radius)
                .stroke(borderColor, lineWidth: skin.highlightStyle == "outline" ? 1.5 : 1)
        )
        .overlay(alignment: .bottom) {
            if isHi && skin.highlightStyle == "underline" {
                Rectangle()
                    .fill(pal.accentColor)
                    .frame(height: 2)
                    .padding(.horizontal, 6)
            }
        }
        .cornerRadius(radius)
        .background(
            GeometryReader { geo in
                Color.clear.preference(
                    key: CandidateRectsKey.self,
                    value: [idx: geo.frame(in: .named("panelRoot"))]
                )
            }
        )
        .contentShape(Rectangle())
        .onTapGesture { onSelect(idx, renderedRev) }
        .onHover { hovering in
            state.onHoverCandidate?(idx, hovering)
        }
    }

    @ViewBuilder
    private func panelBackground(_ pal: ResolvedSkinPalette) -> some View {
        if pal.skin.fillStyle == "linear" {
            let rad = pal.skin.gradientAngle * .pi / 180.0
            let dx = cos(rad) * 0.5
            let dy = sin(rad) * 0.5
            LinearGradient(
                colors: [pal.panelBgFill, pal.panelBg2Fill],
                startPoint: UnitPoint(x: 0.5 - dx, y: 0.5 - dy),
                endPoint: UnitPoint(x: 0.5 + dx, y: 0.5 + dy)
            )
        } else {
            pal.panelBgFill
        }
    }
}

private struct HoverActionPillView: View {
    @ObservedObject var state: HoverPillState
    let onAction: (String, CompositionSnapshot, UInt64, Int, CandidateItem) -> Void

    var body: some View {
        let pal = state.palette
        if let p = state.payload {
            HStack(spacing: 6) {
                microBtn(p.candidate.isPinned ? "取消置顶" : "置顶", color: pal.textColor) {
                    onAction(p.candidate.isPinned ? "clear_word" : "pin", p.snapshot, p.revision, p.index, p.candidate)
                }
                if p.hasPrev {
                    microBtn("◀", color: pal.textColor) {
                        onAction("up", p.snapshot, p.revision, p.index, p.candidate)
                    }
                }
                if p.hasNext {
                    microBtn("▶", color: pal.textColor) {
                        onAction("down", p.snapshot, p.revision, p.index, p.candidate)
                    }
                }
                microBtn("恢复", color: pal.labelColor) {
                    onAction("reset", p.snapshot, p.revision, p.index, p.candidate)
                }
                microBtn("删词", color: .red) {
                    onAction("delete", p.snapshot, p.revision, p.index, p.candidate)
                }
            }
            .fixedSize(horizontal: true, vertical: true)
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(pal.pillBg)
            .overlay(
                RoundedRectangle(cornerRadius: 8)
                    .stroke(pal.pillBorder, lineWidth: 1)
            )
            .cornerRadius(8)
            .padding(2)
            .fixedSize(horizontal: true, vertical: true)
            .onHover { inside in
                state.onPillHoverChanged?(inside)
            }
        }
    }

    private func microBtn(_ title: String, color: Color, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 12.5, weight: .medium))
                .foregroundColor(color)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: true)
        }
        .buttonStyle(.plain)
    }
}
