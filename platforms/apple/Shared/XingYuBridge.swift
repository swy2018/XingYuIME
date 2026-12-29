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
    public let isTraditional: Bool
    public let isJaMode: Bool
    public let preedit: String
    public let rawInput: String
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
    public let aiLoading: Bool
    public let aiStatus: String

    enum CodingKeys: String, CodingKey {
        case schemaId = "schema_id"
        case modeBadge = "mode_badge"
        case isComposing = "is_composing"
        case isAsciiMode = "is_ascii_mode"
        case isAsciiPunct = "is_ascii_punct"
        case isTraditional = "is_traditional"
        case isJaMode = "is_ja_mode"
        case preedit
        case rawInput = "raw_input"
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
        self.isTraditional = try c.decode(Bool.self, forKey: .isTraditional)
        self.isJaMode = try c.decode(Bool.self, forKey: .isJaMode)
        self.preedit = try c.decode(String.self, forKey: .preedit)
        self.rawInput = try c.decode(String.self, forKey: .rawInput)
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
    public let fillStyle: String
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
    public let highlightStyle: String
    public let cornerRadius: Double
    public let highlightRadius: Double
    public let borderWidth: Double
    public let panelOpacity: Double

    // B14B: Rust ResolvedSkin serializes "skin_id" (not "id")
    enum CodingKeys: String, CodingKey {
        case id = "skin_id"
        case name
        case fillStyle = "fill_style"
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
        case highlightStyle = "highlight_style"
        case cornerRadius = "corner_radius"
        case highlightRadius = "highlight_radius"
        case borderWidth = "border_width"
        case panelOpacity = "panel_opacity"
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
    public let accentBadgeBg: Color
    public let keyboardShellBg: Color
    public let keyCapNormal: Color
    public let keyCapSpecial: Color

    public init(skin: ResolvedSkin) {
        self.skin = skin
        let dark = skin.isDark
        self.isDark = dark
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
        self.accentColor = HexColor.swiftUI(skin.accentColor)
        self.accentBadgeBg = HexColor.swiftUI(skin.accentColor, opacityMultiplier: 0.14)
        self.keyboardShellBg = dark
            ? opaqueBg.opacity(0.95)
            : Color(.sRGB, red: 0.84, green: 0.86, blue: 0.90, opacity: 1.0)
        self.keyCapNormal = dark ? Color.white.opacity(0.22) : Color.white
        self.keyCapSpecial = dark
            ? Color.white.opacity(0.14)
            : Color(.sRGB, red: 0.72, green: 0.76, blue: 0.82, opacity: 1.0)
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

    public init(dataDir: URL) {
        self.dataDir = dataDir
        try? FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
        let opened = dataDir.path.withCString { cstr in
            xingyu_open(cstr)
        }
        self.handle = opened
        if let h = opened {
            let id = WakeRegistry.register(self)
            self.wakeId = id
            xingyu_set_wake_callback(h, xingYuWakeTrampoline, UnsafeMutableRawPointer(bitPattern: id))
        }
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
}
