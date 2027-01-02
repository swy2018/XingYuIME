import Foundation
import XingYuCore
#if canImport(SwiftUI)
import SwiftUI
#endif
#if canImport(AppKit)
import AppKit
#elseif canImport(UIKit)
import UIKit
#endif

// MARK: - Data Models (1:1 with Rust xingyu-core JSON)

public struct CandidateItem: Codable, Identifiable, Equatable {
    public let text: String
    public let comment: String
    public let kind: String
    public let isPinned: Bool

    public var id: String { "\(kind):\(text):\(comment)" }

    enum CodingKeys: String, CodingKey {
        case text, comment, kind
        case isPinned = "is_pinned"
    }
}

public struct CompositionSnapshot: Codable, Equatable {
    public let schemaId: String
    public let modeBadge: String
    public let isComposing: Bool
    public let isAsciiMode: Bool
    public let isAsciiPunct: Bool
    public let isFullShape: Bool
    public let isTraditional: Bool
    public let isJaMode: Bool
    public let isEnComposing: Bool
    public let enAutocorrectArmed: Bool
    public let jaClauses: [String]
    public let jaActiveClause: Int
    public let chaifenActive: Bool
    public let preedit: String
    public let rawInput: String
    public let selectedPrefix: String
    public let cursorPos: Int
    public let pageSize: Int
    public let pageNo: Int
    public let isLastPage: Bool
    public let highlightedIndex: Int
    public let candidates: [CandidateItem]
    public let candidateNativeRanks: [Int]
    public let candidatePrevWords: [String?]
    public let candidateNextWords: [String?]
    public let t9Syllables: [String]
    public let nextWordPredictions: [String]
    public let isRawPassthrough: Bool
    public let digitAppends: Bool
    public let aiLoading: Bool
    public let aiStatus: String

    enum CodingKeys: String, CodingKey {
        case schemaId = "schema_id"
        case modeBadge = "mode_badge"
        case isComposing = "is_composing"
        case isAsciiMode = "is_ascii_mode"
        case isAsciiPunct = "is_ascii_punct"
        case isFullShape = "is_full_shape"
        case isTraditional = "is_traditional"
        case isJaMode = "is_ja_mode"
        case isEnComposing = "is_en_composing"
        case enAutocorrectArmed = "en_autocorrect_armed"
        case jaClauses = "ja_clauses"
        case jaActiveClause = "ja_active_clause"
        case chaifenActive = "chaifen_active"
        case preedit
        case rawInput = "raw_input"
        case selectedPrefix = "selected_prefix"
        case cursorPos = "cursor_pos"
        case pageSize = "page_size"
        case pageNo = "page_no"
        case isLastPage = "is_last_page"
        case highlightedIndex = "highlighted_index"
        case candidates
        case candidateNativeRanks = "candidate_native_ranks"
        case candidatePrevWords = "candidate_prev_words"
        case candidateNextWords = "candidate_next_words"
        case t9Syllables = "t9_syllables"
        case nextWordPredictions = "next_word_predictions"
        case isRawPassthrough = "is_raw_passthrough"
        case digitAppends = "digit_appends"
        case aiLoading = "ai_loading"
        case aiStatus = "ai_status"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.schemaId = try c.decode(String.self, forKey: .schemaId)
        self.modeBadge = try c.decode(String.self, forKey: .modeBadge)
        self.isComposing = try c.decode(Bool.self, forKey: .isComposing)
        self.isAsciiMode = try c.decode(Bool.self, forKey: .isAsciiMode)
        self.isAsciiPunct = try c.decode(Bool.self, forKey: .isAsciiPunct)
        self.isFullShape = (try? c.decode(Bool.self, forKey: .isFullShape)) ?? false
        self.isTraditional = try c.decode(Bool.self, forKey: .isTraditional)
        self.isJaMode = try c.decode(Bool.self, forKey: .isJaMode)
        self.isEnComposing = (try? c.decode(Bool.self, forKey: .isEnComposing)) ?? false
        self.enAutocorrectArmed = (try? c.decode(Bool.self, forKey: .enAutocorrectArmed)) ?? false
        self.jaClauses = (try? c.decode([String].self, forKey: .jaClauses)) ?? []
        self.jaActiveClause = (try? c.decode(Int.self, forKey: .jaActiveClause)) ?? -1
        self.chaifenActive = (try? c.decode(Bool.self, forKey: .chaifenActive)) ?? false
        self.preedit = try c.decode(String.self, forKey: .preedit)
        self.rawInput = try c.decode(String.self, forKey: .rawInput)
        self.selectedPrefix = (try? c.decode(String.self, forKey: .selectedPrefix)) ?? ""
        self.cursorPos = try c.decode(Int.self, forKey: .cursorPos)
        self.pageSize = try c.decode(Int.self, forKey: .pageSize)
        self.pageNo = try c.decode(Int.self, forKey: .pageNo)
        self.isLastPage = try c.decode(Bool.self, forKey: .isLastPage)
        self.highlightedIndex = try c.decode(Int.self, forKey: .highlightedIndex)
        self.candidates = (try? c.decode([CandidateItem].self, forKey: .candidates)) ?? []
        self.candidateNativeRanks = (try? c.decode([Int].self, forKey: .candidateNativeRanks)) ?? []
        self.candidatePrevWords = (try? c.decode([String?].self, forKey: .candidatePrevWords)) ?? []
        self.candidateNextWords = (try? c.decode([String?].self, forKey: .candidateNextWords)) ?? []
        self.t9Syllables = (try? c.decode([String].self, forKey: .t9Syllables)) ?? []
        self.nextWordPredictions = (try? c.decode([String].self, forKey: .nextWordPredictions)) ?? []
        self.isRawPassthrough = (try? c.decode(Bool.self, forKey: .isRawPassthrough)) ?? false
        self.digitAppends = (try? c.decode(Bool.self, forKey: .digitAppends)) ?? false
        self.aiLoading = (try? c.decode(Bool.self, forKey: .aiLoading)) ?? false
        self.aiStatus = (try? c.decode(String.self, forKey: .aiStatus)) ?? ""
    }
}

public struct KeyResult: Codable {
    public let ok: Bool?
    public let handled: Bool
    public let commit: String?
    public let revision: UInt64
    public let snapshot: CompositionSnapshot?

    enum CodingKeys: String, CodingKey {
        case ok, handled, commit, revision, snapshot
    }

    public init(
        ok: Bool? = nil,
        handled: Bool = false,
        commit: String? = nil,
        revision: UInt64 = 0,
        snapshot: CompositionSnapshot? = nil
    ) {
        self.ok = ok
        self.handled = handled
        self.commit = commit
        self.revision = revision
        self.snapshot = snapshot
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = try? c.decodeIfPresent(Bool.self, forKey: .ok)
        self.handled = (try? c.decode(Bool.self, forKey: .handled)) ?? false
        self.commit = try? c.decodeIfPresent(String.self, forKey: .commit)
        self.revision = (try? c.decode(UInt64.self, forKey: .revision)) ?? 0
        self.snapshot = try? c.decodeIfPresent(CompositionSnapshot.self, forKey: .snapshot)
    }
}

public struct ResolvedSkin: Codable, Equatable {
    public let id: String
    public let name: String
    public let mode: String
    public let fillStyle: String
    public let gradientAngle: Double
    public let panelBg: String
    public let panelBg2: String
    public let panelBorder: String
    public let dividerColor: String
    public let dividerVisible: Bool
    public let preeditText: String
    public let textColor: String
    public let labelColor: String
    public let commentColor: String
    public let hiliteBg: String
    public let hiliteBorder: String
    public let hiliteText: String
    public let hiliteLabel: String
    public let accentColor: String
    public let pillBg: String
    public let pillBorder: String
    public let pillHoverBg: String
    public let highlightStyle: String
    public let cornerRadius: Double
    public let highlightRadius: Double
    public let borderWidth: Double
    public let panelOpacity: Double
    public let shadowStrength: Double
    public let paddingX: Double
    public let paddingY: Double
    public let orientation: String
    public let fontFamily: String
    public let englishFontFamily: String
    public let fontSize: Double
    public let fontWeight: Int
    public let labelSameSize: Bool
    public let labelSpacing: Double
    public let candidateSpacing: Double
    public let hoverToolbarEnabled: Bool
    public let hoverDelayMs: Int
    public let showCommentBadges: Bool

    // B14B: Rust ResolvedSkin serializes "skin_id" (not "id")
    enum CodingKeys: String, CodingKey {
        case id = "skin_id"
        case name, mode
        case fillStyle = "fill_style"
        case gradientAngle = "gradient_angle"
        case panelBg = "panel_bg"
        case panelBg2 = "panel_bg2"
        case panelBorder = "panel_border"
        case dividerColor = "divider_color"
        case dividerVisible = "divider_visible"
        case preeditText = "preedit_text"
        case textColor = "text_color"
        case labelColor = "label_color"
        case commentColor = "comment_color"
        case hiliteBg = "hilite_bg"
        case hiliteBorder = "hilite_border"
        case hiliteText = "hilite_text"
        case hiliteLabel = "hilite_label"
        case accentColor = "accent_color"
        case pillBg = "pill_bg"
        case pillBorder = "pill_border"
        case pillHoverBg = "pill_hover_bg"
        case highlightStyle = "highlight_style"
        case cornerRadius = "corner_radius"
        case highlightRadius = "highlight_radius"
        case borderWidth = "border_width"
        case panelOpacity = "panel_opacity"
        case shadowStrength = "shadow_strength"
        case paddingX = "padding_x"
        case paddingY = "padding_y"
        case orientation
        case fontFamily = "font_family"
        case englishFontFamily = "english_font_family"
        case fontSize = "font_size"
        case fontWeight = "font_weight"
        case labelSameSize = "label_same_size"
        case labelSpacing = "label_spacing"
        case candidateSpacing = "candidate_spacing"
        case hoverToolbarEnabled = "hover_toolbar_enabled"
        case hoverDelayMs = "hover_delay_ms"
        case showCommentBadges = "show_comment_badges"
    }

    public init(
        id: String, name: String, mode: String = "light", fillStyle: String, gradientAngle: Double = 135,
        panelBg: String, panelBg2: String, panelBorder: String, dividerColor: String, dividerVisible: Bool,
        preeditText: String, textColor: String, labelColor: String, commentColor: String,
        hiliteBg: String, hiliteBorder: String, hiliteText: String, hiliteLabel: String,
        accentColor: String, pillBg: String = "#FFFFFF", pillBorder: String = "#CBD5E1", pillHoverBg: String = "#EFF6FF",
        highlightStyle: String, cornerRadius: Double, highlightRadius: Double, borderWidth: Double,
        panelOpacity: Double, shadowStrength: Double = 0.2, paddingX: Double = 12, paddingY: Double = 9,
        orientation: String = "horizontal", fontFamily: String = "system", englishFontFamily: String = "system",
        fontSize: Double = 14.5, fontWeight: Int = 400, labelSameSize: Bool = false,
        labelSpacing: Double = 3, candidateSpacing: Double = 8,
        hoverToolbarEnabled: Bool = true, hoverDelayMs: Int = 140, showCommentBadges: Bool = false
    ) {
        self.id = id; self.name = name; self.mode = mode; self.fillStyle = fillStyle; self.gradientAngle = gradientAngle
        self.panelBg = panelBg; self.panelBg2 = panelBg2; self.panelBorder = panelBorder
        self.dividerColor = dividerColor; self.dividerVisible = dividerVisible
        self.preeditText = preeditText; self.textColor = textColor; self.labelColor = labelColor; self.commentColor = commentColor
        self.hiliteBg = hiliteBg; self.hiliteBorder = hiliteBorder; self.hiliteText = hiliteText; self.hiliteLabel = hiliteLabel
        self.accentColor = accentColor; self.pillBg = pillBg; self.pillBorder = pillBorder; self.pillHoverBg = pillHoverBg
        self.highlightStyle = highlightStyle; self.cornerRadius = cornerRadius; self.highlightRadius = highlightRadius
        self.borderWidth = borderWidth; self.panelOpacity = panelOpacity; self.shadowStrength = shadowStrength
        self.paddingX = paddingX; self.paddingY = paddingY; self.orientation = orientation
        self.fontFamily = fontFamily; self.englishFontFamily = englishFontFamily
        self.fontSize = fontSize; self.fontWeight = fontWeight; self.labelSameSize = labelSameSize
        self.labelSpacing = labelSpacing; self.candidateSpacing = candidateSpacing
        self.hoverToolbarEnabled = hoverToolbarEnabled; self.hoverDelayMs = hoverDelayMs
        self.showCommentBadges = showCommentBadges
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let fb = ResolvedSkin.fallback
        self.id = (try? c.decode(String.self, forKey: .id)) ?? fb.id
        self.name = (try? c.decode(String.self, forKey: .name)) ?? fb.name
        self.mode = (try? c.decode(String.self, forKey: .mode)) ?? fb.mode
        self.fillStyle = (try? c.decode(String.self, forKey: .fillStyle)) ?? fb.fillStyle
        self.gradientAngle = (try? c.decode(Double.self, forKey: .gradientAngle)) ?? fb.gradientAngle
        self.panelBg = (try? c.decode(String.self, forKey: .panelBg)) ?? fb.panelBg
        self.panelBg2 = (try? c.decode(String.self, forKey: .panelBg2)) ?? fb.panelBg2
        self.panelBorder = (try? c.decode(String.self, forKey: .panelBorder)) ?? fb.panelBorder
        self.dividerColor = (try? c.decode(String.self, forKey: .dividerColor)) ?? fb.dividerColor
        self.dividerVisible = (try? c.decode(Bool.self, forKey: .dividerVisible)) ?? fb.dividerVisible
        self.preeditText = (try? c.decode(String.self, forKey: .preeditText)) ?? fb.preeditText
        self.textColor = (try? c.decode(String.self, forKey: .textColor)) ?? fb.textColor
        self.labelColor = (try? c.decode(String.self, forKey: .labelColor)) ?? fb.labelColor
        self.commentColor = (try? c.decode(String.self, forKey: .commentColor)) ?? fb.commentColor
        self.hiliteBg = (try? c.decode(String.self, forKey: .hiliteBg)) ?? fb.hiliteBg
        self.hiliteBorder = (try? c.decode(String.self, forKey: .hiliteBorder)) ?? fb.hiliteBorder
        self.hiliteText = (try? c.decode(String.self, forKey: .hiliteText)) ?? fb.hiliteText
        self.hiliteLabel = (try? c.decode(String.self, forKey: .hiliteLabel)) ?? fb.hiliteLabel
        self.accentColor = (try? c.decode(String.self, forKey: .accentColor)) ?? fb.accentColor
        self.pillBg = (try? c.decode(String.self, forKey: .pillBg)) ?? self.panelBg
        self.pillBorder = (try? c.decode(String.self, forKey: .pillBorder)) ?? self.panelBorder
        self.pillHoverBg = (try? c.decode(String.self, forKey: .pillHoverBg)) ?? self.hiliteBg
        self.highlightStyle = (try? c.decode(String.self, forKey: .highlightStyle)) ?? fb.highlightStyle
        self.cornerRadius = (try? c.decode(Double.self, forKey: .cornerRadius)) ?? fb.cornerRadius
        self.highlightRadius = (try? c.decode(Double.self, forKey: .highlightRadius)) ?? fb.highlightRadius
        self.borderWidth = (try? c.decode(Double.self, forKey: .borderWidth)) ?? fb.borderWidth
        self.panelOpacity = (try? c.decode(Double.self, forKey: .panelOpacity)) ?? fb.panelOpacity
        self.shadowStrength = (try? c.decode(Double.self, forKey: .shadowStrength)) ?? fb.shadowStrength
        self.paddingX = (try? c.decode(Double.self, forKey: .paddingX)) ?? fb.paddingX
        self.paddingY = (try? c.decode(Double.self, forKey: .paddingY)) ?? fb.paddingY
        self.orientation = (try? c.decode(String.self, forKey: .orientation)) ?? fb.orientation
        self.fontFamily = (try? c.decode(String.self, forKey: .fontFamily)) ?? fb.fontFamily
        self.englishFontFamily = (try? c.decode(String.self, forKey: .englishFontFamily)) ?? fb.englishFontFamily
        self.fontSize = (try? c.decode(Double.self, forKey: .fontSize)) ?? fb.fontSize
        self.fontWeight = (try? c.decode(Int.self, forKey: .fontWeight)) ?? fb.fontWeight
        self.labelSameSize = (try? c.decode(Bool.self, forKey: .labelSameSize)) ?? fb.labelSameSize
        self.labelSpacing = (try? c.decode(Double.self, forKey: .labelSpacing)) ?? fb.labelSpacing
        self.candidateSpacing = (try? c.decode(Double.self, forKey: .candidateSpacing)) ?? fb.candidateSpacing
        self.hoverToolbarEnabled = (try? c.decode(Bool.self, forKey: .hoverToolbarEnabled)) ?? fb.hoverToolbarEnabled
        self.hoverDelayMs = (try? c.decode(Int.self, forKey: .hoverDelayMs)) ?? fb.hoverDelayMs
        self.showCommentBadges = (try? c.decode(Bool.self, forKey: .showCommentBadges)) ?? fb.showCommentBadges
    }

    public static let fallback = ResolvedSkin(
        id: "porcelain_slate_light",
        name: "瓷白青岩",
        fillStyle: "solid",
        panelBg: "#F8FAFC",
        panelBg2: "#F8FAFC",
        panelBorder: "#CBD5E1",
        dividerColor: "#E2E8F0",
        dividerVisible: true,
        preeditText: "#1D4ED8",
        textColor: "#0F172A",
        labelColor: "#64748B",
        commentColor: "#64748B",
        hiliteBg: "#EFF6FF",
        hiliteBorder: "#93C5FD",
        hiliteText: "#1D4ED8",
        hiliteLabel: "#2563EB",
        accentColor: "#2563EB",
        highlightStyle: "bar",
        cornerRadius: 10,
        highlightRadius: 7,
        borderWidth: 1,
        panelOpacity: 0.98
    )

    public var isDark: Bool {
        HexColor.luminance(of: panelBg) < 0.45
    }
}

#if canImport(SwiftUI)
/// Precomputed SwiftUI colors for a ResolvedSkin — eliminates per-keystroke hex parsing in SwiftUI body (AP-07).
public struct ResolvedSkinPalette: Equatable {
    public let skin: ResolvedSkin
    public let isDark: Bool
    public let panelBg: Color
    public let panelBgFill: Color
    public let panelBg2Fill: Color
    public let panelBorder: Color
    public let panelBorderSoft: Color
    public let dividerColor: Color
    public let dividerSoft: Color
    public let preeditText: Color
    public let textColor: Color
    public let labelColor: Color
    public let commentColor: Color
    public let hiliteBg: Color
    public let hiliteBorder: Color
    public let hiliteText: Color
    public let hiliteLabel: Color
    public let accentColor: Color
    public let accentOnColor: Color
    public let accentBadgeBg: Color
    public let pillBg: Color
    public let pillBorder: Color
    public let pillHoverBg: Color
    public let keyboardShellBg: Color
    public let keyCapNormal: Color
    public let keyCapSpecial: Color
    public let keyCapNormalPressed: Color
    public let keyCapSpecialPressed: Color
    public let accentColorPressed: Color
    public let keyPopupBg: Color
    public let keyPopupBorder: Color
    public let candidatePressedBg: Color
    public let hiliteBgPressed: Color

    public init(skin: ResolvedSkin) {
        self.skin = skin
        let dark = skin.isDark
        self.isDark = dark
        #if os(iOS)
        if skin.id == "porcelain_slate_light" || skin.id == "porcelain_slate_dark" {
            // Native iOS default palette: transparent keyboardShellBg inherits Apple's exact UIInputView
            // system backdrop seamlessly (zero color seam with the bottom Globe/Mic chin bar on Light, Dark & iOS 26!).
            if dark {
                let pBg = Color(.sRGB, red: 0.165, green: 0.165, blue: 0.173, opacity: 1.0)
                let pBg2 = Color(.sRGB, red: 0.135, green: 0.135, blue: 0.145, opacity: 1.0)
                let border = Color.white.opacity(0.14)
                let div = Color.white.opacity(0.20)
                let fg = Color.white
                let lbl = Color(.sRGB, red: 0.682, green: 0.682, blue: 0.698, opacity: 1.0)
                let hiBg = Color(.sRGB, red: 0.290, green: 0.290, blue: 0.302, opacity: 1.0)
                let hiPressed = Color(.sRGB, red: 0.185, green: 0.185, blue: 0.196, opacity: 1.0)
                let accent = Color(.sRGB, red: 0.0, green: 0.439, blue: 0.878, opacity: 1.0)
                let accentPressed = Color(.sRGB, red: 0.0, green: 0.329, blue: 0.698, opacity: 1.0)
                self.panelBg = pBg
                self.panelBgFill = pBg
                self.panelBg2Fill = pBg2
                self.panelBorder = border
                self.panelBorderSoft = Color.white.opacity(0.10)
                self.dividerColor = div
                self.dividerSoft = Color.white.opacity(0.12)
                self.preeditText = fg
                self.textColor = fg
                self.labelColor = lbl
                self.commentColor = lbl
                self.hiliteBg = hiBg
                self.hiliteBorder = border
                self.hiliteText = fg
                self.hiliteLabel = fg
                self.accentColor = accent
                self.accentOnColor = Color.white
                self.accentBadgeBg = accent.opacity(0.20)
                self.pillBg = pBg
                self.pillBorder = border
                self.pillHoverBg = hiBg
                self.keyboardShellBg = Color.clear
                self.keyCapNormal = Color(.sRGB, red: 0.365, green: 0.365, blue: 0.376, opacity: 1.0)
                self.keyCapSpecial = Color(.sRGB, red: 0.255, green: 0.255, blue: 0.267, opacity: 1.0)
                self.keyCapNormalPressed = Color(.sRGB, red: 0.215, green: 0.215, blue: 0.224, opacity: 1.0)
                self.keyCapSpecialPressed = Color(.sRGB, red: 0.155, green: 0.155, blue: 0.165, opacity: 1.0)
                self.accentColorPressed = accentPressed
                self.keyPopupBg = Color(.sRGB, red: 0.325, green: 0.325, blue: 0.337, opacity: 1.0)
                self.keyPopupBorder = Color.white.opacity(0.16)
                self.candidatePressedBg = hiBg
                self.hiliteBgPressed = hiPressed
            } else {
                let pBg = Color(.sRGB, red: 0.945, green: 0.949, blue: 0.961, opacity: 1.0)
                let pBg2 = Color(.sRGB, red: 0.910, green: 0.914, blue: 0.929, opacity: 1.0)
                let border = Color(.sRGB, red: 0.780, green: 0.788, blue: 0.816, opacity: 1.0)
                let div = Color(.sRGB, red: 0.690, green: 0.702, blue: 0.733, opacity: 1.0)
                let fg = Color(.sRGB, red: 0.0, green: 0.0, blue: 0.0, opacity: 1.0)
                let lbl = Color(.sRGB, red: 0.373, green: 0.388, blue: 0.416, opacity: 1.0)
                let hiBg = Color(.sRGB, red: 0.988, green: 0.988, blue: 0.996, opacity: 1.0)
                let pressedNeutral = Color(.sRGB, red: 0.808, green: 0.820, blue: 0.847, opacity: 1.0)
                // R4: Apple system blue tuned to strict WCAG AA >= 4.5:1 (4.78:1 vs #FFFFFF).
                let accent = Color(.sRGB, red: 0.0, green: 0.439, blue: 0.878, opacity: 1.0)
                let accentPressed = Color(.sRGB, red: 0.0, green: 0.329, blue: 0.698, opacity: 1.0)
                self.panelBg = pBg
                self.panelBgFill = pBg
                self.panelBg2Fill = pBg2
                self.panelBorder = border
                self.panelBorderSoft = Color.black.opacity(0.08)
                self.dividerColor = div
                self.dividerSoft = Color.black.opacity(0.10)
                self.preeditText = fg
                self.textColor = fg
                self.labelColor = lbl
                self.commentColor = lbl
                self.hiliteBg = hiBg
                self.hiliteBorder = Color.black.opacity(0.08)
                self.hiliteText = fg
                self.hiliteLabel = fg
                self.accentColor = accent
                self.accentOnColor = Color.white
                self.accentBadgeBg = accent.opacity(0.14)
                self.pillBg = Color.white
                self.pillBorder = border
                self.pillHoverBg = pressedNeutral
                self.keyboardShellBg = Color.clear
                self.keyCapNormal = Color.white
                self.keyCapSpecial = Color(.sRGB, red: 0.953, green: 0.957, blue: 0.965, opacity: 1.0)
                self.keyCapNormalPressed = pressedNeutral
                self.keyCapSpecialPressed = Color(.sRGB, red: 0.780, green: 0.800, blue: 0.839, opacity: 1.0)
                self.accentColorPressed = accentPressed
                self.keyPopupBg = Color.white
                self.keyPopupBorder = Color.black.opacity(0.08)
                self.candidatePressedBg = pressedNeutral
                self.hiliteBgPressed = pressedNeutral
            }
            return
        }
        #endif
        let opaqueBg = HexColor.swiftUI(skin.panelBg)
        self.panelBg = opaqueBg
        self.panelBgFill = HexColor.swiftUI(skin.panelBg, opacityMultiplier: skin.panelOpacity)
        self.panelBg2Fill = HexColor.swiftUI(skin.panelBg2, opacityMultiplier: skin.panelOpacity)
        self.panelBorder = HexColor.swiftUI(skin.panelBorder)
        self.panelBorderSoft = HexColor.swiftUI(skin.panelBorder, opacityMultiplier: 0.45)
        self.dividerColor = HexColor.swiftUI(skin.dividerColor)
        self.dividerSoft = HexColor.swiftUI(skin.dividerColor, opacityMultiplier: 0.55)
        self.preeditText = HexColor.swiftUI(skin.preeditText)
        self.textColor = HexColor.swiftUI(skin.textColor)
        self.labelColor = HexColor.swiftUI(skin.labelColor)
        self.commentColor = HexColor.swiftUI(skin.commentColor)
        self.hiliteBg = HexColor.swiftUI(skin.hiliteBg)
        self.hiliteBorder = HexColor.swiftUI(skin.hiliteBorder)
        self.hiliteText = HexColor.swiftUI(skin.hiliteText)
        self.hiliteLabel = HexColor.swiftUI(skin.hiliteLabel)
        // Derive keyboard shell & keycap surfaces directly from the active skin (compositing any #RRGGBBAA
        // alpha over opaque panelBg) and enforce a WCAG AA >= 4.5 contrast floor against `skin.textColor`.
        let blendRgb: ((Double, Double, Double), (Double, Double, Double), Double) -> (Double, Double, Double) = { a, b, t in
            (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
        }
        let compositeOver: ((Double, Double, Double, Double), (Double, Double, Double)) -> (Double, Double, Double) = { fg, bg in
            fg.3 < 1.0 ? blendRgb(bg, (fg.0, fg.1, fg.2), fg.3) : (fg.0, fg.1, fg.2)
        }
        let fallbackBase: (Double, Double, Double) = dark ? (0.08, 0.09, 0.11) : (1.0, 1.0, 1.0)
        let pRgb = compositeOver(HexColor.rgba(from: skin.panelBg), fallbackBase)
        let p2Rgb = compositeOver(HexColor.rgba(from: skin.panelBg2), pRgb)
        let bRgb = compositeOver(HexColor.rgba(from: skin.panelBorder), pRgb)
        let rawTextRgb = compositeOver(HexColor.rgba(from: skin.textColor), pRgb)
        let lText = HexColor.relativeLuminance(r: rawTextRgb.0, g: rawTextRgb.1, b: rawTextRgb.2)
        let ensureKeyContrast: ((Double, Double, Double), Bool) -> (Double, Double, Double) = { start, towardWhite in
            let target: (Double, Double, Double) = towardWhite ? (1.0, 1.0, 1.0) : (0.0, 0.0, 0.0)
            var cur = start
            for _ in 0..<12 {
                let lCur = HexColor.relativeLuminance(r: cur.0, g: cur.1, b: cur.2)
                let cr = (max(lText, lCur) + 0.05) / (min(lText, lCur) + 0.05)
                if cr >= 4.5 { return cur }
                cur = blendRgb(cur, target, 0.28)
            }
            return cur
        }
        let shellRgb: (Double, Double, Double)
        let capNormalRgb: (Double, Double, Double)
        let capSpecialRgb: (Double, Double, Double)
        if dark {
            shellRgb = blendRgb(pRgb, (0.0, 0.0, 0.0), 0.25)
            capNormalRgb = ensureKeyContrast(blendRgb(pRgb, (1.0, 1.0, 1.0), 0.22), false)
            capSpecialRgb = ensureKeyContrast(blendRgb(pRgb, (1.0, 1.0, 1.0), 0.12), false)
        } else {
            let lightShellBase = blendRgb(p2Rgb, bRgb, 0.45)
            shellRgb = blendRgb(lightShellBase, (0.76, 0.78, 0.81), 0.16)
            capNormalRgb = ensureKeyContrast(blendRgb(pRgb, (1.0, 1.0, 1.0), 0.65), true)
            let lightSpecBase = blendRgb(p2Rgb, bRgb, 0.78)
            capSpecialRgb = ensureKeyContrast(blendRgb(lightSpecBase, (0.64, 0.67, 0.72), 0.20), true)
        }
        // R16a: Composite translucent accentColor over actual keyboardShellBg so drawn primary key color
        // matches the exact opaque RGB used for WCAG contrast calculation!
        let (ar, ag, ab, aa) = HexColor.rgba(from: skin.accentColor)
        let effAr = aa < 1.0 ? (ar * aa + shellRgb.0 * (1.0 - aa)) : ar
        let effAg = aa < 1.0 ? (ag * aa + shellRgb.1 * (1.0 - aa)) : ag
        let effAb = aa < 1.0 ? (ab * aa + shellRgb.2 * (1.0 - aa)) : ab
        self.accentColor = Color(.sRGB, red: effAr, green: effAg, blue: effAb, opacity: 1.0)
        let lAccent = HexColor.relativeLuminance(r: effAr, g: effAg, b: effAb)
        let lDark = HexColor.relativeLuminance(of: "#0F172A")
        let lLight = HexColor.relativeLuminance(of: "#FFFFFF")
        let darkContrast = (max(lAccent, lDark) + 0.05) / (min(lAccent, lDark) + 0.05)
        let lightContrast = (max(lAccent, lLight) + 0.05) / (min(lAccent, lLight) + 0.05)
        self.accentOnColor = darkContrast >= lightContrast
            ? Color(.sRGB, red: 0.059, green: 0.090, blue: 0.165, opacity: 1.0)
            : Color.white
        self.accentBadgeBg = HexColor.swiftUI(skin.accentColor, opacityMultiplier: 0.14)
        self.pillBg = HexColor.swiftUI(skin.pillBg, opacityMultiplier: skin.panelOpacity)
        self.pillBorder = HexColor.swiftUI(skin.pillBorder)
        self.pillHoverBg = HexColor.swiftUI(skin.pillHoverBg)
        self.keyboardShellBg = Color(.sRGB, red: shellRgb.0, green: shellRgb.1, blue: shellRgb.2, opacity: 1.0)
        self.keyCapNormal = Color(.sRGB, red: capNormalRgb.0, green: capNormalRgb.1, blue: capNormalRgb.2, opacity: 1.0)
        self.keyCapSpecial = Color(.sRGB, red: capSpecialRgb.0, green: capSpecialRgb.1, blue: capSpecialRgb.2, opacity: 1.0)
        let capNormalPressedRgb = dark
            ? ensureKeyContrast(blendRgb(capNormalRgb, (0.0, 0.0, 0.0), 0.36), false)
            : ensureKeyContrast(blendRgb(capNormalRgb, (0.39, 0.44, 0.51), 0.30), true)
        let capSpecialPressedRgb = dark
            ? ensureKeyContrast(blendRgb(capSpecialRgb, (0.0, 0.0, 0.0), 0.36), false)
            : ensureKeyContrast(blendRgb(capSpecialRgb, (0.20, 0.25, 0.33), 0.26), true)
        let accentUsesLightFg = lightContrast > darkContrast
        let accentPressedRgb = blendRgb(
            (effAr, effAg, effAb),
            accentUsesLightFg ? (0.0, 0.0, 0.0) : (1.0, 1.0, 1.0),
            0.22
        )
        let popupBgRgb = dark
            ? ensureKeyContrast(blendRgb(pRgb, (1.0, 1.0, 1.0), 0.30), false)
            : (1.0, 1.0, 1.0)
        let candPressedRgb = dark
            ? ensureKeyContrast(blendRgb(pRgb, (1.0, 1.0, 1.0), 0.24), false)
            : ensureKeyContrast(blendRgb(shellRgb, (0.39, 0.44, 0.51), 0.34), true)
        let hiliteBgRgb = compositeOver(HexColor.rgba(from: skin.hiliteBg), pRgb)
        let hiliteTextRgb = compositeOver(HexColor.rgba(from: skin.hiliteText), hiliteBgRgb)
        let lHiliteText = HexColor.relativeLuminance(r: hiliteTextRgb.0, g: hiliteTextRgb.1, b: hiliteTextRgb.2)
        let ensureHiliteContrast: ((Double, Double, Double), Bool) -> (Double, Double, Double) = { start, towardWhite in
            let target: (Double, Double, Double) = towardWhite ? (1.0, 1.0, 1.0) : (0.0, 0.0, 0.0)
            var cur = start
            for _ in 0..<12 {
                let lCur = HexColor.relativeLuminance(r: cur.0, g: cur.1, b: cur.2)
                let cr = (max(lHiliteText, lCur) + 0.05) / (min(lHiliteText, lCur) + 0.05)
                if cr >= 4.5 { return cur }
                cur = blendRgb(cur, target, 0.28)
            }
            return cur
        }
        let hilitePressedRgb = lHiliteText > 0.179
            ? ensureHiliteContrast(blendRgb(hiliteBgRgb, (0.0, 0.0, 0.0), 0.30), false)
            : ensureHiliteContrast(blendRgb(hiliteBgRgb, (0.35, 0.40, 0.48), 0.28), true)
        self.keyCapNormalPressed = Color(.sRGB, red: capNormalPressedRgb.0, green: capNormalPressedRgb.1, blue: capNormalPressedRgb.2, opacity: 1.0)
        self.keyCapSpecialPressed = Color(.sRGB, red: capSpecialPressedRgb.0, green: capSpecialPressedRgb.1, blue: capSpecialPressedRgb.2, opacity: 1.0)
        self.accentColorPressed = Color(.sRGB, red: accentPressedRgb.0, green: accentPressedRgb.1, blue: accentPressedRgb.2, opacity: 1.0)
        self.keyPopupBg = Color(.sRGB, red: popupBgRgb.0, green: popupBgRgb.1, blue: popupBgRgb.2, opacity: 1.0)
        self.keyPopupBorder = dark ? Color.white.opacity(0.16) : Color.black.opacity(0.08)
        self.candidatePressedBg = Color(.sRGB, red: candPressedRgb.0, green: candPressedRgb.1, blue: candPressedRgb.2, opacity: 1.0)
        self.hiliteBgPressed = Color(.sRGB, red: hilitePressedRgb.0, green: hilitePressedRgb.1, blue: hilitePressedRgb.2, opacity: 1.0)
    }

    public static func == (lhs: ResolvedSkinPalette, rhs: ResolvedSkinPalette) -> Bool {
        lhs.skin == rhs.skin
    }

    public static let fallback = ResolvedSkinPalette(skin: .fallback)
}
#endif

public struct SkinPresetItem: Codable, Identifiable, Equatable {
    public let id: String
    public let name: String
    public let tagline: String
    public let category: String
    public let panelBg: String
    public let panelBorder: String
    public let textColor: String
    public let hiliteBg: String
    public let hiliteText: String
    public let accentColor: String
    public let cornerRadius: Int

    enum CodingKeys: String, CodingKey {
        case id, name, tagline, category
        case panelBg = "panel_bg"
        case panelBorder = "panel_border"
        case textColor = "text_color"
        case hiliteBg = "hilite_bg"
        case hiliteText = "hilite_text"
        case accentColor = "accent_color"
        case cornerRadius = "corner_radius"
    }
}

// MARK: - Hex Color & Grapheme Utilities

public enum HexColor {
    private static func hexNibble(_ byte: UInt8) -> UInt64? {
        switch byte {
        case 48...57: return UInt64(byte - 48)
        case 65...70: return UInt64(byte - 55)
        case 97...102: return UInt64(byte - 87)
        default: return nil
        }
    }

    public static func rgba(from hex: String) -> (Double, Double, Double, Double) {
        let bytes = Array(hex.utf8)
        var start = 0
        var end = bytes.count
        while start < end && (bytes[start] == 32 || bytes[start] == 9 || bytes[start] == 10 || bytes[start] == 13) {
            start += 1
        }
        while end > start && (bytes[end - 1] == 32 || bytes[end - 1] == 9 || bytes[end - 1] == 10 || bytes[end - 1] == 13) {
            end -= 1
        }
        if start < end && bytes[start] == 35 { start += 1 } // '#'
        let len = end - start
        guard len == 6 || len == 8 else { return (0.97, 0.98, 0.99, 1.0) }
        var val: UInt64 = 0
        for i in start..<end {
            guard let nib = hexNibble(bytes[i]) else { return (0.97, 0.98, 0.99, 1.0) }
            val = (val << 4) | nib
        }
        if len == 8 {
            return (
                Double((val >> 24) & 0xFF) / 255.0,
                Double((val >> 16) & 0xFF) / 255.0,
                Double((val >> 8) & 0xFF) / 255.0,
                Double(val & 0xFF) / 255.0
            )
        }
        return (
            Double((val >> 16) & 0xFF) / 255.0,
            Double((val >> 8) & 0xFF) / 255.0,
            Double(val & 0xFF) / 255.0,
            1.0
        )
    }

    public static func luminance(of hex: String) -> Double {
        let (r, g, b, _) = rgba(from: hex)
        return 0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    private static func srgbToLinear(_ c: Double) -> Double {
        c <= 0.03928 ? (c / 12.92) : pow((c + 0.055) / 1.055, 2.4)
    }

    public static func relativeLuminance(r: Double, g: Double, b: Double) -> Double {
        0.2126 * srgbToLinear(r) + 0.7152 * srgbToLinear(g) + 0.0722 * srgbToLinear(b)
    }

    public static func relativeLuminance(of hex: String) -> Double {
        let (r, g, b, _) = rgba(from: hex)
        return relativeLuminance(r: r, g: g, b: b)
    }

    public static func contrastRatio(_ hex1: String, _ hex2: String, overBackground bgHex: String? = nil) -> Double {
        var (r1, g1, b1, a1) = rgba(from: hex1)
        if let bgHex = bgHex, a1 < 1.0 {
            let (br, bg, bb, _) = rgba(from: bgHex)
            r1 = r1 * a1 + br * (1.0 - a1)
            g1 = g1 * a1 + bg * (1.0 - a1)
            b1 = b1 * a1 + bb * (1.0 - a1)
        }
        let l1 = relativeLuminance(r: r1, g: g1, b: b1)
        let l2 = relativeLuminance(of: hex2)
        return (max(l1, l2) + 0.05) / (min(l1, l2) + 0.05)
    }

    #if canImport(SwiftUI)
    public static func swiftUI(_ hex: String, opacityMultiplier: Double = 1.0) -> Color {
        let (r, g, b, a) = rgba(from: hex)
        return Color(.sRGB, red: r, green: g, blue: b, opacity: a * opacityMultiplier)
    }
    #endif

    #if canImport(AppKit)
    public static func nsColor(_ hex: String, alphaMultiplier: CGFloat = 1.0) -> NSColor {
        let (r, g, b, a) = rgba(from: hex)
        return NSColor(srgbRed: CGFloat(r), green: CGFloat(g), blue: CGFloat(b), alpha: CGFloat(a) * alphaMultiplier)
    }
    #elseif canImport(UIKit)
    public static func uiColor(_ hex: String, alphaMultiplier: CGFloat = 1.0) -> UIColor {
        let (r, g, b, a) = rgba(from: hex)
        return UIColor(red: CGFloat(r), green: CGFloat(g), blue: CGFloat(b), alpha: CGFloat(a) * alphaMultiplier)
    }
    #endif
}

public extension String {
    /// Grapheme-cluster safe first character (respects multi-scalar emoji sequences, P0-08).
    var firstGrapheme: String {
        guard let first = self.first else { return "" }
        return String(first)
    }

    /// Grapheme-cluster safe last character (P0-08).
    var lastGrapheme: String {
        guard let last = self.last else { return "" }
        return String(last)
    }
}

// MARK: - Thread-Safe Swift Wrapper over Rust C ABI

/// B02: Integer-keyed main-thread wake registry. Tokio worker threads ONLY read an integer ID
/// and enqueue onto DispatchQueue.main — they NEVER retain or drop a Swift XingYuEngine reference!
private final class WeakEngineRef {
    weak var engine: XingYuEngine?
    init(_ engine: XingYuEngine) { self.engine = engine }
}

private enum WakeRegistry {
    private static let lock = NSLock()
    private static var nextId: UInt = 1
    private static var entries: [UInt: WeakEngineRef] = [:]

    static func register(_ engine: XingYuEngine) -> UInt {
        lock.lock(); defer { lock.unlock() }
        let id = nextId
        nextId = nextId &+ 1
        if nextId == 0 { nextId = 1 }
        entries[id] = WeakEngineRef(engine)
        return id
    }

    static func unregister(_ id: UInt) {
        lock.lock(); defer { lock.unlock() }
        entries.removeValue(forKey: id)
    }

    static func dispatchOnMain(id: UInt, revision: UInt64) {
        lock.lock()
        let target = entries[id]?.engine
        lock.unlock()
        target?.handleAsyncWake(revision: revision)
    }
}

private func xingYuWakeTrampoline(_ userdata: UnsafeMutableRawPointer?, _ revision: UInt64) {
    guard let userdata = userdata else { return }
    let wakeId = UInt(bitPattern: userdata)
    DispatchQueue.main.async {
        WakeRegistry.dispatchOnMain(id: wakeId, revision: revision)
    }
}

public final class XingYuEngine {
    // AP-13: Immutable handle synchronized internally by Rust `Arc<Mutex<HandleSlot>>`.
    // Eliminates redundant outer Swift lock and eliminates String->UTF8 copy overhead on every keystroke.
    private let handle: OpaquePointer?
    private var wakeId: UInt = 0
    public let dataDir: URL
    public var onAsyncStateUpdate: ((UInt64) -> Void)?

    public init(dataDir: URL, deferExtraDicts: Bool = false) {
        self.dataDir = dataDir
        try? FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
        let opened = dataDir.path.withCString { cstr in
            xingyu_open_ex(cstr, deferExtraDicts ? 1 : 0)
        }
        self.handle = opened
        if let h = opened {
            let id = WakeRegistry.register(self)
            self.wakeId = id
            xingyu_set_wake_callback(h, xingYuWakeTrampoline, UnsafeMutableRawPointer(bitPattern: id))
        }
    }

    public static func warmupStaticModels() {
        xingyu_warmup_static_models()
    }

    public func setExtraDictsSuppressed(_ suppressed: Bool) {
        guard let h = handle else { return }
        _ = xingyu_set_extra_dicts_suppressed(h, suppressed ? 1 : 0)
    }

    deinit {
        // B02 + A03: Unregister ID first, then synchronously drain any inflight Rust callback via
        // xingyu_set_wake_callback(h, nil, nil) before closing the Rust handle.
        let id = wakeId
        wakeId = 0
        if id != 0 {
            WakeRegistry.unregister(id)
        }
        if let h = handle {
            xingyu_set_wake_callback(h, nil, nil)
            xingyu_close(h)
        }
    }

    fileprivate func handleAsyncWake(revision: UInt64) {
        onAsyncStateUpdate?(revision)
    }

    private static func withCStringData<R>(
        _ ptr: UnsafeMutablePointer<CChar>?,
        default fallback: R,
        _ decode: (Data) -> R?
    ) -> R {
        guard let ptr = ptr else { return fallback }
        defer { xingyu_free_string(ptr) }
        let len = strlen(ptr)
        guard len > 0 else { return fallback }
        let data = Data(bytesNoCopy: UnsafeMutableRawPointer(ptr), count: len, deallocator: .none)
        return decode(data) ?? fallback
    }

    private func decodeKeyResult(_ ptr: UnsafeMutablePointer<CChar>?) -> KeyResult {
        Self.withCStringData(ptr, default: KeyResult()) { data in
            try? JSONDecoder().decode(KeyResult.self, from: data)
        }
    }

    private func decodeJsonDict(_ ptr: UnsafeMutablePointer<CChar>?) -> [String: Any] {
        Self.withCStringData(ptr, default: [:]) { data in
            (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        }
    }

    public func reloadSettings() -> Bool {
        guard let h = handle else { return false }
        return xingyu_reload_settings(h) == 1
    }

    public func clearComposition() {
        guard let h = handle else { return }
        _ = xingyu_clear_composition(h)
    }

    public func focusApp(_ bundleOrProcessName: String) -> KeyResult {
        guard let h = handle else { return KeyResult() }
        let ptr = bundleOrProcessName.withCString { cstr in
            xingyu_focus_app(h, cstr)
        }
        return decodeKeyResult(ptr)
    }

    public func processKey(keycode: Int32, mask: Int32 = 0, sensitive: Bool = false) -> KeyResult {
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(xingyu_process_key_ex(h, keycode, mask, sensitive ? 1 : 0))
    }

    public func selectCandidate(index: Int, revision: UInt64 = 0) -> KeyResult {
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(xingyu_select_candidate_rev(h, Int32(index), revision))
    }

    public func shiftTap() -> KeyResult {
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(xingyu_shift_tap(h))
    }

    public func ctrlTap() -> KeyResult {
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(xingyu_ctrl_tap(h))
    }

    public func selfEvolutionStatsDict() -> [String: Any] {
        guard let h = handle else { return [:] }
        return decodeJsonDict(xingyu_get_self_evolution_stats_json(h))
    }

    @discardableResult
    public func forgetLearnedWord(_ word: String) -> Bool {
        guard let h = handle else { return false }
        let ptr = word.withCString { cstr in
            xingyu_forget_learned_word(h, cstr)
        }
        return (decodeJsonDict(ptr)["ok"] as? Bool) == true
    }

    @discardableResult
    public func clearLearnedData() -> Bool {
        guard let h = handle else { return false }
        return (decodeJsonDict(xingyu_clear_learned_data(h))["ok"] as? Bool) == true
    }

    public func nextKeyWeights() -> [Float] {
        guard let h = handle else { return Array(repeating: 0.5, count: 26) }
        var buf = [Float](repeating: 0.5, count: 26)
        _ = buf.withUnsafeMutableBufferPointer { ptr in
            xingyu_get_next_key_weights(h, ptr.baseAddress)
        }
        return buf
    }

    public func e2eeSyncNow(platform: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "引擎未初始化"] }
        let ptr = platform.withCString { p in xingyu_e2ee_sync_now(h, p) }
        return decodeJsonDict(ptr)
    }

    public func e2eeSyncPrepare(platform: String, expectedManualRev: UInt64? = nil) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "引擎未初始化"] }
        let ptr = platform.withCString { p in
            if let exp = expectedManualRev {
                return xingyu_e2ee_sync_prepare_checked(h, p, exp)
            }
            return xingyu_e2ee_sync_prepare(h, p)
        }
        return decodeJsonDict(ptr)
    }

    public func e2eeSyncExecute(token: UInt64) -> [String: Any] {
        return decodeJsonDict(xingyu_e2ee_sync_execute(token))
    }

    public func e2eeSyncCommit(token: UInt64) -> [String: Any] {
        guard let h = handle else {
            xingyu_e2ee_sync_abort(token)
            return ["ok": false, "error": "引擎未初始化"]
        }
        return decodeJsonDict(xingyu_e2ee_sync_commit(h, token))
    }

    public func e2eeSyncAbort(token: UInt64) {
        xingyu_e2ee_sync_abort(token)
    }

    @discardableResult
    public static func bumpE2eeAuthRev() -> UInt64 {
        return xingyu_bump_e2ee_auth_rev()
    }

    public static func currentE2eeAuthRev() -> UInt64 {
        return xingyu_current_e2ee_auth_rev()
    }

    /// R2-12 + R17-24: Validate & deterministically bound `builtin_user_evolution.json` <= 512 KiB via Rust core.
    public static func sanitizeEvolutionJson(_ data: Data) -> Data? {
        guard !data.isEmpty, data.count <= 512 * 1024, !data.contains(0),
              let str = String(data: data, encoding: .utf8) else { return nil }
        let ptr = str.withCString { xingyu_sanitize_evolution_json($0) }
        guard let p = ptr else { return nil }
        defer { xingyu_free_string(p) }
        let outStr = String(cString: p)
        return outStr.data(using: .utf8)
    }

    /// R10-11 + R10-12 + R11-09: Authoritative Rust sensitive-word predicate (URLs, emails, IPv4/IPv6, secrets)
    /// used to filter sensitive keys BEFORE sorting & truncating to 4000/1500 entries!
    /// Rejects any key containing an embedded NUL byte (`0x00`) BEFORE crossing the C-string boundary so
    /// `"word\\u0000@example.com"` can NEVER truncate at `\0` and bypass filtering!
    public static func isSensitiveWord(_ word: String) -> Bool {
        if word.utf8.contains(0) {
            return true
        }
        return word.withCString { xingyu_is_sensitive_word($0) } != 0
    }

    /// R9-13 + R9-14 + R17-24: Filter sensitive words/URLs/emails/IPs/secrets and enforce count & 512 KiB bounds
    /// on `builtin_user_freq.json` via Rust core's single source of truth.
    public static func sanitizeUserFreqJson(_ data: Data) -> Data? {
        guard !data.isEmpty, data.count <= 512 * 1024, !data.contains(0),
              let str = String(data: data, encoding: .utf8) else { return nil }
        let ptr = str.withCString { xingyu_sanitize_user_freq_json($0) }
        guard let p = ptr else { return nil }
        defer { xingyu_free_string(p) }
        let outStr = String(cString: p)
        return outStr.data(using: .utf8)
    }

    /// R9-13 + R9-14 + R17-24: Normalize legacy 2-field keys, filter sensitive bigrams, and enforce count & 512 KiB
    /// bounds on `builtin_user_bigrams.json` via Rust core's single source of truth.
    public static func sanitizeUserBigramsJson(_ data: Data) -> Data? {
        guard !data.isEmpty, data.count <= 512 * 1024, !data.contains(0),
              let str = String(data: data, encoding: .utf8) else { return nil }
        let ptr = str.withCString { xingyu_sanitize_user_bigrams_json($0) }
        guard let p = ptr else { return nil }
        defer { xingyu_free_string(p) }
        let outStr = String(cString: p)
        return outStr.data(using: .utf8)
    }

    /// R16-03..R16-12 + R17-24: Authoritative Rust 3-table userdb CRDT reconciler (`freq`, `bigrams`, `evolution`).
    /// Strictly distinguishes `nil` (missing file -> C `NULL`) from existing empty/truncated `Data()` (fails closed!).
    public static func reconcileUserdbTriplets(
        aFreq: Data?,
        aBigrams: Data?,
        aEvo: Data?,
        bFreq: Data?,
        bBigrams: Data?,
        bEvo: Data?,
        isManualRestore: Bool = false
    ) -> (freq: Data, bigrams: Data, evolution: Data)? {
        let maxBytes = 512 * 1024
        enum SafeUtf8Arg {
            case missing
            case present(String)
            case invalid
        }
        func toSafeUtf8(_ d: Data?) -> SafeUtf8Arg {
            guard let data = d else { return .missing }
            if data.isEmpty || data.count > maxBytes || data.contains(0) { return .invalid }
            guard let s = String(data: data, encoding: .utf8) else { return .invalid }
            return .present(s)
        }
        func withOptCString<R>(_ arg: SafeUtf8Arg, _ body: (UnsafePointer<CChar>?) -> R) -> R {
            switch arg {
            case .missing:
                return body(nil)
            case .present(let s):
                return s.withCString { body($0) }
            case .invalid:
                return body(nil)
            }
        }
        let sAf = toSafeUtf8(aFreq)
        let sAb = toSafeUtf8(aBigrams)
        let sAe = toSafeUtf8(aEvo)
        let sBf = toSafeUtf8(bFreq)
        let sBb = toSafeUtf8(bBigrams)
        let sBe = toSafeUtf8(bEvo)
        for arg in [sAf, sAb, sAe, sBf, sBb, sBe] {
            if case .invalid = arg { return nil }
        }
        let ptr: UnsafeMutablePointer<CChar>? = withOptCString(sAf) { pAf in
            withOptCString(sAb) { pAb in
                withOptCString(sAe) { pAe in
                    withOptCString(sBf) { pBf in
                        withOptCString(sBb) { pBb in
                            withOptCString(sBe) { pBe in
                                xingyu_reconcile_userdb_triplets_json(
                                    pAf, pAb, pAe,
                                    pBf, pBb, pBe,
                                    isManualRestore ? 1 : 0
                                )
                            }
                        }
                    }
                }
            }
        }
        guard let p = ptr else { return nil }
        defer { xingyu_free_string(p) }
        guard let rawData = String(cString: p).data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: rawData)) as? [String: Any],
              let fStr = obj["freq_json"] as? String,
              let bStr = obj["bigrams_json"] as? String,
              let eStr = obj["evolution_json"] as? String,
              let fData = fStr.data(using: .utf8),
              let bData = bStr.data(using: .utf8),
              let eData = eStr.data(using: .utf8),
              fData.count <= maxBytes,
              bData.count <= maxBytes,
              eData.count <= maxBytes else {
            return nil
        }
        return (fData, bData, eData)
    }

    /// R18-22: Single-pass N-way 3-table userdb CRDT reconciler so iCloud sync reconciles `[Host, Extension, iCloud]`
    /// atomically without premature 2-stage bounding or cross-side timestamp borrowing!
    public static func reconcileUserdbTripletsMany(
        sides: [(freq: Data?, bigrams: Data?, evo: Data?)],
        manualRestoreFromIndex: Int? = nil
    ) -> (freq: Data, bigrams: Data, evolution: Data)? {
        let maxBytes = 512 * 1024
        guard !sides.isEmpty else { return nil }
        func encodeOptJson(_ d: Data?) -> (ok: Bool, val: Any) {
            guard let data = d else { return (true, NSNull()) }
            if data.isEmpty || data.count > maxBytes || data.contains(0) { return (false, NSNull()) }
            guard let s = String(data: data, encoding: .utf8) else { return (false, NSNull()) }
            return (true, s)
        }
        var arr: [[String: Any]] = []
        arr.reserveCapacity(sides.count)
        for side in sides {
            let rf = encodeOptJson(side.freq)
            let rb = encodeOptJson(side.bigrams)
            let re = encodeOptJson(side.evo)
            guard rf.ok && rb.ok && re.ok else { return nil }
            arr.append([
                "freq_json": rf.val,
                "bigrams_json": rb.val,
                "evolution_json": re.val,
            ])
        }
        guard let payloadData = try? JSONSerialization.data(withJSONObject: arr),
              let payloadStr = String(data: payloadData, encoding: .utf8) else {
            return nil
        }
        // R19-22: Safely bounds-check and convert `manualRestoreFromIndex` without trapping on `Int.max` or out-of-range indices!
        let restoreIdx: Int32
        if let idx = manualRestoreFromIndex {
            guard sides.indices.contains(idx), let cIdx = Int32(exactly: idx) else { return nil }
            restoreIdx = cIdx
        } else {
            restoreIdx = -1
        }
        let ptr: UnsafeMutablePointer<CChar>? = payloadStr.withCString { pSides in
            xingyu_reconcile_userdb_triplets_many_json(pSides, restoreIdx)
        }
        guard let p = ptr else { return nil }
        defer { xingyu_free_string(p) }
        guard let rawData = String(cString: p).data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: rawData)) as? [String: Any],
              let fStr = obj["freq_json"] as? String,
              let bStr = obj["bigrams_json"] as? String,
              let eStr = obj["evolution_json"] as? String,
              let fData = fStr.data(using: .utf8),
              let bData = bStr.data(using: .utf8),
              let eData = eStr.data(using: .utf8),
              fData.count <= maxBytes,
              bData.count <= maxBytes,
              eData.count <= maxBytes else {
            return nil
        }
        return (fData, bData, eData)
    }

    public func testE2eeWebdav(expectedManualRev: UInt64? = nil) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "引擎未初始化"] }
        if let exp = expectedManualRev {
            return decodeJsonDict(xingyu_test_e2ee_webdav_checked(h, exp))
        }
        return decodeJsonDict(xingyu_test_e2ee_webdav(h))
    }

    public func toggleMode(_ cmd: UInt32) -> KeyResult {
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(xingyu_toggle_mode(h, cmd))
    }

    public func snapshot() -> KeyResult {
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(xingyu_get_snapshot_json(h))
    }

    public func candidateAction(
        action: String,
        schemaId: String,
        code: String,
        word: String,
        fromPos: Int,
        neighbor: String = ""
    ) -> KeyResult {
        guard let h = handle else { return KeyResult() }
        let ptr: UnsafeMutablePointer<CChar>? = action.withCString { a in
            schemaId.withCString { sc in
                code.withCString { cd in
                    word.withCString { wd in
                        neighbor.withCString { nb in
                            xingyu_candidate_action(h, a, sc, cd, wd, Int32(fromPos), nb)
                        }
                    }
                }
            }
        }
        return decodeKeyResult(ptr)
    }

    public func pickT9Syllable(_ syllable: String, schemaId: String = "wanxiang_pro") -> KeyResult {
        candidateAction(action: "t9_pick", schemaId: schemaId, code: syllable, word: "", fromPos: 1, neighbor: "")
    }

    public func commitPredictedWord(
        _ word: String,
        schemaId: String = "wanxiang_pro",
        expectedRevision: UInt64 = 0
    ) -> KeyResult {
        let revCode = expectedRevision > 0 ? "rev:\(expectedRevision)" : ""
        return candidateAction(action: "predict_commit", schemaId: schemaId, code: revCode, word: word, fromPos: 1, neighbor: "")
    }

    public func markLiteralDigitCommit() -> KeyResult {
        candidateAction(action: "literal_digit", schemaId: "", code: "", word: "", fromPos: 1, neighbor: "")
    }

    public func clearPredictions() -> KeyResult {
        candidateAction(action: "clear_predictions", schemaId: "", code: "", word: "", fromPos: 1, neighbor: "")
    }

    /// Read-only in-memory preceding-context sync for contextual next-word prediction (never persisted or learned).
    public func syncContext(_ textBefore: String) -> KeyResult {
        candidateAction(action: "sync_context", schemaId: "", code: "", word: textBefore, fromPos: 1, neighbor: "")
    }

    /// Enable continuous unpaginated candidate stream (up to 160 candidates) for native mobile infinite scrolling.
    @discardableResult
    public func setContinuousCandidates(_ enabled: Bool) -> KeyResult {
        candidateAction(action: "set_continuous_candidates", schemaId: "", code: enabled ? "1" : "0", word: "", fromPos: 1, neighbor: "")
    }

    /// IC07D: Force strict replacement of in-memory user_freq & user_bigrams from disk (no max-merge)
    /// while cancelling queued async writes, returning true ONLY when disk reload succeeded cleanly!
    @discardableResult
    public func replaceUserFreqFromDisk() -> Bool {
        guard let h = handle else { return false }
        let ptr: UnsafeMutablePointer<CChar>? = "replace_user_freq_from_disk".withCString { a in
            "".withCString { empty in
                xingyu_candidate_action(h, a, empty, empty, empty, 1, empty)
            }
        }
        let dict = decodeJsonDict(ptr)
        return (dict["ok"] as? Bool) == true
    }

    public func resolvedSkin(systemIsDark: Bool? = nil) -> ResolvedSkin {
        guard let h = handle else { return .fallback }
        let ptr: UnsafeMutablePointer<CChar>? = if let isDark = systemIsDark {
            xingyu_get_resolved_skin_for_mode_json(h, isDark ? 1 : 0)
        } else {
            xingyu_get_resolved_skin_json(h)
        }
        return Self.withCStringData(ptr, default: .fallback) { data in
            try? JSONDecoder().decode(ResolvedSkin.self, from: data)
        }
    }

    @discardableResult
    public func dropExtraDicts() -> Bool {
        guard let h = handle else { return false }
        return xingyu_drop_extra_dicts(h) == 1
    }

    public static func builtinSkins() -> [SkinPresetItem] {
        withCStringData(xingyu_get_builtin_skins_json(), default: []) { data in
            try? JSONDecoder().decode([SkinPresetItem].self, from: data)
        }
    }

    public func settingsDict() -> [String: Any] {
        guard let h = handle else { return [:] }
        return decodeJsonDict(xingyu_get_settings_json(h))
    }

    @discardableResult
    public func updateSettingsDict(_ dict: [String: Any]) -> Bool {
        guard let h = handle,
              let data = try? JSONSerialization.data(withJSONObject: dict),
              let str = String(data: data, encoding: .utf8) else {
            return false
        }
        return str.withCString { cstr in
            xingyu_update_settings_json(h, cstr) == 1
        }
    }

    /// IC07C: Validate candidate settings dictionary against exact Rust `XingYuSettings` schema & field constraints.
    public static func validateSettingsJson(_ dict: [String: Any]) -> Bool {
        guard JSONSerialization.isValidJSONObject(dict),
              let data = try? JSONSerialization.data(withJSONObject: dict),
              let str = String(data: data, encoding: .utf8) else {
            return false
        }
        return str.withCString { cstr in
            xingyu_validate_settings_json(cstr) == 1
        }
    }

    /// R20-15: Strictly validate raw JSON bytes via Rust BEFORE `JSONSerialization` can fold duplicate keys!
    public static func validateJsonObjectNoDupKeys(_ data: Data) -> Bool {
        if data.isEmpty || data.count > 1024 * 1024 || data.contains(0) { return false }
        guard let str = String(data: data, encoding: .utf8) else { return false }
        return str.withCString { cstr in
            xingyu_validate_json_object_no_dup_keys(cstr) == 1
        }
    }

    /// R26-30: Produce Rust's exact canonical syncable `XingYuSettings` JSON bytes (struct-field order,
    /// scrubbed local-only sections, expanded serde defaults) so Swift iCloud tie-breaking matches Rust E2EE 1:1!
    public static func canonicalSyncableSettingsData(_ dict: [String: Any]) -> Data? {
        guard JSONSerialization.isValidJSONObject(dict),
              let data = try? JSONSerialization.data(withJSONObject: dict),
              !data.isEmpty, data.count <= 1024 * 1024, !data.contains(0),
              let str = String(data: data, encoding: .utf8) else {
            return nil
        }
        let ptr = str.withCString { xingyu_canonical_syncable_settings_json($0) }
        guard let p = ptr else { return nil }
        defer { xingyu_free_string(p) }
        return String(cString: p).data(using: .utf8)
    }

    /// R26-29: Decode iCloud KVS `xy_userfreq_v1` (v2 envelope or legacy v1 map) strictly in pure-UTF-8 Rust
    /// without ever passing user words or tombstones through Swift's NFC/NFD-folding `[String: Any]` dictionary!
    public static func icloudDecodeUserFreqBlob(
        _ data: Data
    ) -> (freq: Data, evo: Data, clearedAtMs: Int64, updatedAtMs: Int64)? {
        let maxBytes = 512 * 1024
        guard !data.isEmpty, data.count <= maxBytes, !data.contains(0),
              let str = String(data: data, encoding: .utf8) else {
            return nil
        }
        let ptr = str.withCString { xingyu_icloud_decode_userfreq_blob_json($0) }
        guard let p = ptr else { return nil }
        defer { xingyu_free_string(p) }
        guard let rawData = String(cString: p).data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: rawData)) as? [String: Any],
              let fStr = obj["freq_json"] as? String,
              let eStr = obj["evo_json"] as? String,
              let fData = fStr.data(using: .utf8),
              let eData = eStr.data(using: .utf8),
              let clearedNum = obj["cleared_at_ms"] as? NSNumber,
              let updatedNum = obj["updated_at_ms"] as? NSNumber else {
            return nil
        }
        return (fData, eData, clearedNum.int64Value, updatedNum.int64Value)
    }

    /// R26-29: Encode reconciled `(freq, evo)` into an iCloud KVS `xy_userfreq_v1` v2 envelope strictly in
    /// pure-UTF-8 Rust (preserving 100% of raw UTF-8 `forgotten_words` & `forgotten_at_ms` without NFC/NFD folding!).
    public static func icloudEncodeUserFreqEnvelope(
        freqData: Data,
        evoData: Data,
        fallbackUpdatedAtMs: Int64 = 0,
        maxCloudEntries: Int,
        maxPayloadBytes: Int
    ) -> Data? {
        let maxBytes = 512 * 1024
        guard !freqData.isEmpty, freqData.count <= maxBytes, !freqData.contains(0),
              !evoData.isEmpty, evoData.count <= maxBytes, !evoData.contains(0),
              let fStr = String(data: freqData, encoding: .utf8),
              let eStr = String(data: evoData, encoding: .utf8),
              let cMaxEntries = Int32(exactly: maxCloudEntries),
              let cMaxBytes = Int32(exactly: maxPayloadBytes) else {
            return nil
        }
        let ptr: UnsafeMutablePointer<CChar>? = fStr.withCString { pf in
            eStr.withCString { pe in
                xingyu_icloud_encode_userfreq_envelope_json(
                    pf,
                    pe,
                    fallbackUpdatedAtMs,
                    cMaxEntries,
                    cMaxBytes
                )
            }
        }
        guard let p = ptr else { return nil }
        defer { xingyu_free_string(p) }
        return String(cString: p).data(using: .utf8)
    }

    /// IC08: Query Rust core's authoritative UTF-8 session status and active personal profile directory.
    public func activeProfileInfo() -> (hasSession: Bool, valid: Bool, profileDir: String)? {
        guard let h = handle else { return nil }
        let dict = decodeJsonDict(xingyu_active_profile_info_json(h))
        guard let hasSession = dict["has_session"] as? Bool,
              let valid = dict["valid"] as? Bool,
              let profileDir = dict["profile_dir"] as? String else {
            return nil
        }
        return (hasSession, valid, profileDir)
    }

    public func triggerAi(context: String = "") -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        let ptr = context.withCString { cstr in
            xingyu_trigger_ai(h, cstr)
        }
        return decodeJsonDict(ptr)
    }

    public func aiHealth() -> [String: Any] {
        guard let h = handle else { return ["reachable": false] }
        return decodeJsonDict(xingyu_ai_health(h))
    }

    public func activePrefsList() -> [[String: Any]] {
        guard let h = handle else { return [] }
        return Self.withCStringData(xingyu_get_active_prefs_json(h), default: []) { data in
            (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]]
        }
    }

    public func importLegacyRimePrefs(dir: String) -> Int {
        guard let h = handle else { return -1 }
        return dir.withCString { cstr in
            Int(xingyu_import_legacy_rime_prefs(h, cstr))
        }
    }

    public func exportPersonalBackupJson(platform: String) -> String? {
        guard let h = handle else { return nil }
        guard let ptr = platform.withCString({ p in xingyu_export_personal_backup_json(h, p) }) else {
            return nil
        }
        defer { xingyu_free_string(ptr) }
        return String(cString: ptr)
    }

    public func importPersonalBackupJson(_ json: String, replaceSettings: Bool = true) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "引擎未初始化"] }
        let ptr = json.withCString { cstr in
            xingyu_import_personal_backup_json(h, cstr, replaceSettings ? 1 : 0)
        }
        return decodeJsonDict(ptr)
    }

    public func syncNow() -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        return decodeJsonDict(xingyu_sync_now(h))
    }

    public func sessionDict() -> [String: Any] {
        guard let h = handle else { return ["logged_in": false] }
        return decodeJsonDict(xingyu_get_session_json(h))
    }

    public func authRegister(serverUrl: String, username: String, email: String, password: String, deviceName: String, platform: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        let ptr: UnsafeMutablePointer<CChar>? = serverUrl.withCString { u in
            username.withCString { n in
                email.withCString { e in
                    password.withCString { p in
                        deviceName.withCString { d in
                            platform.withCString { pl in
                                xingyu_auth_register(h, u, n, e, p, d, pl)
                            }
                        }
                    }
                }
            }
        }
        return decodeJsonDict(ptr)
    }

    public func authLogin(serverUrl: String, identifier: String, password: String, deviceName: String, platform: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        let ptr: UnsafeMutablePointer<CChar>? = serverUrl.withCString { u in
            identifier.withCString { id in
                password.withCString { p in
                    deviceName.withCString { d in
                        platform.withCString { pl in
                            xingyu_auth_login(h, u, id, p, d, pl)
                        }
                    }
                }
            }
        }
        return decodeJsonDict(ptr)
    }

    public func authLogout() -> Bool {
        guard let h = handle else { return false }
        return xingyu_auth_logout(h) == 1
    }

    public func setEphemeralMode(_ enabled: Bool) {
        guard let h = handle else { return }
        _ = xingyu_set_ephemeral_mode(h, enabled ? 1 : 0)
    }

    public func setMobileEnComposing(_ enabled: Bool) {
        guard let h = handle else { return }
        _ = xingyu_set_mobile_en_composing(h, enabled ? 1 : 0)
    }

    public func jaInputKana(_ kana: String) -> KeyResult {
        guard let h = handle else { return KeyResult() }
        return kana.withCString { cstr in
            decodeKeyResult(xingyu_ja_input_kana(h, cstr))
        }
    }

    public func jaToggleDakuten() -> KeyResult {
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(xingyu_ja_toggle_dakuten(h))
    }

    public struct EnUndoResult: Codable {
        public let ok: Bool
        public let deleteChars: Int
        public let restored: String
        public let revision: UInt64
        public let snapshot: CompositionSnapshot?

        enum CodingKeys: String, CodingKey {
            case ok
            case deleteChars = "delete_chars"
            case restored, revision, snapshot
        }

        public init(ok: Bool = false, deleteChars: Int = 0, restored: String = "", revision: UInt64 = 0, snapshot: CompositionSnapshot? = nil) {
            self.ok = ok
            self.deleteChars = deleteChars
            self.restored = restored
            self.revision = revision
            self.snapshot = snapshot
        }
    }

    public func enUndoAutocorrect() -> EnUndoResult {
        guard let h = handle else { return EnUndoResult() }
        guard let ptr = xingyu_en_undo_autocorrect(h) else { return EnUndoResult() }
        defer { xingyu_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8),
              let parsed = try? JSONDecoder().decode(EnUndoResult.self, from: data) else {
            return EnUndoResult()
        }
        return parsed
    }

    @discardableResult
    public func flushUserFreq() -> Bool {
        guard let h = handle else { return false }
        return xingyu_flush_user_freq(h) == 1
    }

    public func listExtraDicts() -> [[String: Any]] {
        guard let h = handle else { return [] }
        return Self.withCStringData(xingyu_list_extra_dicts_json(h), default: []) { data in
            (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]]
        }
    }

    public func installExtraDict(_ id: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = id.withCString { cstr in
            xingyu_install_extra_dict(h, cstr)
        }
        return decodeJsonDict(ptr)
    }

    public func downloadExtraDictFile(_ id: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = id.withCString { cstr in
            xingyu_download_extra_dict_file(h, cstr)
        }
        return decodeJsonDict(ptr)
    }

    public func importCustomDict(name: String, filePath: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = name.withCString { nPtr in
            filePath.withCString { pPtr in
                xingyu_import_custom_dict(h, nPtr, pPtr)
            }
        }
        return decodeJsonDict(ptr)
    }

    public func stageCustomDictFile(name: String, filePath: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = name.withCString { nPtr in
            filePath.withCString { pPtr in
                xingyu_stage_custom_dict_file(h, nPtr, pPtr)
            }
        }
        return decodeJsonDict(ptr)
    }

    public func removeExtraDict(_ id: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = id.withCString { cstr in
            xingyu_remove_extra_dict(h, cstr)
        }
        return decodeJsonDict(ptr)
    }

    public func deleteAccount() -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        return decodeJsonDict(xingyu_delete_account(h))
    }

    public func deleteAccountFor(expectedUserId: String, expectedServerUrl: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        let ptr: UnsafeMutablePointer<CChar>? = expectedUserId.withCString { uid in
            expectedServerUrl.withCString { srv in
                xingyu_delete_account_for(h, uid, srv)
            }
        }
        return decodeJsonDict(ptr)
    }

    public func localAiStatus() -> [String: Any] {
        guard let h = handle else { return [:] }
        return decodeJsonDict(xingyu_local_ai_status_json(h))
    }

    public func localAiDeploy(modelId: String, mirrorMode: String = "auto", gpuMode: String = "auto") -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = modelId.withCString { mPtr in
            mirrorMode.withCString { mirPtr in
                gpuMode.withCString { gPtr in
                    xingyu_local_ai_deploy_json(h, mPtr, mirPtr, gPtr)
                }
            }
        }
        return decodeJsonDict(ptr)
    }

    public func localAiCancel() {
        _ = xingyu_local_ai_cancel()
    }

    public func localAiStop() -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        return decodeJsonDict(xingyu_local_ai_stop_json(h))
    }

    public func localAiDeleteModel(_ modelId: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = modelId.withCString { cstr in
            xingyu_local_ai_delete_model_json(h, cstr)
        }
        return decodeJsonDict(ptr)
    }

    public func localAiUninstallRuntime() -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        return decodeJsonDict(xingyu_local_ai_uninstall_runtime_json(h))
    }

    public func localAiQuickTest(_ sampleInput: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = sampleInput.withCString { cstr in
            xingyu_local_ai_quick_test_json(h, cstr)
        }
        return decodeJsonDict(ptr)
    }

    // MARK: - Dual-Track Offline Voice-to-Text FFI

    public func voiceStatus() -> [String: Any] {
        guard let h = handle else { return [:] }
        return decodeJsonDict(xingyu_voice_status_json(h))
    }

    public func voiceDeployModel(modelId: String, downloadSource: String = "auto", gpuMode: String = "auto") -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = modelId.withCString { mPtr in
            downloadSource.withCString { sPtr in
                gpuMode.withCString { gPtr in
                    xingyu_voice_deploy_model_json(h, mPtr, sPtr, gPtr)
                }
            }
        }
        return decodeJsonDict(ptr)
    }

    public func voiceCancelDownload(taskId: UInt64 = 0) {
        _ = xingyu_voice_cancel_download(taskId)
    }

    public func voiceDeleteModel(_ modelId: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = modelId.withCString { cstr in
            xingyu_voice_delete_model_json(h, cstr)
        }
        return decodeJsonDict(ptr)
    }

    public func voiceUninstallRuntime() -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        return decodeJsonDict(xingyu_voice_uninstall_runtime_json(h))
    }

    public func voiceStopServer() -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        return decodeJsonDict(xingyu_voice_stop_server_json(h))
    }

    public func voiceStartCapture(track: String, activeLangHint: String = "", isTraditional: Int32 = -1) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = track.withCString { tPtr in
            activeLangHint.withCString { lPtr in
                xingyu_voice_start_capture_json(h, tPtr, lPtr, isTraditional)
            }
        }
        return decodeJsonDict(ptr)
    }

    public func voiceStopAndTranscribe(captureId: UInt64 = 0) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        return decodeJsonDict(xingyu_voice_stop_and_transcribe_capture_json(h, captureId))
    }

    public func voiceCancelCapture(captureId: UInt64 = 0) {
        guard let h = handle else { return }
        _ = xingyu_voice_cancel_capture_for_handle(h, captureId)
    }

    public func voicePollHud() -> [String: Any] {
        decodeJsonDict(xingyu_voice_poll_hud_json())
    }

    public func voiceSetVariantOverride(_ variant: String) -> [String: Any] {
        let ptr = variant.withCString { cstr in
            xingyu_voice_set_variant_override_json(cstr)
        }
        return decodeJsonDict(ptr)
    }

    public func voiceStartLanRelay() -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        return decodeJsonDict(xingyu_voice_start_lan_relay_json(h))
    }

    public func voiceStopLanRelay() -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        return decodeJsonDict(xingyu_voice_stop_lan_relay_json(h))
    }

    // MARK: - Unified Auto-Update & Asset Update FFI

    public func autoUpdateStatusDict() -> [String: Any] {
        guard let h = handle else { return [:] }
        return decodeJsonDict(xingyu_auto_update_status_json(h))
    }

    @discardableResult
    public func recordAppUpdateChecked() -> Bool {
        guard let h = handle else { return false }
        return xingyu_record_app_update_checked(h) == 1
    }

    public func updateInstalledExtraDicts(onlyIdsCsv: String = "") -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let ptr = onlyIdsCsv.withCString { cstr in
            xingyu_update_installed_extra_dicts_json(h, cstr)
        }
        return decodeJsonDict(ptr)
    }

    public func updateInstalledModels() -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        return decodeJsonDict(xingyu_update_installed_models_json(h))
    }
}
