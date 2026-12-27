import AppKit
import SwiftUI

final class CandidatePanelState: ObservableObject {
    @Published var snapshot: CompositionSnapshot?
    @Published var revision: UInt64 = 0
    @Published var skin: ResolvedSkin = .fallback
    @Published var hoveredIndex: Int? = nil
}

/// Non-activating borderless NSPanel rendering all 13 XingYu skins with macOS System Default Font
/// and Sogou-parity hover micro-toolbar (Pin / Move Left / Move Right / Delete).
final class CandidatePanelController {
    private let state = CandidatePanelState()
    private let panel: NSPanel
    private let hosting: NSHostingView<CandidatePanelView>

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
        panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 76),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        panel.level = .popUpMenu
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.ignoresMouseEvents = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        panel.contentView = hosting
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
        DispatchQueue.main.async {
            self.state.skin = skin
        }
    }

    func show(snapshot: CompositionSnapshot, revision: UInt64, caretRect: NSRect) {
        let apply = {
            self.rebuildRootView()
            self.state.snapshot = snapshot
            self.state.revision = revision
            self.presentedSnapshot = snapshot
            self.presentedRevision = revision
            self.state.hoveredIndex = nil
            self.hosting.layoutSubtreeIfNeeded()
            let fit = self.hosting.fittingSize
            let size = NSSize(width: max(220, fit.width), height: max(68, fit.height))

            // Multi-monitor safe positioning right below the active text caret
            let screen = NSScreen.screens.first(where: { $0.frame.contains(caretRect.origin) })
                ?? NSScreen.main
            let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

            var originX = caretRect.minX
            var originY = caretRect.minY - size.height - 6
            if originX + size.width > visible.maxX - 8 {
                originX = max(visible.minX + 8, visible.maxX - size.width - 8)
            }
            if originX < visible.minX + 8 {
                originX = visible.minX + 8
            }
            if originY < visible.minY + 8 {
                // Flip above caret when near bottom of screen
                originY = min(visible.maxY - size.height - 8, caretRect.maxY + 6)
            }

            self.panel.setFrame(NSRect(origin: NSPoint(x: originX, y: originY), size: size), display: true)
            self.panel.orderFrontRegardless()
        }
        if Thread.isMainThread {
            apply()
        } else {
            DispatchQueue.main.async(execute: apply)
        }
    }

    func hide() {
        let clear = {
            self.state.hoveredIndex = nil
            self.presentedSnapshot = nil
            self.presentedRevision = 0
            self.panel.orderOut(nil)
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
        let skin = state.skin
        let renderedRev = state.revision
        if let snap = state.snapshot, snap.isComposing {
            VStack(alignment: .leading, spacing: 6) {
                // Preedit + Mode Badge + AI status
                HStack(spacing: 8) {
                    Text(snap.preedit)
                        .font(.system(size: 13.5, weight: .medium))
                        .foregroundColor(HexColor.swiftUI(skin.preeditText))
                        .lineLimit(1)

                    if snap.aiLoading {
                        Text(snap.aiStatus.isEmpty ? "✨ AI 思考中..." : snap.aiStatus)
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundColor(HexColor.swiftUI(skin.accentColor))
                    } else if !snap.aiStatus.isEmpty {
                        Text(snap.aiStatus)
                            .font(.system(size: 11))
                            .foregroundColor(HexColor.swiftUI(skin.commentColor))
                    }

                    Spacer(minLength: 8)

                    Text(snap.modeBadge)
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(HexColor.swiftUI(skin.accentColor))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 1.5)
                        .background(HexColor.swiftUI(skin.accentColor, opacityMultiplier: 0.14))
                        .cornerRadius(5)
                }

                if skin.dividerVisible {
                    Rectangle()
                        .fill(HexColor.swiftUI(skin.dividerColor))
                        .frame(height: 1)
                }

                // Candidates row with hover pin / move / delete pill
                HStack(spacing: 6) {
                    ForEach(Array(snap.candidates.enumerated()), id: \.offset) { idx, cand in
                        let isHi = idx == snap.highlightedIndex
                        VStack(spacing: 3) {
                            if state.hoveredIndex == idx && cand.kind == "native" {
                                let hasPrev = idx < snap.candidatePrevWords.count && snap.candidatePrevWords[idx] != nil
                                let hasNext = idx < snap.candidateNextWords.count && snap.candidateNextWords[idx] != nil
                                HStack(spacing: 4) {
                                    microBtn("置顶") { onAction("pin", snap, renderedRev, idx, cand) }
                                    if hasPrev {
                                        microBtn("◀") { onAction("up", snap, renderedRev, idx, cand) }
                                    }
                                    if hasNext {
                                        microBtn("▶") { onAction("down", snap, renderedRev, idx, cand) }
                                    }
                                    microBtn("删词", danger: true) { onAction("delete", snap, renderedRev, idx, cand) }
                                }
                                .padding(.horizontal, 5)
                                .padding(.vertical, 2)
                                .background(HexColor.swiftUI(skin.panelBg))
                                .overlay(
                                    RoundedRectangle(cornerRadius: 6)
                                        .stroke(HexColor.swiftUI(skin.panelBorder), lineWidth: 1)
                                )
                                .cornerRadius(6)
                            }

                            HStack(spacing: 3) {
                                if isHi && skin.highlightStyle == "bar" {
                                    RoundedRectangle(cornerRadius: 2)
                                        .fill(HexColor.swiftUI(skin.accentColor))
                                        .frame(width: 3, height: 15)
                                }
                                Text("\(idx + 1).")
                                    .font(.system(size: 13.5, weight: .regular))
                                    .foregroundColor(HexColor.swiftUI(isHi ? skin.hiliteLabel : skin.labelColor))
                                Text(cand.text)
                                    .font(.system(size: 15.5, weight: isHi ? .medium : .regular))
                                    .foregroundColor(HexColor.swiftUI(isHi ? skin.hiliteText : skin.textColor))
                                if cand.isPinned {
                                    Text("•")
                                        .font(.system(size: 11, weight: .bold))
                                        .foregroundColor(HexColor.swiftUI(skin.accentColor))
                                }
                                if !cand.comment.isEmpty {
                                    Text(cand.comment)
                                        .font(.system(size: 11))
                                        .foregroundColor(HexColor.swiftUI(skin.commentColor))
                                }
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 4)
                            .background(isHi ? HexColor.swiftUI(skin.hiliteBg) : Color.clear)
                            .overlay(
                                RoundedRectangle(cornerRadius: skin.highlightRadius)
                                    .stroke(isHi ? HexColor.swiftUI(skin.hiliteBorder) : Color.clear, lineWidth: 1)
                            )
                            .cornerRadius(skin.highlightRadius)
                            .contentShape(Rectangle())
                            .onTapGesture { onSelect(idx, renderedRev) }
                        }
                        .onHover { hovering in
                            state.hoveredIndex = hovering ? idx : (state.hoveredIndex == idx ? nil : state.hoveredIndex)
                        }
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .background(panelBackground(skin))
            .overlay(
                RoundedRectangle(cornerRadius: skin.cornerRadius)
                    .stroke(HexColor.swiftUI(skin.panelBorder), lineWidth: skin.borderWidth)
            )
            .cornerRadius(skin.cornerRadius)
            .padding(6)
        }
    }

    @ViewBuilder
    private func panelBackground(_ skin: ResolvedSkin) -> some View {
        if skin.fillStyle == "linear" {
            LinearGradient(
                colors: [
                    HexColor.swiftUI(skin.panelBg, opacityMultiplier: skin.panelOpacity),
                    HexColor.swiftUI(skin.panelBg2, opacityMultiplier: skin.panelOpacity),
                ],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        } else {
            HexColor.swiftUI(skin.panelBg, opacityMultiplier: skin.panelOpacity)
        }
    }

    private func microBtn(_ title: String, danger: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 10.5, weight: .medium))
                .foregroundColor(danger ? .red : .primary)
        }
        .buttonStyle(.plain)
    }
}
