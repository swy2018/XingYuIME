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
        self.aiLoading = (try? c.decode(Bool.self, forKey: .aiLoading)) ?? false
        self.aiStatus = (try? c.decode(String.self, forKey: .aiStatus)) ?? ""
    }
}

public struct KeyResult: Codable {
    public let handled: Bool
    public let commit: String?
    public let revision: UInt64
    public let snapshot: CompositionSnapshot?

    enum CodingKeys: String, CodingKey {
        case handled, commit, revision, snapshot
    }

    public init(handled: Bool = false, commit: String? = nil, revision: UInt64 = 0, snapshot: CompositionSnapshot? = nil) {
        self.handled = handled
        self.commit = commit
        self.revision = revision
        self.snapshot = snapshot
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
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
    public static func rgba(from hex: String) -> (Double, Double, Double, Double) {
        var s = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        if s.hasPrefix("#") { s.removeFirst() }
        var val: UInt64 = 0
        guard Scanner(string: s).scanHexInt64(&val) else { return (0.97, 0.98, 0.99, 1.0) }
        if s.count == 8 {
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
    /// Grapheme-cluster safe first character (respects emoji & national flags like 🇹🇼, P0-08).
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
    private let lock = NSLock()
    private var handle: OpaquePointer?
    private var wakeId: UInt = 0
    public let dataDir: URL
    public var onAsyncStateUpdate: ((UInt64) -> Void)?

    public init(dataDir: URL) {
        self.dataDir = dataDir
        try? FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
        self.handle = dataDir.path.withCString { cstr in
            xingyu_open(cstr)
        }
        if let h = self.handle {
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
        lock.lock()
        let h = handle
        handle = nil
        lock.unlock()
        if let h = h {
            xingyu_set_wake_callback(h, nil, nil)
            xingyu_close(h)
        }
    }

    fileprivate func handleAsyncWake(revision: UInt64) {
        onAsyncStateUpdate?(revision)
    }

    private func consumeCString(_ ptr: UnsafeMutablePointer<CChar>?) -> String {
        guard let ptr = ptr else { return "{}" }
        defer { xingyu_free_string(ptr) }
        return String(cString: ptr)
    }

    private func decodeKeyResult(_ json: String) -> KeyResult {
        guard let data = json.data(using: .utf8),
              let parsed = try? JSONDecoder().decode(KeyResult.self, from: data) else {
            return KeyResult()
        }
        return parsed
    }

    public func reloadSettings() -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return false }
        return xingyu_reload_settings(h) == 1
    }

    public func clearComposition() {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return }
        _ = xingyu_clear_composition(h)
    }

    public func focusApp(_ bundleOrProcessName: String) -> KeyResult {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return KeyResult() }
        let json = bundleOrProcessName.withCString { cstr in
            consumeCString(xingyu_focus_app(h, cstr))
        }
        return decodeKeyResult(json)
    }

    public func processKey(keycode: Int32, mask: Int32 = 0, sensitive: Bool = false) -> KeyResult {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return KeyResult() }
        let json = consumeCString(xingyu_process_key_ex(h, keycode, mask, sensitive ? 1 : 0))
        return decodeKeyResult(json)
    }

    public func selectCandidate(index: Int, revision: UInt64 = 0) -> KeyResult {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return KeyResult() }
        let json = consumeCString(xingyu_select_candidate_rev(h, Int32(index), revision))
        return decodeKeyResult(json)
    }

    public func shiftTap() -> KeyResult {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(consumeCString(xingyu_shift_tap(h)))
    }

    public func toggleMode(_ cmd: UInt32) -> KeyResult {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(consumeCString(xingyu_toggle_mode(h, cmd)))
    }

    public func snapshot() -> KeyResult {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return KeyResult() }
        return decodeKeyResult(consumeCString(xingyu_get_snapshot_json(h)))
    }

    public func candidateAction(
        action: String,
        schemaId: String,
        code: String,
        word: String,
        fromPos: Int,
        neighbor: String = ""
    ) -> KeyResult {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return KeyResult() }
        let json: String = action.withCString { a in
            schemaId.withCString { sc in
                code.withCString { cd in
                    word.withCString { wd in
                        neighbor.withCString { nb in
                            consumeCString(xingyu_candidate_action(h, a, sc, cd, wd, Int32(fromPos), nb))
                        }
                    }
                }
            }
        }
        return decodeKeyResult(json)
    }

    public func resolvedSkin() -> ResolvedSkin {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return .fallback }
        let json = consumeCString(xingyu_get_resolved_skin_json(h))
        guard let data = json.data(using: .utf8),
              let parsed = try? JSONDecoder().decode(ResolvedSkin.self, from: data) else {
            return .fallback
        }
        return parsed
    }

    public static func builtinSkins() -> [SkinPresetItem] {
        guard let ptr = xingyu_get_builtin_skins_json() else { return [] }
        defer { xingyu_free_string(ptr) }
        let json = String(cString: ptr)
        guard let data = json.data(using: .utf8),
              let list = try? JSONDecoder().decode([SkinPresetItem].self, from: data) else {
            return []
        }
        return list
    }

    public func settingsDict() -> [String: Any] {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return [:] }
        let json = consumeCString(xingyu_get_settings_json(h))
        guard let data = json.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return [:]
        }
        return obj
    }

    @discardableResult
    public func updateSettingsDict(_ dict: [String: Any]) -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle,
              let data = try? JSONSerialization.data(withJSONObject: dict),
              let str = String(data: data, encoding: .utf8) else {
            return false
        }
        return str.withCString { cstr in
            xingyu_update_settings_json(h, cstr) == 1
        }
    }

    public func triggerAi(context: String = "") -> [String: Any] {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return ["ok": false] }
        let json = context.withCString { cstr in
            consumeCString(xingyu_trigger_ai(h, cstr))
        }
        return parseJsonDict(json)
    }

    public func aiHealth() -> [String: Any] {
        // Note: Rust xingyu_ai_health releases internal core mutex before network probe
        guard let h = handle else { return ["reachable": false] }
        return parseJsonDict(consumeCString(xingyu_ai_health(h)))
    }

    public func syncNow() -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        return parseJsonDict(consumeCString(xingyu_sync_now(h)))
    }

    public func sessionDict() -> [String: Any] {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return ["logged_in": false] }
        return parseJsonDict(consumeCString(xingyu_get_session_json(h)))
    }

    public func authRegister(serverUrl: String, username: String, email: String, password: String, deviceName: String, platform: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        let json: String = serverUrl.withCString { u in
            username.withCString { n in
                email.withCString { e in
                    password.withCString { p in
                        deviceName.withCString { d in
                            platform.withCString { pl in
                                consumeCString(xingyu_auth_register(h, u, n, e, p, d, pl))
                            }
                        }
                    }
                }
            }
        }
        return parseJsonDict(json)
    }

    public func authLogin(serverUrl: String, identifier: String, password: String, deviceName: String, platform: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        let json: String = serverUrl.withCString { u in
            identifier.withCString { id in
                password.withCString { p in
                    deviceName.withCString { d in
                        platform.withCString { pl in
                            consumeCString(xingyu_auth_login(h, u, id, p, d, pl))
                        }
                    }
                }
            }
        }
        return parseJsonDict(json)
    }

    public func authLogout() -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return false }
        return xingyu_auth_logout(h) == 1
    }

    public func setEphemeralMode(_ enabled: Bool) {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return }
        _ = xingyu_set_ephemeral_mode(h, enabled ? 1 : 0)
    }

    @discardableResult
    public func flushUserFreq() -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return false }
        return xingyu_flush_user_freq(h) == 1
    }

    public func listExtraDicts() -> [[String: Any]] {
        lock.lock(); defer { lock.unlock() }
        guard let h = handle else { return [] }
        let json = consumeCString(xingyu_list_extra_dicts_json(h))
        guard let data = json.data(using: .utf8),
              let arr = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else {
            return []
        }
        return arr
    }

    public func installExtraDict(_ id: String) -> [String: Any] {
        // Network download runs outside Swift lock; Rust FFI HandleSlot synchronizes safely
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let json = id.withCString { cstr in
            consumeCString(xingyu_install_extra_dict(h, cstr))
        }
        return parseJsonDict(json)
    }

    public func removeExtraDict(_ id: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false, "error": "Engine unavailable"] }
        let json = id.withCString { cstr in
            consumeCString(xingyu_remove_extra_dict(h, cstr))
        }
        return parseJsonDict(json)
    }

    public func deleteAccount() -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        return parseJsonDict(consumeCString(xingyu_delete_account(h)))
    }

    public func deleteAccountFor(expectedUserId: String, expectedServerUrl: String) -> [String: Any] {
        guard let h = handle else { return ["ok": false] }
        let json: String = expectedUserId.withCString { uid in
            expectedServerUrl.withCString { srv in
                consumeCString(xingyu_delete_account_for(h, uid, srv))
            }
        }
        return parseJsonDict(json)
    }

    private func parseJsonDict(_ json: String) -> [String: Any] {
        guard let data = json.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return [:]
        }
        return obj
    }
}
