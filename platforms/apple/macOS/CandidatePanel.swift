import AppKit
import SwiftUI

struct PanelPresentation: Equatable {
    let snapshot: CompositionSnapshot
    let revision: UInt64
}

final class CandidatePanelState: ObservableObject {
    // AP-08: Single batched published value avoids multiple SwiftUI invalidations per keystroke.
    @Published var presentation: PanelPresentation? = nil
    // AP-07: Precomputed palette eliminates per-keystroke hex parsing inside SwiftUI body.
    @Published var palette: ResolvedSkinPalette = .fallback
    @Published var hoveredIndex: Int? = nil
    var onHoverLayoutChange: (() -> Void)?
}

/// Non-activating borderless NSPanel rendering all 13 XingYu skins with macOS System Default Font
/// and hover micro-toolbar (Pin / Move Left / Move Right / Delete).
final class CandidatePanelController {
    private let state = CandidatePanelState()
    private let panel: NSPanel
    private let hosting: NSHostingView<CandidatePanelView>
    private var lastCaretRect: NSRect = .zero

    // B09B: Track the exact snapshot & revision currently presented in the panel synchronously on main thread
    private(set) var presentedSnapshot: CompositionSnapshot?
    private(set) var presentedRevision: UInt64 = 0

    // B09B: Callbacks carry the exact rendered (snapshot, revision, candidate) so async AI updates never hit the wrong word!
    var onSelectCandidate: ((Int, UInt64) -> Void)?
    var onCandidateAction: ((String, CompositionSnapshot, UInt64, Int, CandidateItem) -> Void)?

    init() {
        let view = CandidatePanelView(
            state: state,
            onSelect: { _, _ in },
            onAction: { _, _, _, _, _ in }
        )
        hosting = NSHostingView(rootView: view)
        hosting.sizingOptions = [.intrinsicContentSize]
        panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 76),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        // AP-09: Float above pop-up menus and fullscreen overlays.
        panel.level = NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.popUpMenuWindow)) + 1)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.ignoresMouseEvents = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        panel.contentView = hosting
        state.onHoverLayoutChange = { [weak self] in
            self?.refitToLastCaret()
        }
        rebuildRootView()
    }

    private func rebuildRootView() {
        hosting.rootView = CandidatePanelView(
            state: state,
            onSelect: { [weak self] idx, rev in self?.onSelectCandidate?(idx, rev) },
            onAction: { [weak self] act, snap, rev, idx, cand in
                self?.onCandidateAction?(act, snap, rev, idx, cand)
            }
        )
    }

    func updateSkin(_ skin: ResolvedSkin) {
        let newPalette = ResolvedSkinPalette(skin: skin)
        let apply = {
            if self.state.palette != newPalette {
                self.state.palette = newPalette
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

    private func updatePanelFrame(caretRect: NSRect) {
        hosting.layoutSubtreeIfNeeded()
        let fit = hosting.fittingSize
        let size = NSSize(width: max(220, ceil(fit.width)), height: max(68, ceil(fit.height)))

        let visible = Self.nearestScreen(for: caretRect)?.visibleFrame
            ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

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
            // AP-08: display: false avoids synchronous double CoreAnimation flush per keystroke.
            panel.setFrame(targetFrame, display: false)
        }
    }

    private func refitToLastCaret() {
        guard panel.isVisible, presentedSnapshot != nil else { return }
        DispatchQueue.main.async { [weak self] in
            guard let self = self, self.panel.isVisible, self.presentedSnapshot != nil else { return }
            self.updatePanelFrame(caretRect: self.lastCaretRect)
        }
    }

    func show(snapshot: CompositionSnapshot, revision: UInt64, caretRect: NSRect) {
        let apply = {
            let next = PanelPresentation(snapshot: snapshot, revision: revision)
            if self.state.presentation != next {
                self.state.presentation = next
            }
            self.presentedSnapshot = snapshot
            self.presentedRevision = revision
            self.lastCaretRect = caretRect
            if self.state.hoveredIndex != nil {
                self.state.hoveredIndex = nil
            }
            self.updatePanelFrame(caretRect: caretRect)
            if !self.panel.isVisible {
                self.panel.orderFrontRegardless()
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
            if self.state.hoveredIndex != nil {
                self.state.hoveredIndex = nil
            }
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
}

struct CandidatePanelView: View {
    @ObservedObject var state: CandidatePanelState
    let onSelect: (Int, UInt64) -> Void
    let onAction: (String, CompositionSnapshot, UInt64, Int, CandidateItem) -> Void

    var body: some View {
        let pal = state.palette
        let skin = pal.skin
        if let pres = state.presentation, pres.snapshot.isComposing {
            let snap = pres.snapshot
            let renderedRev = pres.revision
            VStack(alignment: .leading, spacing: 6) {
                // Preedit + Mode Badge + AI status
                HStack(spacing: 8) {
                    Text(snap.preedit)
                        .font(.system(size: 13.5, weight: .medium))
                        .foregroundColor(pal.preeditText)
                        .lineLimit(1)

                    if snap.aiLoading {
                        Text(snap.aiStatus.isEmpty ? "✨ AI 思考中..." : snap.aiStatus)
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundColor(pal.accentColor)
                    } else if !snap.aiStatus.isEmpty {
                        Text(snap.aiStatus)
                            .font(.system(size: 11))
                            .foregroundColor(pal.commentColor)
                    }

                    Spacer(minLength: 8)

                    Text(snap.modeBadge)
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(pal.accentColor)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1.5)
                        .background(pal.accentBadgeBg)
                        .cornerRadius(5)
                }

                if skin.dividerVisible {
                    Rectangle()
                        .fill(pal.dividerColor)
                        .frame(height: 1)
                }

                // Candidates row with non-clipping hover pin / move / delete pill
                HStack(spacing: 6) {
                    ForEach(Array(snap.candidates.enumerated()), id: \.offset) { idx, cand in
                        let isHi = idx == snap.highlightedIndex
                        VStack(spacing: 3) {
                            if state.hoveredIndex == idx && cand.kind == "native" {
                                let hasPrev = idx < snap.candidatePrevWords.count && snap.candidatePrevWords[idx] != nil
                                let hasNext = idx < snap.candidateNextWords.count && snap.candidateNextWords[idx] != nil
                                HStack(spacing: 4) {
                                    microBtn("置顶", color: pal.textColor) { onAction("pin", snap, renderedRev, idx, cand) }
                                    if hasPrev {
                                        microBtn("◀", color: pal.textColor) { onAction("up", snap, renderedRev, idx, cand) }
                                    }
                                    if hasNext {
                                        microBtn("▶", color: pal.textColor) { onAction("down", snap, renderedRev, idx, cand) }
                                    }
                                    microBtn("删词", color: .red) { onAction("delete", snap, renderedRev, idx, cand) }
                                }
                                .padding(.horizontal, 5)
                                .padding(.vertical, 2)
                                .background(pal.panelBg)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 6)
                                        .stroke(pal.panelBorder, lineWidth: 1)
                                )
                                .cornerRadius(6)
                            }

                            HStack(spacing: 3) {
                                if isHi && skin.highlightStyle == "bar" {
                                    RoundedRectangle(cornerRadius: 2)
                                        .fill(pal.accentColor)
                                        .frame(width: 3, height: 15)
                                }
                                Text("\(idx + 1).")
                                    .font(.system(size: 13.5, weight: .regular))
                                    .foregroundColor(isHi ? pal.hiliteLabel : pal.labelColor)
                                Text(cand.text)
                                    .font(.system(size: 15.5, weight: isHi ? .medium : .regular))
                                    .foregroundColor(isHi ? pal.hiliteText : pal.textColor)
                                if cand.isPinned {
                                    Text("•")
                                        .font(.system(size: 11, weight: .bold))
                                        .foregroundColor(pal.accentColor)
                                }
                                if !cand.comment.isEmpty {
                                    Text(cand.comment)
                                        .font(.system(size: 11))
                                        .foregroundColor(pal.commentColor)
                                }
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                            .background(isHi ? pal.hiliteBg : Color.clear)
                            .overlay(
                                RoundedRectangle(cornerRadius: skin.highlightRadius)
                                    .stroke(isHi ? pal.hiliteBorder : Color.clear, lineWidth: 1)
                            )
                            .cornerRadius(skin.highlightRadius)
                            .contentShape(Rectangle())
                            .onTapGesture { onSelect(idx, renderedRev) }
                        }
                        .onHover { hovering in
                            let nextHover = hovering ? idx : (state.hoveredIndex == idx ? nil : state.hoveredIndex)
                            if state.hoveredIndex != nextHover {
                                state.hoveredIndex = nextHover
                                state.onHoverLayoutChange?()
                            }
                        }
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .background(panelBackground(pal))
            .overlay(
                RoundedRectangle(cornerRadius: skin.cornerRadius)
                    .stroke(pal.panelBorder, lineWidth: skin.borderWidth)
            )
            .cornerRadius(skin.cornerRadius)
            .padding(6)
        }
    }

    @ViewBuilder
    private func panelBackground(_ pal: ResolvedSkinPalette) -> some View {
        if pal.skin.fillStyle == "linear" {
            LinearGradient(
                colors: [pal.panelBgFill, pal.panelBg2Fill],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        } else {
            pal.panelBgFill
        }
    }

    private func microBtn(_ title: String, color: Color, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 10.5, weight: .medium))
                .foregroundColor(color)
        }
        .buttonStyle(.plain)
    }
}
