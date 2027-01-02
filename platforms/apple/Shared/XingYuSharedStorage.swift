import CryptoKit
import Darwin
import Foundation

/// App Store Guideline & iOS Sandbox compliant storage coordinator (P0-01 / P0-09).
/// - PRIV01-C: Uses CryptoKit SHA256 matching Rust `profile_key_for_session` bit-for-bit (`acct_<sha256_first_16_hex>`).
/// - PRIV01-D: Isolates extension-side private `candidate_prefs.json` & `builtin_user_freq.json` per `profile_key`
///   via `profile_cache/<profile_key>/` so switching accounts NEVER merges Account A's data into Account B!
/// - B13/B16A: Publishes ONE atomic versioned `host_snapshot.json` envelope serialized under `publishLock`;
///   `syncReadOnlySnapshotFromHost(into:force:)` returns `Bool` and invalidates stale cached envelope on forced failure.
/// - B15B: Validates every `candidate_prefs.json` record strictly against Rust's `#[serde(tag="kind", content="slot")]`
///   `PrefOp` format (`Pin(1...999)` / `Delete` / `Cleared`) and `builtin_user_freq.json` (4,000-entry deterministic cap).
/// - NEW-SYNC01/02: Deletes shared `builtin_user_freq.json` ONLY when `sync_userdb` explicitly parses as boolean `false`,
///   and re-verifies live Host authorization inside coordinated transactions.
public final class XingYuSharedStorage {
    public struct HostMeta {
        public let known: Bool
        public let aiRequiresToken: Bool
        public let syncUserdb: Bool
        public let profileKey: String
        public let userdbResetGen: Int64

        public init(known: Bool, aiRequiresToken: Bool, syncUserdb: Bool, profileKey: String, userdbResetGen: Int64 = 0) {
            self.known = known
            self.aiRequiresToken = aiRequiresToken
            self.syncUserdb = syncUserdb
            self.profileKey = profileKey
            self.userdbResetGen = userdbResetGen
        }
    }

    public enum HostSyncOutcome {
        case synced
        case noHostSnapshotYet
        case failed
    }

    public enum MarkerBindResult {
        case ok
        case failedRolledBack
        case failedRecoveryBroken
    }

    public enum PublishSnapshotResult: Equatable {
        case ok
        case revoked(rolledBack: Bool)
        case failed(rolledBack: Bool)
    }

    /// IC02C + IC07B: Exact reverse-rollback handle for a committed Host -> App Group publish,
    /// cleaning up temporary APFS clone backups automatically when discarded or rolled back.
    public final class PublishRollbackHandle {
        private let rollbackFn: () -> Bool
        private let cleanupFn: () -> Void
        private var consumed = false

        init(rollback: @escaping () -> Bool, cleanup: @escaping () -> Void) {
            self.rollbackFn = rollback
            self.cleanupFn = cleanup
        }

        @discardableResult
        public func rollback() -> Bool {
            guard !consumed else { return true }
            consumed = true
            let ok = rollbackFn()
            cleanupFn()
            return ok
        }

        deinit {
            if !consumed {
                cleanupFn()
            }
        }
    }

    /// Cross-process App Group transaction lock file serialized via a single outer `NSFileCoordinator`
    /// (preventing cross-file torn reads/writes and avoiding nested `NSFileCoordinator` deadlocks on iOS).
    private static func ensureAppGroupTxLock(in groupDir: URL) -> URL? {
        let url = groupDir.appendingPathComponent(".xy_appgroup_tx.lock")
        let fm = FileManager.default
        if !fm.fileExists(atPath: url.path) {
            do {
                try Data().write(to: url, options: .atomic)
            } catch {
                if !fm.fileExists(atPath: url.path) {
                    return nil
                }
            }
        }
        return url
    }

    private enum BoundedReadResult {
        case missing
        case ok(Data)
        case failed

        var isMissing: Bool {
            if case .missing = self { return true }
            return false
        }

        var isFailed: Bool {
            if case .failed = self { return true }
            return false
        }
    }

    public static let defaultAppGroupId: String = {
        if let configured = Bundle.main.object(forInfoDictionaryKey: "XingYuAppGroupIdentifier") as? String,
           !configured.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return configured
        }
        return "group.com.xingyuime.shared"
    }()

    public static func privateDataDirectory() -> URL {
        let fm = FileManager.default
        let base = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fm.temporaryDirectory
        let dir = base.appendingPathComponent("XingYuIME", isDirectory: true)
        try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    public static func appGroupDataDirectory() -> URL? {
        let fm = FileManager.default
        guard let container = fm.containerURL(forSecurityApplicationGroupIdentifier: defaultAppGroupId) else {
            return nil
        }
        let dir = container.appendingPathComponent("XingYuIME", isDirectory: true)
        try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    public static func hostPrimaryDirectory() -> URL {
        return privateDataDirectory()
    }

    public static func extensionPrimaryDirectory() -> URL {
        // AP-02: Never touch App Group synchronously during cold viewDidLoad or without Full Access.
        return privateDataDirectory()
    }

    private static let maxSnapshotBytes: Int = 8 * 1024 * 1024
    private static let maxUserFreqBytes: Int = 512 * 1024
    private static let maxUserFreqEntries: Int = 4000
    private static let maxUserFreqKeyBytes: Int = 64
    private static let maxUserBigramsEntries: Int = 3000
    // R3-25: Match Rust `bg.len() <= 136` (`lang\t` <= 9B + two 64B words + `\t` = 138B max, 136B cap).
    private static let maxUserBigramKeyBytes: Int = 136

    /// R3-19 + R3-25: Extract real `(prev, next)` words from BOTH Rust 3-field (`lang\tprev\tnext`)
    /// and legacy 2-field (`prev\tnext`) bigram keys.
    /// R11-10 + R12-04 + R12-05: Shared canonical bigram key normalizer matching Rust `evolution::normalize_bigram_key`
    /// byte-for-byte: rejects empty, >136B, ANY control scalar except `\t` (matching Rust `char::is_control() && c != '\t'`),
    /// unknown namespaces, and sensitive words on either side; upgrades legacy 2-field `prev\tnext` -> `cn/ja\tprev\tnext`.
    public static func normalizeCanonicalBigramKey(_ raw: String) -> String? {
        if raw.isEmpty || raw.utf8.count > 136 { return nil }
        for s in raw.unicodeScalars {
            let v = s.value
            if v != 0x09 && (v < 0x20 || v == 0x7F || (v >= 0x80 && v <= 0x9F)) {
                return nil
            }
        }
        let parts = raw.split(separator: "\t", omittingEmptySubsequences: false)
        if parts.count == 3 {
            let lang = String(parts[0])
            let p0 = String(parts[1])
            let p1 = String(parts[2])
            guard (lang == "cn" || lang == "ja"),
                  !p0.isEmpty, p0.utf8.count <= maxUserFreqKeyBytes,
                  !p1.isEmpty, p1.utf8.count <= maxUserFreqKeyBytes,
                  !XingYuEngine.isSensitiveWord(p0),
                  !XingYuEngine.isSensitiveWord(p1) else {
                return nil
            }
            return raw
        } else if parts.count == 2 {
            let p0 = String(parts[0])
            let p1 = String(parts[1])
            guard !p0.isEmpty, p0.utf8.count <= maxUserFreqKeyBytes,
                  !p1.isEmpty, p1.utf8.count <= maxUserFreqKeyBytes,
                  !XingYuEngine.isSensitiveWord(p0),
                  !XingYuEngine.isSensitiveWord(p1) else {
                return nil
            }
            let isJa = (p0 + p1).unicodeScalars.contains { $0.value >= 0x3040 && $0.value <= 0x30FF }
            let norm = "\(isJa ? "ja" : "cn")\t\(p0)\t\(p1)"
            return norm.utf8.count <= 136 ? norm : nil
        }
        return nil
    }

    public static func isSafeEvolutionWordKey(_ word: String) -> Bool {
        if word.isEmpty || word.utf8.count > maxUserFreqKeyBytes { return false }
        for s in word.unicodeScalars {
            let v = s.value
            if v < 0x20 || v == 0x7F || (v >= 0x80 && v <= 0x9F) {
                return false
            }
        }
        return !XingYuEngine.isSensitiveWord(word)
    }

    /// R13-03 + R14-08 + R14-09 + R15-01 + R15-02: Normalize & validate OS app identifier matching Rust
    /// `evolution::normalize_app_key` byte-for-byte:
    /// 1) Validate RAW untrimmed input FIRST (rejecting control chars incl. `\t`/`\n`, `://`, and `?`/`#`/`@`/`=`);
    /// 2) Trim Unicode whitespace via `unicodeScalars` (`properties.isWhitespace`);
    /// 3) Split on Unicode scalar `U+002F` (`/`) or `U+005C` (`\`) so extended grapheme clusters like
    ///    `"dir\u{0600}/Code.exe"` split identically to Rust `rsplit`;
    /// 4) Validate raw ASCII bytes (`0-9`, `A-Z`, `a-z`, `.`, `_`, `-`) BEFORE ASCII-only lowercasing!
    private static func normalizeAppIdKey(_ raw: String) -> String? {
        if raw.contains("://") { return nil }
        for s in raw.unicodeScalars {
            let v = s.value
            if v < 0x20 || v == 0x7F || (v >= 0x80 && v <= 0x9F)
                || v == 0x3F || v == 0x23 || v == 0x40 || v == 0x3D { // ?, #, @, =
                return nil
            }
        }
        func trimUnicodeWhitespaceScalars(_ view: Substring.UnicodeScalarView) -> Substring.UnicodeScalarView {
            var start = view.startIndex
            var end = view.endIndex
            while start < end && view[start].properties.isWhitespace {
                start = view.index(after: start)
            }
            while end > start {
                let prev = view.index(before: end)
                if view[prev].properties.isWhitespace {
                    end = prev
                } else {
                    break
                }
            }
            return view[start..<end]
        }
        let trimmedScalars = trimUnicodeWhitespaceScalars(raw[...].unicodeScalars)
        if trimmedScalars.isEmpty { return nil }
        var sepAfter = trimmedScalars.startIndex
        var idx = trimmedScalars.startIndex
        while idx < trimmedScalars.endIndex {
            let v = trimmedScalars[idx].value
            let next = trimmedScalars.index(after: idx)
            if v == 0x2F || v == 0x5C { // '/' or '\\'
                sepAfter = next
            }
            idx = next
        }
        let baseScalars = trimUnicodeWhitespaceScalars(trimmedScalars[sepAfter..<trimmedScalars.endIndex])
        if baseScalars.isEmpty { return nil }
        let baseRaw = String(baseScalars)
        if baseRaw.utf8.count > 64 { return nil }
        var lowerBytes: [UInt8] = []
        lowerBytes.reserveCapacity(baseRaw.utf8.count)
        for b in baseRaw.utf8 {
            let isDigit = (b >= 0x30 && b <= 0x39)
            let isUpper = (b >= 0x41 && b <= 0x5A)
            let isLower = (b >= 0x61 && b <= 0x7A)
            if isUpper {
                lowerBytes.append(b + 0x20)
            } else if isDigit || isLower || b == 0x2E || b == 0x5F || b == 0x2D {
                lowerBytes.append(b)
            } else {
                return nil
            }
        }
        return String(bytes: lowerBytes, encoding: .ascii)
    }

    private static func isSafeEvolutionOuterKey(_ key: String) -> Bool {
        if key.isEmpty || key.utf8.count > 128 { return false }
        for s in key.unicodeScalars {
            let v = s.value
            if v < 0x20 || v == 0x7F || (v >= 0x80 && v <= 0x9F) {
                return false
            }
        }
        return !XingYuEngine.isSensitiveWord(key)
    }

    public static func bigramKeyWords(_ key: String) -> (String, String)? {
        let parts = key.split(separator: "\t", omittingEmptySubsequences: false)
        if parts.count == 3 {
            let lang = parts[0]
            let w0 = parts[1]
            let w1 = parts[2]
            guard !lang.isEmpty, lang.utf8.count <= 8,
                  lang.unicodeScalars.allSatisfy({ s in
                      (s.value >= 0x30 && s.value <= 0x39)
                          || (s.value >= 0x41 && s.value <= 0x5A)
                          || (s.value >= 0x61 && s.value <= 0x7A)
                          || s.value == 0x5F
                  }),
                  !w0.isEmpty, w0.utf8.count <= maxUserFreqKeyBytes,
                  !w1.isEmpty, w1.utf8.count <= maxUserFreqKeyBytes else {
                return nil
            }
            return (String(w0), String(w1))
        } else if parts.count == 2 {
            let w0 = parts[0]
            let w1 = parts[1]
            guard !w0.isEmpty, w0.utf8.count <= maxUserFreqKeyBytes,
                  !w1.isEmpty, w1.utf8.count <= maxUserFreqKeyBytes else {
                return nil
            }
            return (String(w0), String(w1))
        }
        return nil
    }

    public static func isValidBigramKey(_ key: String) -> Bool {
        guard !key.isEmpty, key.utf8.count <= maxUserBigramKeyBytes else { return false }
        return bigramKeyWords(key) != nil
    }

    public static func bigramKeyMatchesWord(_ key: String, word: String) -> Bool {
        guard let (w0, w1) = bigramKeyWords(key) else { return false }
        return w0 == word || w1 == word
    }
    private static let maxExtraDictBytes: Int = 80 * 1024 * 1024
    // AP-01 + A03: Cap BOTH per-dict and aggregate extra dicts synced into iOS Keyboard Extension to stay safely below Jetsam (~48-64 MB).
    private static let maxExtensionExtraDictBytes: Int = 4 * 1024 * 1024
    private static let maxExtensionTotalExtraDictBytes: Int = 4 * 1024 * 1024
    private static let officialExtraDictIds: Set<String> = [
        "huaxue", "yixue", "yaopin", "wuzhong", "shici", "fangyan", "taifeng",
        "mingren", "yiren", "diming",
        "zhwiki", "zhwiktionary", "web_slang",
        "thuocl_it", "thuocl_caijing", "thuocl_law", "thuocl_chengyu",
        "thuocl_lishi", "thuocl_diming", "thuocl_food", "thuocl_car",
        "thuocl_animal", "thuocl_medical",
    ]

    public static func isValidExtraDictId(_ id: String) -> Bool {
        if officialExtraDictIds.contains(id) { return true }
        guard id.hasPrefix("custom_") else { return false }
        let suffix = id.dropFirst("custom_".count)
        guard !suffix.isEmpty, suffix.count <= 48 else { return false }
        return suffix.unicodeScalars.allSatisfy { s in
            (s.value >= 0x61 && s.value <= 0x7A)
                || (s.value >= 0x30 && s.value <= 0x39)
                || s.value == 0x5F
        }
    }

    /// Unified missing-file check handling iOS/macOS `FileHandle` (`NSFileNoSuchFileError` = 4),
    /// `Data`/`FileManager` (`NSFileReadNoSuchFileError` = 260), direct POSIX `ENOENT`, and `NSUnderlyingErrorKey`.
    public static func isFileNotFoundError(_ error: Error) -> Bool {
        var current: NSError? = error as NSError
        var depth = 0
        while let err = current, depth < 4 {
            if err.domain == NSCocoaErrorDomain
                && (err.code == NSFileNoSuchFileError || err.code == NSFileReadNoSuchFileError) {
                return true
            }
            if err.domain == NSPOSIXErrorDomain && err.code == Int(ENOENT) {
                return true
            }
            current = err.userInfo[NSUnderlyingErrorKey] as? NSError
            depth += 1
        }
        return false
    }

    /// APL01: Distinguish genuine missing directory (`ENOENT`) from real I/O enumeration failure (returns `nil`).
    private static func discoverExtraDictIds(in dirs: [URL], fm: FileManager) -> [String]? {
        var ids = officialExtraDictIds
        for dir in dirs {
            do {
                let names = try fm.contentsOfDirectory(atPath: dir.path)
                for name in names where name.hasSuffix(".dict.yaml") {
                    let stem = String(name.dropLast(".dict.yaml".count))
                    if isValidExtraDictId(stem) {
                        ids.insert(stem)
                    }
                }
            } catch {
                if !isFileNotFoundError(error) {
                    return nil
                }
            }
        }
        return ids.sorted()
    }

    /// APL01 + APL06: Distinguish regular file (`.present`), missing (`ENOENT` -> `.missing`), and
    /// real errors OR non-regular entries (symlinks, FIFOs, directories, devices -> `.error`) so
    /// symlinks are NEVER followed, FIFOs NEVER block, and directories are NEVER recursively deleted!
    private enum FilePresence {
        case present
        case missing
        case error
    }

    private static func probeFilePresence(at url: URL) -> FilePresence {
        var st = stat()
        if lstat(url.path, &st) == 0 {
            return ((st.st_mode & S_IFMT) == S_IFREG) ? .present : .error
        }
        return (errno == ENOENT) ? .missing : .error
    }

    /// APL02 + APL06: Atomic `O_RDONLY | O_NOFOLLOW | O_NONBLOCK` + `fstat(fd)` regular-file validation
    /// reading `(size, mtime, head512)` on the EXACT opened FD so symlinks/FIFOs never sneak in or block!
    private static func fileContentFingerprint(at url: URL) -> (size: Int, mtime: TimeInterval, head: Data)? {
        let fd = Darwin.open(url.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else { return nil }
        defer { Darwin.close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0,
              (st.st_mode & S_IFMT) == S_IFREG,
              st.st_size >= 0,
              st.st_size <= Int64(Int.max) else {
            return nil
        }
        let mtime = TimeInterval(st.st_mtimespec.tv_sec) + TimeInterval(st.st_mtimespec.tv_nsec) / 1_000_000_000.0
        var buf = [UInt8](repeating: 0, count: 512)
        var filled = 0
        while filled < buf.count {
            let n = buf.withUnsafeMutableBytes { raw -> Int in
                guard let base = raw.baseAddress else { return -1 }
                return Darwin.read(fd, base.advanced(by: filled), raw.count - filled)
            }
            if n > 0 {
                filled += n
            } else if n == 0 {
                break
            } else if errno == EINTR {
                continue
            } else {
                return nil
            }
        }
        return (Int(st.st_size), mtime, Data(buf.prefix(filled)))
    }

    /// APL04: Reclaim orphaned `.xy_ext_stage_*` / `.xy_ext_bak_*` dirs left behind if prior process was killed mid-sync.
    private static func reclaimOrphanedExtTempDirs(in privateDir: URL, excluding: Set<String>, fm: FileManager) {
        guard let names = try? fm.contentsOfDirectory(atPath: privateDir.path) else { return }
        for name in names {
            if excluding.contains(name) { continue }
            if name.hasPrefix(".xy_ext_stage_") || name.hasPrefix(".xy_ext_bak_") {
                try? fm.removeItem(at: privateDir.appendingPathComponent(name))
            }
        }
    }

    private static let activePublishBackupLock = NSLock()
    private static var activePublishBackupDirs: Set<String> = []

    /// APL04: Reclaim orphaned `.xy_pub_bak_*` dirs left behind if Host was killed mid-publish.
    private static func reclaimOrphanedPublishBackupDirs(in groupDir: URL, fm: FileManager) {
        activePublishBackupLock.lock()
        let active = activePublishBackupDirs
        activePublishBackupLock.unlock()
        guard let names = try? fm.contentsOfDirectory(atPath: groupDir.path) else { return }
        for name in names where name.hasPrefix(".xy_pub_bak_") && !active.contains(name) {
            try? fm.removeItem(at: groupDir.appendingPathComponent(name))
        }
    }
    private static var lastSyncGroupFpByDir: [String: (envMtime: TimeInterval, extraMod: TimeInterval, profMod: TimeInterval, profileKey: String)] = [:]
    // B16A: Tracks privateDirs whose cached `host_snapshot.json` was invalidated by a failed sync,
    // guaranteeing `readHostMeta` returns `known: false` even if OS deletion of `dstEnv` fails!
    private static var invalidatedEnvDirs: Set<String> = []
    // AP03-R3-01: Dedicated tiny lock for main-thread `readHostMeta` cache so it NEVER stalls on `extensionStorageLock`
    // while background coordinated App Group I/O is running!
    private static let metaCacheLock = NSLock()
    private static var cachedHostMetaByDir: [String: HostMeta] = [:]
    private static var metaCacheGenByDir: [String: UInt64] = [:]
    // AG01C-02: Tracks privateDirs currently writing `host_snapshot.json` before final authorization check & commit
    // (including same-profile syncs that create no `profile_switch.journal`), blocking cold `readHostMeta` reads!
    private static var pendingMetaPublishDirs: Set<String> = []
    // PRIV01-D2 + B16A: Single mutex serializing ALL extension-side profile switching, recovery,
    // snapshot syncing, throttle timestamp updates, and mirroring on `privateDir`.
    private static let extensionStorageLock = NSLock()
    // NEW-SYNC02: Serialize full Host publish transactions so background sync & foreground toggles never race!
    private static let publishLock = NSLock()

    /// IC08: Explicit Host profile resolution distinguishing valid local/account profile from corrupt `auth_session.json`.
    public enum HostProfileResolution {
        case ok(profileKey: String, personalDir: URL, hasLegacySession: Bool)
        case corruptSession
    }

    /// IC02A: Explicit marker read result distinguishing missing marker from corrupt/unreadable marker.
    public enum MarkerReadState: Equatable {
        case missing
        case valid(String)
        case corrupt
    }

    /// IC07B: Pure read-only staged merge output from App Group extension data into Host personal files.
    public struct StagedExtensionHostData {
        public let profileKey: String
        public let personalDir: URL
        public let hasLegacySession: Bool
        public let prefsOrigBytes: Data?
        public let prefsMergedBytes: Data?
        public let prefsChanged: Bool
        public let freqOrigBytes: Data?
        public let freqMergedBytes: Data?
        public let freqChanged: Bool
        public let bigramsOrigBytes: Data?
        public let bigramsMergedBytes: Data?
        public let bigramsChanged: Bool
        public let evolutionOrigBytes: Data?
        public let evolutionMergedBytes: Data?
        public let evolutionChanged: Bool
        // R18-22: Raw App Group extension bytes exposed so iCloud sync performs ONE single 3-way
        // `[Host, Extension, iCloud]` reconciliation without premature 2-stage bounding!
        public let groupFreqOrigBytes: Data?
        public let groupBigramsOrigBytes: Data?
        public let groupEvolutionOrigBytes: Data?
    }

    private static func compositeProfileKey(appleKey: String, legacyKey: String) -> String {
        let input = "composite|\(appleKey)|\(legacyKey)"
        let digest = SHA256.hash(data: Data(input.utf8))
        let hexPrefix = digest.prefix(8).map { String(format: "%02x", $0) }.joined()
        return "acct_\(hexPrefix)"
    }

    public static func readMarkerState(at url: URL) -> MarkerReadState {
        switch readBoundedFile(at: url, maxBytes: 256) {
        case .missing:
            return .missing
        case .failed:
            return .corrupt
        case .ok(let data):
            guard let raw = String(data: data, encoding: .utf8) else {
                return .corrupt
            }
            let key = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard isValidProfileKey(key) else { return .corrupt }
            return .valid(key)
        }
    }

    /// IC02A: Detect specifically whether `icloud_profile_key.txt` is corrupt so Host UI can offer explicit re-isolation recovery.
    public static func hasCorruptICloudProfileMarker(in privateDir: URL) -> Bool {
        return readMarkerState(at: privateDir.appendingPathComponent("icloud_profile_key.txt")) == .corrupt
    }

    /// IC08 + IC02A: Resolve active Host profile using Rust core's authoritative UTF-8 session parser when provided
    /// (and strict UTF-8 validation without BOM on fallback), combining any Apple ID scope marker (`icloud_profile_key.txt`)
    /// with any legacy session key so switching Apple IDs ALWAYS isolates App Group & Extension caches!
    public static func resolveHostProfile(privateDir: URL, engine: XingYuEngine? = nil) -> HostProfileResolution {
        return resolveHostProfileInternal(privateDir: privateDir, engine: engine, allowCorruptICloudMarker: false)
    }

    /// IC02A: Recovery-only Host profile resolver used exclusively by explicit Apple ID isolation & re-bind:
    /// still strictly validates `auth_session.json`, while allowing a corrupt `icloud_profile_key.txt` to be replaced safely!
    public static func resolveHostProfileForRecovery(privateDir: URL, engine: XingYuEngine? = nil) -> HostProfileResolution {
        return resolveHostProfileInternal(privateDir: privateDir, engine: engine, allowCorruptICloudMarker: true)
    }

    private static func resolveHostProfileInternal(
        privateDir: URL,
        engine: XingYuEngine?,
        allowCorruptICloudMarker: Bool
    ) -> HostProfileResolution {
        let icloudKeyUrl = privateDir.appendingPathComponent("icloud_profile_key.txt")
        let appleKey: String?
        switch readMarkerState(at: icloudKeyUrl) {
        case .corrupt:
            if allowCorruptICloudMarker {
                appleKey = nil
            } else {
                return .corruptSession
            }
        case .missing:
            appleKey = nil
        case .valid(let k):
            appleKey = (k == "local") ? nil : k
        }

        if let eng = engine {
            guard let info = eng.activeProfileInfo(), info.valid else {
                return .corruptSession
            }
            if info.hasSession {
                guard !info.profileDir.isEmpty else { return .corruptSession }
                let pdir = URL(fileURLWithPath: info.profileDir, isDirectory: true)
                let legacyKey = pdir.lastPathComponent
                guard isValidProfileKey(legacyKey), legacyKey != "local" else {
                    return .corruptSession
                }
                let finalKey = appleKey.map { compositeProfileKey(appleKey: $0, legacyKey: legacyKey) } ?? legacyKey
                return .ok(profileKey: finalKey, personalDir: pdir, hasLegacySession: true)
            } else {
                return .ok(profileKey: appleKey ?? "local", personalDir: privateDir, hasLegacySession: false)
            }
        }

        let authUrl = privateDir.appendingPathComponent("auth_session.json")
        switch readBoundedFile(at: authUrl, maxBytes: 64 * 1024) {
        case .failed:
            return .corruptSession
        case .ok(let data):
            // IC08: Reject non-UTF-8 (e.g. UTF-16) and UTF-8 BOM so Swift strictly matches Rust `read_to_string` + `serde_json`!
            if data.count >= 3 && data[0] == 0xEF && data[1] == 0xBB && data[2] == 0xBF {
                return .corruptSession
            }
            guard let utf8Str = String(data: data, encoding: .utf8),
                  let utf8Data = utf8Str.data(using: .utf8),
                  let obj = (try? JSONSerialization.jsonObject(with: utf8Data)) as? [String: Any],
                  let accessToken = obj["access_token"] as? String,
                  let deviceId = obj["device_id"] as? String,
                  let rawSrv = obj["server_url"] as? String,
                  let user = obj["user"] as? [String: Any],
                  let rawUid = user["user_id"] as? String,
                  user["username"] is String,
                  user["email"] is String,
                  user["created_at"] is String,
                  !accessToken.isEmpty,
                  !deviceId.isEmpty else {
                return .corruptSession
            }
            let srv = rawSrv.trimmingCharacters(in: .whitespacesAndNewlines)
                .replacingOccurrences(of: "/+$", with: "", options: .regularExpression)
            let uid = rawUid.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !srv.isEmpty, !uid.isEmpty else { return .corruptSession }
            let input = "\(srv)|\(uid)"
            let digest = SHA256.hash(data: Data(input.utf8))
            let hexPrefix = digest.prefix(8).map { String(format: "%02x", $0) }.joined()
            let legacyKey = "acct_\(hexPrefix)"
            let pdir = privateDir.appendingPathComponent("profiles", isDirectory: true)
                .appendingPathComponent(legacyKey, isDirectory: true)
            let finalKey = appleKey.map { compositeProfileKey(appleKey: $0, legacyKey: legacyKey) } ?? legacyKey
            return .ok(profileKey: finalKey, personalDir: pdir, hasLegacySession: true)
        case .missing:
            return .ok(profileKey: appleKey ?? "local", personalDir: privateDir, hasLegacySession: false)
        }
    }

    /// PRIV01-C + IC08: Legacy helper delegating strictly to `resolveHostProfile` (returns nil on corrupt session).
    private static func safeProfileKey(forHostDir privateDir: URL, engine: XingYuEngine? = nil) -> String? {
        guard case .ok(let key, _, _) = resolveHostProfile(privateDir: privateDir, engine: engine) else {
            return nil
        }
        return key
    }

    /// IC02C: Generate a fresh stable random `acct_<16 hex>` scope key (never derived from volatile archived token bytes).
    public static func generateStableAppleIdProfileKey() -> String {
        let raw = "\(UUID().uuidString)|\(UUID().uuidString)|\(Date().timeIntervalSince1970)"
        let digest = SHA256.hash(data: Data(raw.utf8))
        let hexPrefix = digest.prefix(8).map { String(format: "%02x", $0) }.joined()
        return "acct_\(hexPrefix)"
    }

    /// IC02A + IC02B + IC02D: Atomically persist Apple ID isolation key to BOTH `icloud_profile_key.txt` AND
    /// `active_profile_key.txt`, re-verifying `isStillAuthorized()` before EVERY disk write and before returning `.ok`,
    /// verifying read-back of BOTH, and performing verified reverse rollback on ANY error or mid-flight revocation!
    public static func setHostAppleIdProfileKeyDetailed(
        _ key: String,
        in privateDir: URL,
        isStillAuthorized: () -> Bool = { true }
    ) -> MarkerBindResult {
        guard isValidProfileKey(key), key != "local" else { return .failedRolledBack }
        guard isStillAuthorized() else { return .failedRolledBack }
        let icloudKeyUrl = privateDir.appendingPathComponent("icloud_profile_key.txt")
        let rustMarkerUrl = privateDir.appendingPathComponent("active_profile_key.txt")
        guard let bytes = key.data(using: .utf8) else { return .failedRolledBack }
        let fm = FileManager.default
        let prevIcloudExisted = fm.fileExists(atPath: icloudKeyUrl.path)
        let prevIcloudBytes = prevIcloudExisted ? (try? Data(contentsOf: icloudKeyUrl)) : nil
        if prevIcloudExisted && prevIcloudBytes == nil { return .failedRolledBack }
        let prevActiveExisted = fm.fileExists(atPath: rustMarkerUrl.path)
        let prevActiveBytes = prevActiveExisted ? (try? Data(contentsOf: rustMarkerUrl)) : nil
        if prevActiveExisted && prevActiveBytes == nil { return .failedRolledBack }

        func restoreOne(_ url: URL, existed: Bool, orig: Data?) -> Bool {
            if existed, let data = orig {
                do {
                    try data.write(to: url, options: .atomic)
                    return (try? Data(contentsOf: url)) == data
                } catch {
                    return false
                }
            } else {
                if fm.fileExists(atPath: url.path) {
                    do {
                        try fm.removeItem(at: url)
                    } catch {
                        return false
                    }
                }
                return !fm.fileExists(atPath: url.path)
            }
        }

        func rollbackBothVerified() -> Bool {
            let okActive = restoreOne(rustMarkerUrl, existed: prevActiveExisted, orig: prevActiveBytes)
            let okIcloud = restoreOne(icloudKeyUrl, existed: prevIcloudExisted, orig: prevIcloudBytes)
            return okActive && okIcloud
        }

        do {
            guard isStillAuthorized() else { return .failedRolledBack }
            try bytes.write(to: icloudKeyUrl, options: .atomic)
            guard isStillAuthorized() else {
                return rollbackBothVerified() ? .failedRolledBack : .failedRecoveryBroken
            }
            try bytes.write(to: rustMarkerUrl, options: .atomic)
            // IC02B: Verify BOTH marker read-backs FIRST, then re-verify `isStillAuthorized()` AFTER read-backs!
            guard readMarkerState(at: icloudKeyUrl) == .valid(key),
                  readMarkerState(at: rustMarkerUrl) == .valid(key),
                  isStillAuthorized() else {
                return rollbackBothVerified() ? .failedRolledBack : .failedRecoveryBroken
            }
            return .ok
        } catch {
            return rollbackBothVerified() ? .failedRolledBack : .failedRecoveryBroken
        }
    }

    public static func setHostAppleIdProfileKey(_ key: String, in privateDir: URL) -> Bool {
        return setHostAppleIdProfileKeyDetailed(key, in: privateDir) == .ok
    }

    public static func isValidProfileKey(_ key: String) -> Bool {
        if key == "local" { return true }
        guard key.hasPrefix("acct_"), key.count == 21 else { return false }
        return key.dropFirst(5).allSatisfy { $0.isHexDigit }
    }

    private static func groupProfileDir(in groupDir: URL, profileKey: String) -> URL {
        let safeKey = isValidProfileKey(profileKey) ? profileKey : "local"
        let dir = groupDir.appendingPathComponent("profiles", isDirectory: true)
            .appendingPathComponent(safeKey, isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private static func maxBytesForPersonalFile(_ fname: String) -> Int {
        if fname == "applied_userdb_reset_gen.txt" { return 64 }
        return (fname == "builtin_user_freq.json"
            || fname == "builtin_user_bigrams.json"
            || fname == "builtin_user_evolution.json"
            || fname == "deleted_custom_phrases.json")
            ? maxUserFreqBytes
            : maxSnapshotBytes
    }

    private static func readResetGenFile(at url: URL) -> Int64? {
        guard case .ok(let data) = readBoundedFile(at: url, maxBytes: 64),
              let s = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
              let v = Int64(s), v >= 0 else {
            return nil
        }
        return v
    }

    /// IC08: Single authoritative resolver for Host App's active personal directory (`nil` if `auth_session.json` is corrupt).
    public static func activeHostPersonalDirectory(privateDir: URL) -> URL? {
        guard case .ok(_, let personalDir, _) = resolveHostProfile(privateDir: privateDir) else {
            return nil
        }
        return personalDir
    }

    /// IC01: Reuse SharedStorage's exact Rust `PrefRecord` JSON array validator & 3-tuple CRDT merge for iCloud sync!
    public static func mergePrefArrayData(local: Data?, remote: Data?, maxBytes: Int) -> Data? {
        let localRes: BoundedReadResult = local.map { $0.count <= maxBytes ? .ok($0) : .failed } ?? .missing
        let remoteRes: BoundedReadResult = remote.map { $0.count <= maxBytes ? .ok($0) : .failed } ?? .missing
        if case .failed = localRes { return nil }
        if case .failed = remoteRes { return nil }
        guard let merged = mergePrefJsonData(base: localRes, incoming: remoteRes),
              merged.count <= maxBytes else {
            return nil
        }
        return merged
    }

    /// IC09 + R10-12: Strict `parseUserFreq`-backed max-merge preserving full local capacity (4000 entries);
    /// filters sensitive keys BEFORE sorting/truncating so a high-count sensitive entry can NEVER evict a
    /// legitimate word, and returns `nil` if EITHER local or remote JSON is corrupt/non-integer/out-of-UInt32-range!
    public static func mergeUserFreqDictStrict(local: Data?, remote: Data?, maxEntries: Int = 4000) -> [String: UInt32]? {
        let localRes: BoundedReadResult = local.map { $0.count <= maxUserFreqBytes * 2 ? .ok($0) : .failed } ?? .missing
        let remoteRes: BoundedReadResult = remote.map { $0.count <= maxUserFreqBytes * 2 ? .ok($0) : .failed } ?? .missing
        guard let localMap = parseUserFreq(localRes),
              let remoteMap = parseUserFreq(remoteRes) else {
            return nil
        }
        var merged: [String: UInt32] = [:]
        merged.reserveCapacity(localMap.count + remoteMap.count)
        for (k, v) in localMap where isSafeEvolutionWordKey(k) {
            merged[k] = v
        }
        for (k, v) in remoteMap where isSafeEvolutionWordKey(k) {
            merged[k] = max(merged[k] ?? 0, v)
        }
        if merged.count > maxEntries {
            let sorted = merged.sorted { a, b in
                if a.value != b.value { return a.value > b.value }
                return a.key < b.key
            }
            merged = Dictionary(uniqueKeysWithValues: sorted.prefix(maxEntries).map { ($0.key, $0.value) })
        }
        return merged
    }

    /// AG01B: Record field-level extension quick toggles (`mobile_layout`, `one_handed_mode`, `input_mode`,
    /// `shuangpin_scheme`) atomically; ONLY allow initializing an empty map when the file is missing —
    /// abort and return `false` on read/parse error so existing saved overrides are NEVER clobbered!
    @discardableResult
    public static func recordExtensionQuickOverride(in privateDir: URL, fields: [String: String]) -> Bool {
        extensionStorageLock.lock()
        defer { extensionStorageLock.unlock() }
        let url = privateDir.appendingPathComponent("mobile_quick_overrides.json")
        var current: [String: [String: Any]] = [:]
        switch readBoundedFile(at: url, maxBytes: 16 * 1024) {
        case .missing:
            current = [:]
        case .failed:
            return false
        case .ok(let data):
            guard let parsed = (try? JSONSerialization.jsonObject(with: data)) as? [String: [String: Any]] else {
                return false
            }
            current = parsed
        }
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        for (k, v) in fields {
            current[k] = ["value": v, "updated_at_ms": NSNumber(value: nowMs)]
        }
        guard let out = try? JSONSerialization.data(withJSONObject: current, options: [.sortedKeys]) else {
            return false
        }
        do {
            try out.write(to: url, options: .atomic)
            return true
        } catch {
            return false
        }
    }

    /// AG01C: Thread-safe read of extension's committed active profile marker (`nil` while a switch journal exists or corrupt).
    public static func activeExtensionProfileKeySnapshot(in privateDir: URL) -> (hasMarker: Bool, key: String?) {
        extensionStorageLock.lock()
        defer { extensionStorageLock.unlock() }
        let journal = privateDir.appendingPathComponent("profile_switch.journal")
        if FileManager.default.fileExists(atPath: journal.path) {
            return (true, nil)
        }
        let marker = privateDir.appendingPathComponent("active_profile_key.txt")
        switch readMarkerState(at: marker) {
        case .missing:
            return (false, "local")
        case .valid(let k):
            return (true, k)
        case .corrupt:
            return (true, nil)
        }
    }

    public static func currentExtensionProfileKey(in privateDir: URL) -> String? {
        let journal = privateDir.appendingPathComponent("profile_switch.journal")
        if FileManager.default.fileExists(atPath: journal.path) {
            return nil
        }
        let marker = privateDir.appendingPathComponent("active_profile_key.txt")
        guard case .ok(let data) = readBoundedFile(at: marker, maxBytes: 256),
              let s = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
              isValidProfileKey(s) else {
            return nil
        }
        return s
    }

    /// B15B: Single-FD atomic POSIX bounded read distinguishing missing (`ENOENT`) from I/O error,
    /// non-regular entry (symlink/FIFO/directory), or oversize — immune to iOS `FileHandle` Cocoa code 4 vs 260 quirks.
    private static func readBoundedFile(at url: URL, maxBytes: Int = maxSnapshotBytes) -> BoundedReadResult {
        var fd: Int32 = -1
        var openErrno: Int32 = 0
        url.path.withCString { cPath in
            while true {
                let res = Darwin.open(cPath, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
                if res >= 0 {
                    fd = res
                    break
                }
                let err = errno
                if err == EINTR { continue }
                openErrno = err
                break
            }
        }
        if fd < 0 {
            return (openErrno == ENOENT) ? .missing : .failed
        }
        defer { Darwin.close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else {
            return .failed
        }
        let cap = min(max(0, maxBytes), Int.max - 1)
        if st.st_size > Int64(cap) {
            return .failed
        }
        var data = Data()
        if st.st_size > 0 {
            data.reserveCapacity(min(Int(st.st_size), cap))
        }
        var buf = [UInt8](repeating: 0, count: 16384)
        while true {
            let remainingPlusOne = (cap + 1) - data.count
            let want = min(buf.count, remainingPlusOne)
            let n = buf.withUnsafeMutableBytes { raw -> Int in
                guard let base = raw.baseAddress else { return -1 }
                return Darwin.read(fd, base, want)
            }
            if n > 0 {
                data.append(contentsOf: buf[0..<n])
                if data.count > cap {
                    return .failed
                }
            } else if n == 0 {
                return .ok(data)
            } else {
                if errno == EINTR { continue }
                return .failed
            }
        }
    }

    private static func exactInt64(_ val: Any?) -> Int64? {
        guard let num = val as? NSNumber,
              CFGetTypeID(num) != CFBooleanGetTypeID(),
              !CFNumberIsFloatType(num) else {
            return nil
        }
        let d = num.doubleValue
        guard d.isFinite, floor(d) == d else { return nil }
        return num.int64Value
    }

    /// R28-22 + R29-21 + R30-15: Strictly validate & rebuild canonical Rust `PrefOp` dictionary matching
    /// Rust `serde 1.0` `#[serde(tag = "kind", content = "slot")]`: unit variants (`Delete`/`Cleared`)
    /// reject non-null `"slot"` while ignoring unknown extension fields!
    private static func canonicalPrefOp(_ op: Any?) -> [String: Any]? {
        guard let d = op as? [String: Any], let kind = d["kind"] as? String else { return nil }
        switch kind {
        case "Delete", "Cleared":
            if let slotVal = d["slot"], !(slotVal is NSNull) {
                return nil
            }
            return ["kind": kind]
        case "Pin":
            guard let v = exactInt64(d["slot"]),
                  v >= 1 && v <= 999 else {
                return nil
            }
            return ["kind": "Pin", "slot": NSNumber(value: v)]
        default:
            return nil
        }
    }

    /// IC01-01: Exact character filter matching Rust `prefs::sanitize_pref_token` (strips `\t`, `\r`, `\n`, `\0`).
    private static func sanitizePrefToken(_ s: String) -> String {
        String(s.unicodeScalars.filter { $0 != "\t" && $0 != "\r" && $0 != "\n" && $0 != "\0" })
    }

    /// R28-20 + R28-22: Validate `0 <= updated_at_ms <= 9_007_199_254_740_991` (matching Rust
    /// `MAX_VALID_EPOCH_MS`) and reconstruct strictly the 6 canonical Rust `PrefRecord` keys!
    private static func parsePrefRecords(_ res: BoundedReadResult) -> [[String: Any]]? {
        switch res {
        case .missing:
            return []
        case .failed:
            return nil
        case .ok(let data):
            guard let arr = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else {
                return nil
            }
            var sanitized: [[String: Any]] = []
            sanitized.reserveCapacity(arr.count)
            for rec in arr {
                guard let rawSc = rec["schema_id"] as? String,
                      let rawCd = rec["code"] as? String,
                      let rawWd = rec["word"] as? String,
                      let rawDev = rec["device_id"] as? String,
                      let ts = exactInt64(rec["updated_at_ms"]),
                      ts >= 0 && ts <= 9_007_199_254_740_991,
                      let cleanOp = canonicalPrefOp(rec["op"]) else {
                    return nil
                }
                let sc = sanitizePrefToken(rawSc)
                let cd = sanitizePrefToken(rawCd)
                let wd = sanitizePrefToken(rawWd)
                let dev = sanitizePrefToken(rawDev)
                guard !sc.isEmpty, !cd.isEmpty, !wd.isEmpty else {
                    return nil
                }
                let cleanRec: [String: Any] = [
                    "schema_id": sc,
                    "code": cd,
                    "word": wd,
                    "op": cleanOp,
                    "updated_at_ms": NSNumber(value: ts),
                    "device_id": dev,
                ]
                sanitized.append(cleanRec)
            }
            return sanitized
        }
    }

    /// IC01-01: Structured byte-exact UTF-8 key matching Rust `(schema_id, code, word)` without delimiter collisions.
    private struct PrefTupleKey: Hashable, Comparable {
        let schemaId: String
        let code: String
        let word: String

        static func == (lhs: PrefTupleKey, rhs: PrefTupleKey) -> Bool {
            lhs.schemaId.utf8.elementsEqual(rhs.schemaId.utf8)
                && lhs.code.utf8.elementsEqual(rhs.code.utf8)
                && lhs.word.utf8.elementsEqual(rhs.word.utf8)
        }

        func hash(into hasher: inout Hasher) {
            hasher.combine(Array(schemaId.utf8))
            hasher.combine(Array(code.utf8))
            hasher.combine(Array(word.utf8))
        }

        static func < (lhs: PrefTupleKey, rhs: PrefTupleKey) -> Bool {
            if !lhs.schemaId.utf8.elementsEqual(rhs.schemaId.utf8) {
                return lhs.schemaId.utf8.lexicographicallyPrecedes(rhs.schemaId.utf8)
            }
            if !lhs.code.utf8.elementsEqual(rhs.code.utf8) {
                return lhs.code.utf8.lexicographicallyPrecedes(rhs.code.utf8)
            }
            return lhs.word.utf8.lexicographicallyPrecedes(rhs.word.utf8)
        }
    }

    /// R27-23: Deterministic total-order tie-breaker matching Rust `prefs::pref_op_lww_key`
    /// (`Cleared=(0,0) < Delete=(1,0) < Pin(slot)=(2,slot)`) so equal `(ts, device_id)` commutes!
    private static func prefOpLwwKey(_ op: Any?) -> (Int, Int) {
        guard let d = op as? [String: Any], let kind = d["kind"] as? String else { return (0, 0) }
        switch kind {
        case "Cleared": return (0, 0)
        case "Delete": return (1, 0)
        case "Pin": return (2, Int(exactInt64(d["slot"]) ?? 0))
        default: return (0, 0)
        }
    }

    private static func mergePrefJsonData(base: BoundedReadResult, incoming: BoundedReadResult) -> Data? {
        guard let baseRecords = parsePrefRecords(base),
              let incomingRecords = parsePrefRecords(incoming) else {
            return nil
        }
        // IC07F: Valid empty preference arrays are valid canonical `[]` (NOT a merge failure!).
        if baseRecords.isEmpty && incomingRecords.isEmpty {
            return Data("[]".utf8)
        }
        var byKey: [PrefTupleKey: [String: Any]] = [:]
        for rec in baseRecords + incomingRecords {
            guard let sc = rec["schema_id"] as? String,
                  let cd = rec["code"] as? String,
                  let wd = rec["word"] as? String,
                  let ts = exactInt64(rec["updated_at_ms"]),
                  let dev = rec["device_id"] as? String else {
                continue
            }
            let key = PrefTupleKey(schemaId: sc, code: cd, word: wd)
            if let existing = byKey[key],
               let ets = exactInt64(existing["updated_at_ms"]),
               let edev = existing["device_id"] as? String {
                let takeNew: Bool
                if ts != ets {
                    takeNew = ts > ets
                } else if !dev.utf8.elementsEqual(edev.utf8) {
                    takeNew = edev.utf8.lexicographicallyPrecedes(dev.utf8)
                } else {
                    takeNew = prefOpLwwKey(rec["op"]) > prefOpLwwKey(existing["op"])
                }
                if takeNew {
                    byKey[key] = rec
                }
            } else {
                byKey[key] = rec
            }
        }
        let sorted = byKey.keys.sorted().compactMap { byKey[$0] }
        // IC10B: Always serialize with `.sortedKeys` so byte equality comparisons are 100% deterministic!
        guard let out = try? JSONSerialization.data(withJSONObject: sorted, options: [.sortedKeys]),
              out.count <= maxSnapshotBytes else {
            return nil
        }
        return out
    }

    private static func parseUserFreq(_ res: BoundedReadResult) -> [String: UInt32]? {
        switch res {
        case .missing:
            return [:]
        case .failed:
            return nil
        case .ok(let data):
            guard let raw = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                return nil
            }
            var map: [String: UInt32] = [:]
            for (k, v) in raw {
                guard !k.isEmpty, k.utf8.count <= maxUserFreqKeyBytes,
                      let intVal = exactInt64(v),
                      intVal > 0, intVal <= Int64(UInt32.max) else {
                    return nil
                }
                map[k] = UInt32(intVal)
            }
            return map
        }
    }

    private static func mergeUserFreqData(base: BoundedReadResult, incoming: BoundedReadResult) -> Data? {
        guard let baseMap = parseUserFreq(base),
              let incomingMap = parseUserFreq(incoming) else {
            return nil
        }
        // IC07F: Valid empty frequency dicts are canonical `{}` (NOT a merge failure!).
        if baseMap.isEmpty && incomingMap.isEmpty {
            return Data("{}".utf8)
        }
        var merged = baseMap
        for (k, v) in incomingMap {
            if let cur = merged[k] {
                if v > cur { merged[k] = v }
            } else {
                merged[k] = v
            }
        }
        if merged.count > maxUserFreqEntries {
            let top = merged.sorted {
                $0.value != $1.value ? $0.value > $1.value : $0.key < $1.key
            }.prefix(maxUserFreqEntries)
            merged = Dictionary(uniqueKeysWithValues: top.map { ($0.key, $0.value) })
        }
        var jsonObj: [String: NSNumber] = [:]
        for (k, v) in merged {
            jsonObj[k] = NSNumber(value: v)
        }
        guard let out = try? JSONSerialization.data(withJSONObject: jsonObj, options: [.sortedKeys]),
              out.count <= maxUserFreqBytes else {
            return nil
        }
        return out
    }

    private static func parseUserBigrams(_ res: BoundedReadResult) -> [String: UInt32]? {
        switch res {
        case .missing:
            return [:]
        case .failed:
            return nil
        case .ok(let data):
            guard let raw = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                return nil
            }
            var map: [String: UInt32] = [:]
            for (k, v) in raw {
                guard isValidBigramKey(k),
                      let intVal = exactInt64(v),
                      intVal > 0, intVal <= Int64(UInt32.max) else {
                    return nil
                }
                map[k] = UInt32(intVal)
            }
            return map
        }
    }

    private static func mergeUserBigramsData(base: BoundedReadResult, incoming: BoundedReadResult) -> Data? {
        guard let baseMap = parseUserBigrams(base),
              let incomingMap = parseUserBigrams(incoming) else {
            return nil
        }
        if baseMap.isEmpty && incomingMap.isEmpty {
            return Data("{}".utf8)
        }
        var merged = baseMap
        for (k, v) in incomingMap {
            if let cur = merged[k] {
                if v > cur { merged[k] = v }
            } else {
                merged[k] = v
            }
        }
        if merged.count > maxUserBigramsEntries {
            let top = merged.sorted {
                $0.value != $1.value ? $0.value > $1.value : $0.key < $1.key
            }.prefix(maxUserBigramsEntries)
            merged = Dictionary(uniqueKeysWithValues: top.map { ($0.key, $0.value) })
        }
        var jsonObj: [String: NSNumber] = [:]
        for (k, v) in merged {
            jsonObj[k] = NSNumber(value: v)
        }
        guard let out = try? JSONSerialization.data(withJSONObject: jsonObj, options: [.sortedKeys]),
              out.count <= maxUserFreqBytes else {
            return nil
        }
        return out
    }

    private static func dataOf(_ res: BoundedReadResult) -> Data? {
        if case .ok(let d) = res { return d }
        return nil
    }

    private static func parseEnvelope(at url: URL) -> (settings: [String: Any], quickFieldTs: [String: Int64], meta: HostMeta)? {
        guard case .ok(let data) = readBoundedFile(at: url),
              let env = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let settings = env["settings"] as? [String: Any],
              let aiReq = env["ai_requires_token"] as? Bool,
              let syncUdb = env["sync_userdb"] as? Bool,
              let pkey = env["profile_key"] as? String,
              isValidProfileKey(pkey) else {
            return nil
        }
        var qts: [String: Int64] = [:]
        if let rawQts = env["quick_field_ts"] as? [String: Any] {
            for (k, v) in rawQts {
                if let n = exactInt64(v), n >= 0 {
                    qts[k] = n
                }
            }
        }
        let resetGen = max(0, exactInt64(env["userdb_reset_gen"]) ?? 0)
        return (settings, qts, HostMeta(known: true, aiRequiresToken: aiReq, syncUserdb: syncUdb, profileKey: pkey, userdbResetGen: resetGen))
    }

    private static func updateCachedHostMeta(_ meta: HostMeta, forDirKey dirKey: String) {
        metaCacheLock.lock()
        cachedHostMetaByDir[dirKey] = meta
        metaCacheGenByDir[dirKey] = (metaCacheGenByDir[dirKey] ?? 0) &+ 1
        metaCacheLock.unlock()
    }

    public static func readHostMeta(in privateDir: URL) -> HostMeta {
        let fallback = HostMeta(known: false, aiRequiresToken: true, syncUserdb: false, profileKey: "local")
        let journalPath = privateDir.appendingPathComponent("profile_switch.journal").path
        let dirKey = privateDir.standardizedFileURL.path
        // AG01C-01 + AG01C-02: Check BOTH `pendingMetaPublishDirs` and `profile_switch.journal` INSIDE
        // `metaCacheLock` on hot and cold paths so uncommitted envelopes (even on same-profile syncs) are NEVER cached!
        metaCacheLock.lock()
        if pendingMetaPublishDirs.contains(dirKey) || FileManager.default.fileExists(atPath: journalPath) {
            metaCacheLock.unlock()
            return fallback
        }
        if let cached = cachedHostMetaByDir[dirKey] {
            metaCacheLock.unlock()
            return cached
        }
        let startGen = metaCacheGenByDir[dirKey] ?? 0
        metaCacheLock.unlock()

        // Cold path before first sync: read atomically-written local envelope without contending on extensionStorageLock.
        let url = privateDir.appendingPathComponent("host_snapshot.json")
        let resolved = parseEnvelope(at: url)?.meta ?? fallback
        metaCacheLock.lock()
        defer { metaCacheLock.unlock() }
        if pendingMetaPublishDirs.contains(dirKey) || FileManager.default.fileExists(atPath: journalPath) {
            return fallback
        }
        if let cached = cachedHostMetaByDir[dirKey] {
            return cached
        }
        if (metaCacheGenByDir[dirKey] ?? 0) != startGen {
            return fallback
        }
        cachedHostMetaByDir[dirKey] = resolved
        return resolved
    }

    /// R7-20: Independently inspect live App Group `host_snapshot.json`'s `profileKey` under coordination
    /// so KeyboardExtension can verify host account identity even when full sync fails!
    public static func readLiveAppGroupProfileKey() -> String? {
        #if os(macOS)
        return nil
        #else
        guard let groupDir = appGroupDataDirectory(),
              let txLockUrl = ensureAppGroupTxLock(in: groupDir) else {
            return nil
        }
        var found: String? = nil
        var txErr: NSError?
        let coordinator = NSFileCoordinator(filePresenter: nil)
        coordinator.coordinate(readingItemAt: txLockUrl, options: .withoutChanges, error: &txErr) { _ in
            let srcEnv = groupDir.appendingPathComponent("host_snapshot.json")
            if let parsed = parseEnvelope(at: srcEnv), parsed.meta.known {
                found = parsed.meta.profileKey
            }
        }
        guard txErr == nil else { return nil }
        return found
        #endif
    }

    /// R7-24 + R8-26: Fast read-only check whether an unrecovered mirror journal file exists.
    private static func hasPendingMirrorUserdbTxJournal(in groupProfDir: URL) -> Bool {
        FileManager.default.fileExists(
            atPath: groupProfDir.appendingPathComponent(".xy_mirror_userdb_tx.journal").path
        )
    }

    /// R7-24: Durable crash-recovery journal for App Group 3-file userdb mirror writes.
    /// Must be called strictly inside an EXCLUSIVE `.forMerging` `.xy_appgroup_tx.lock`! Returns `false` if recovery fails
    /// (retaining journal and blocking subsequent App Group userdb reads/writes until recovery succeeds!).
    private static func recoverMirrorUserdbTxJournalLocked(in groupProfDir: URL) -> Bool {
        let fm = FileManager.default
        let journalUrl = groupProfDir.appendingPathComponent(".xy_mirror_userdb_tx.journal")
        guard fm.fileExists(atPath: journalUrl.path) else { return true }
        guard case .ok(let raw) = readBoundedFile(at: journalUrl, maxBytes: 8 * 1024 * 1024),
              let obj = (try? JSONSerialization.jsonObject(with: raw)) as? [String: Any],
              let committed = obj["committed"] as? Bool else {
            return false
        }
        if committed {
            do {
                try fm.removeItem(at: journalUrl)
                return !fm.fileExists(atPath: journalUrl.path)
            } catch {
                return false
            }
        }
        guard let entries = obj["entries"] as? [[String: Any]] else { return false }
        let allowedNames: Set<String> = [
            "builtin_user_freq.json",
            "builtin_user_bigrams.json",
            "builtin_user_evolution.json",
        ]
        var allOk = true
        for entry in entries.reversed() {
            guard let name = entry["name"] as? String, allowedNames.contains(name) else {
                allOk = false
                continue
            }
            let targetUrl = groupProfDir.appendingPathComponent(name)
            if let b64 = entry["orig_b64"] as? String {
                guard let origBytes = Data(base64Encoded: b64) else {
                    allOk = false
                    continue
                }
                do {
                    try origBytes.write(to: targetUrl, options: .atomic)
                    if (try? Data(contentsOf: targetUrl)) != origBytes {
                        allOk = false
                    }
                } catch {
                    allOk = false
                }
            } else {
                if fm.fileExists(atPath: targetUrl.path) {
                    do {
                        try fm.removeItem(at: targetUrl)
                    } catch {
                        allOk = false
                    }
                }
                if fm.fileExists(atPath: targetUrl.path) {
                    allOk = false
                }
            }
        }
        guard allOk else { return false }
        do {
            try fm.removeItem(at: journalUrl)
            return !fm.fileExists(atPath: journalUrl.path)
        } catch {
            return false
        }
    }

    /// NEW-SYNC01/02 + PRIV01-C/E + AG01A/AG01C + IC03A + IC07B + R7-01:
    /// Strictly read-only toward Host personal files (never mutates Host prefs/freq during publish!),
    /// checks `isStillAuthorized()` inside EVERY NSFileCoordinator callback and right before final commit,
    /// and rolls back all App Group writes + `host_quick_field_ts.json` with read-back verification on revocation or error!
    @discardableResult
    public static func publishSanitizedSnapshotFromHost(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        isRemoteApply: Bool = false,
        replaceGroupUserdb: Bool = false,
        bumpResetGen: Bool? = nil,
        isStillAuthorized: () -> Bool = { true }
    ) -> Bool {
        return publishSanitizedSnapshotFromHostDetailed(
            privateDir: privateDir,
            engine: engine,
            isRemoteApply: isRemoteApply,
            replaceGroupUserdb: replaceGroupUserdb,
            bumpResetGen: bumpResetGen,
            isStillAuthorized: isStillAuthorized
        ) == .ok
    }

    public static func publishSanitizedSnapshotFromHostDetailed(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        isRemoteApply: Bool = false,
        replaceGroupUserdb: Bool = false,
        bumpResetGen: Bool? = nil,
        isStillAuthorized: () -> Bool = { true }
    ) -> PublishSnapshotResult {
        return publishSanitizedSnapshotFromHostWithRollback(
            privateDir: privateDir,
            engine: engine,
            isRemoteApply: isRemoteApply,
            replaceGroupUserdb: replaceGroupUserdb,
            bumpResetGen: bumpResetGen,
            isStillAuthorized: isStillAuthorized
        ).result
    }

    /// R3-22: Execute an atomic Host harvest -> merge -> write -> publish transaction inside ONE continuous
    /// `publishLock` + `.xy_appgroup_tx.lock` exclusive NSFileCoordinator write lock so KeyboardExtension
    /// CANNOT interleave new words between final harvest and `replaceGroupUserdb: true` replacement!
    public static func withExclusiveAppGroupTxLock<T>(
        body: () -> T
    ) -> T? {
        #if os(macOS)
        return body()
        #else
        publishLock.lock()
        defer { publishLock.unlock() }
        guard let groupDir = appGroupDataDirectory(),
              let txLockUrl = ensureAppGroupTxLock(in: groupDir) else {
            return nil
        }
        var txErr: NSError?
        var out: T? = nil
        let coordinator = NSFileCoordinator(filePresenter: nil)
        coordinator.coordinate(writingItemAt: txLockUrl, options: .forMerging, error: &txErr) { _ in
            out = body()
        }
        guard txErr == nil else { return nil }
        return out
        #endif
    }

    public static func stageExtensionDataForHostAlreadyHoldingTxLock(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        includePrefs: Bool,
        includeUserFreq: Bool,
        deferUserdbMerge: Bool = false
    ) -> ExtensionStageOutcome {
        return stageExtensionDataForHostImpl(
            privateDir: privateDir,
            engine: engine,
            includePrefs: includePrefs,
            includeUserFreq: includeUserFreq,
            alreadyHoldingTxLock: true,
            deferUserdbMerge: deferUserdbMerge
        )
    }

    public static func publishSanitizedSnapshotFromHostDetailedAlreadyHoldingTxLock(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        isRemoteApply: Bool = false,
        replaceGroupUserdb: Bool = false,
        bumpResetGen: Bool? = nil,
        isStillAuthorized: () -> Bool = { true }
    ) -> PublishSnapshotResult {
        return publishSanitizedSnapshotFromHostWithRollbackImpl(
            privateDir: privateDir,
            engine: engine,
            isRemoteApply: isRemoteApply,
            replaceGroupUserdb: replaceGroupUserdb,
            bumpResetGen: bumpResetGen ?? replaceGroupUserdb,
            isStillAuthorized: isStillAuthorized,
            alreadyHoldingTxLock: true
        ).result
    }

    /// IC02C + IC03A + IC07B: Coordinated single-lock Host -> App Group publish transaction.
    /// Holds `.xy_appgroup_tx.lock` across ALL App Group files so Extension NEVER interleaves partial reads/writes,
    /// snapshots EVERY mutated file (including `extra_dicts/*.dict.yaml` via APFS clone and `host_snapshot.json`),
    /// checks `isStillAuthorized()` before EVERY disk mutation, and returns an exact `PublishRollbackHandle` on `.ok`.
    /// R5-18: Jointly merge all 3 userdb files (`user_freq`, `user_bigrams`, `user_evolution`) so clear watermark
    /// and per-word `forgotten_words` tombstones are applied independently to EACH side using that side's own
    /// timestamps BEFORE max-merging counts!
    /// R5-18 + R16-03..R16-10: Delegate 100% of 3-table `(user_freq, user_bigrams, user_evolution)` CRDT
    /// reconciliation directly to Rust's single source of truth `XingYuEngine.reconcileUserdbTriplets`!
    private static func mergeUserdbTripletData(
        baseFreq: BoundedReadResult,
        baseBigrams: BoundedReadResult,
        baseEvo: BoundedReadResult,
        incomingFreq: BoundedReadResult,
        incomingBigrams: BoundedReadResult,
        incomingEvo: BoundedReadResult
    ) -> (freq: Data?, bigrams: Data?, evo: Data?)? {
        if case .failed = baseFreq { return nil }
        if case .failed = baseBigrams { return nil }
        if case .failed = baseEvo { return nil }
        if case .failed = incomingFreq { return nil }
        if case .failed = incomingBigrams { return nil }
        if case .failed = incomingEvo { return nil }
        if baseFreq.isMissing && incomingFreq.isMissing
            && baseBigrams.isMissing && incomingBigrams.isMissing
            && baseEvo.isMissing && incomingEvo.isMissing {
            return (nil, nil, nil)
        }
        guard let reconciled = XingYuEngine.reconcileUserdbTriplets(
            aFreq: dataOf(baseFreq),
            aBigrams: dataOf(baseBigrams),
            aEvo: dataOf(baseEvo),
            bFreq: dataOf(incomingFreq),
            bBigrams: dataOf(incomingBigrams),
            bEvo: dataOf(incomingEvo)
        ) else {
            return nil
        }
        return (
            (baseFreq.isMissing && incomingFreq.isMissing) ? nil : reconciled.freq,
            (baseBigrams.isMissing && incomingBigrams.isMissing) ? nil : reconciled.bigrams,
            (baseEvo.isMissing && incomingEvo.isMissing) ? nil : reconciled.evolution
        )
    }

    public static func publishSanitizedSnapshotFromHostWithRollback(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        isRemoteApply: Bool = false,
        replaceGroupUserdb: Bool = false,
        bumpResetGen: Bool? = nil,
        isStillAuthorized: () -> Bool = { true }
    ) -> (result: PublishSnapshotResult, rollbackHandle: PublishRollbackHandle?) {
        return publishSanitizedSnapshotFromHostWithRollbackImpl(
            privateDir: privateDir,
            engine: engine,
            isRemoteApply: isRemoteApply,
            replaceGroupUserdb: replaceGroupUserdb,
            bumpResetGen: bumpResetGen ?? replaceGroupUserdb,
            isStillAuthorized: isStillAuthorized,
            alreadyHoldingTxLock: false
        )
    }

    private static func publishSanitizedSnapshotFromHostWithRollbackImpl(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        isRemoteApply: Bool = false,
        replaceGroupUserdb: Bool = false,
        bumpResetGen: Bool = false,
        isStillAuthorized: () -> Bool = { true },
        alreadyHoldingTxLock: Bool
    ) -> (result: PublishSnapshotResult, rollbackHandle: PublishRollbackHandle?) {
        #if os(macOS)
        return (.ok, nil)
        #else
        if !alreadyHoldingTxLock {
            publishLock.lock()
        }
        defer {
            if !alreadyHoldingTxLock {
                publishLock.unlock()
            }
        }
        guard isStillAuthorized() else { return (.revoked(rolledBack: true), nil) }
        guard let groupDir = appGroupDataDirectory(),
              let txLockUrl = ensureAppGroupTxLock(in: groupDir) else {
            return (.failed(rolledBack: true), nil)
        }
        guard case .ok(let profileKey, let hostDataDir, _) = resolveHostProfile(privateDir: privateDir, engine: engine) else {
            return (.failed(rolledBack: true), nil)
        }
        let coordinator = NSFileCoordinator(filePresenter: nil)
        let groupProfDir = groupProfileDir(in: groupDir, profileKey: profileKey)

        let srcSettings = privateDir.appendingPathComponent("settings.json")
        guard case .ok(let raw) = readBoundedFile(at: srcSettings),
              var dict = (try? JSONSerialization.jsonObject(with: raw)) as? [String: Any] else {
            return (.failed(rolledBack: true), nil)
        }
        var hostHasToken = false
        if var ai = dict["ai"] as? [String: Any] {
            let rawTok = (ai["api_token"] as? String) ?? ""
            hostHasToken = !rawTok.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ai["api_token"] = ""
            ai["send_context"] = false
            dict["ai"] = ai
        }
        // Strictly scrub device-local E2EE sync credentials & passphrases before writing App Group snapshot!
        if var sy = dict["sync"] as? [String: Any] {
            sy["e2ee_passphrase"] = ""
            sy["e2ee_webdav_password"] = ""
            sy["e2ee_webdav_username"] = ""
            sy["e2ee_webdav_url"] = ""
            sy["e2ee_webdav_cred_origin"] = ""
            sy["allow_webdav_lan_http"] = false
            sy["e2ee_lan_peer_url"] = ""
            dict["sync"] = sy
        }

        // AG01A + IC07B: Compute updated quick-field timestamps in memory first; capture original `host_quick_field_ts.json`
        // so it can be written right before commit AND rolled back cleanly if publish aborts!
        let quickFields = ["input_mode", "shuangpin_scheme", "mobile_layout", "one_handed_mode"]
        let qtsUrl = privateDir.appendingPathComponent("host_quick_field_ts.json")
        var storedQuickState: [String: [String: Any]] = [:]
        var origQtsBytes: Data? = nil
        switch readBoundedFile(at: qtsUrl, maxBytes: 16 * 1024) {
        case .missing:
            storedQuickState = [:]
            origQtsBytes = nil
        case .failed:
            return (.failed(rolledBack: true), nil)
        case .ok(let qData):
            guard let parsedQ = (try? JSONSerialization.jsonObject(with: qData)) as? [String: [String: Any]] else {
                return (.failed(rolledBack: true), nil)
            }
            storedQuickState = parsedQ
            origQtsBytes = qData
        }
        let curInput = (dict["input"] as? [String: Any]) ?? [:]
        let settingsTsMs = max(0, exactInt64(dict["updated_at_ms"]) ?? 0)
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        var quickFieldTsOut: [String: NSNumber] = [:]
        var quickStateChanged = false
        for field in quickFields {
            guard let curVal = curInput[field] as? String else { continue }
            if let prev = storedQuickState[field],
               let prevVal = prev["value"] as? String,
               let prevTs = exactInt64(prev["updated_at_ms"] as Any) {
                if prevVal != curVal {
                    let nextTs: Int64 = isRemoteApply
                        ? settingsTsMs
                        : (settingsTsMs > 0 ? settingsTsMs : nowMs)
                    storedQuickState[field] = ["value": curVal, "updated_at_ms": NSNumber(value: nextTs)]
                    quickFieldTsOut[field] = NSNumber(value: nextTs)
                    quickStateChanged = true
                } else {
                    quickFieldTsOut[field] = NSNumber(value: prevTs)
                }
            } else {
                let seedTs = settingsTsMs
                storedQuickState[field] = ["value": curVal, "updated_at_ms": NSNumber(value: seedTs)]
                quickFieldTsOut[field] = NSNumber(value: seedTs)
                quickStateChanged = true
            }
        }
        var nextQtsBytes: Data? = nil
        if quickStateChanged {
            guard let qOut = try? JSONSerialization.data(withJSONObject: storedQuickState, options: [.sortedKeys]) else {
                return (.failed(rolledBack: true), nil)
            }
            nextQtsBytes = qOut
        }

        // NEW-SYNC01 + R3-04: Strictly distinguish missing/invalid type from explicit boolean false,
        // enabling local on-device App Group userdb mirroring whenever EITHER iCloud `sync_userdb` OR
        // active E2EE `e2ee_sync_userdb` is enabled (without coupling iCloud authorization to E2EE!).
        let syncDict = dict["sync"] as? [String: Any]
        let explicitSyncUserdb: Bool? = {
            let icloudUdb: Bool? = {
                guard let num = syncDict?["sync_userdb"] as? NSNumber,
                      CFGetTypeID(num) == CFBooleanGetTypeID() else { return nil }
                return num.boolValue
            }()
            let e2eeMode = ((syncDict?["e2ee_mode"] as? String) ?? "off")
                .trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let e2eeActive = !e2eeMode.isEmpty && e2eeMode != "off"
            let e2eeUdb: Bool = {
                guard e2eeActive else { return false }
                if let num = syncDict?["e2ee_sync_userdb"] as? NSNumber,
                   CFGetTypeID(num) == CFBooleanGetTypeID() {
                    return num.boolValue
                }
                return true
            }()
            if e2eeUdb { return true }
            return icloudUdb
        }()
        let syncUserdbForEnv = explicitSyncUserdb ?? false

        let resetGenUrl = privateDir.appendingPathComponent("host_userdb_reset_gen.txt")
        var curResetGen: Int64 = 0
        var origResetGenBytes: Data? = nil
        switch readBoundedFile(at: resetGenUrl, maxBytes: 64) {
        case .missing:
            curResetGen = 0
        case .failed:
            return (.failed(rolledBack: true), nil)
        case .ok(let gData):
            origResetGenBytes = gData
            if let s = String(data: gData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
               let parsedGen = Int64(s), parsedGen >= 0 {
                curResetGen = parsedGen
            }
        }
        // R5-19: Separate shared file replacement from extension reset generation — ONLY bump `userdb_reset_gen`
        // on genuine clear/reset/forget, NOT on ordinary E2EE sync merge!
        let shouldBumpResetGen = replaceGroupUserdb && bumpResetGen
        let nextResetGen: Int64 = shouldBumpResetGen ? (curResetGen &+ 1) : curResetGen
        let nextResetGenBytes: Data? = shouldBumpResetGen ? Data("\(nextResetGen)".utf8) : nil

        // Build final envelope bytes BEFORE touching any shared file
        let envelope: [String: Any] = [
            "version": 1,
            "settings": dict,
            "quick_field_ts": quickFieldTsOut,
            "ai_requires_token": hostHasToken,
            "sync_userdb": syncUserdbForEnv,
            "profile_key": profileKey,
            "userdb_reset_gen": NSNumber(value: nextResetGen),
        ]
        guard let envData = try? JSONSerialization.data(withJSONObject: envelope, options: [.sortedKeys]),
              envData.count <= maxSnapshotBytes else {
            return (.failed(rolledBack: true), nil)
        }

        let hostPhrasesUrl = hostDataDir.appendingPathComponent("custom_phrases.json")
        let hostPhrasesRead = readBoundedFile(at: hostPhrasesUrl, maxBytes: maxSnapshotBytes)
        if case .failed = hostPhrasesRead { return (.failed(rolledBack: true), nil) }
        let hostPhrasesBytes: Data? = {
            if case .ok(let pData) = hostPhrasesRead {
                return pData
            }
            if let d = dict["dict"] as? [String: Any],
               let arr = d["custom_phrases"] as? [[String: Any]],
               let pData = try? JSONSerialization.data(withJSONObject: arr, options: [.sortedKeys]),
               pData.count <= maxSnapshotBytes {
                return pData
            }
            return nil
        }()

        // IC07B: Track every mutated App Group / extra_dict / quick-ts file snapshot for verified reverse rollback!
        enum BackupPayload {
            case absent
            case bytes(Data)
            case clonedFile(url: URL, mtime: TimeInterval, size: Int)
        }
        struct PublishBackup {
            let url: URL
            let original: BackupPayload
        }

        let fm = FileManager.default
        let backupTempDirName = ".xy_pub_bak_\(UUID().uuidString)"
        let backupTempDir = groupDir.appendingPathComponent(backupTempDirName, isDirectory: true)
        activePublishBackupLock.lock()
        activePublishBackupDirs.insert(backupTempDirName)
        activePublishBackupLock.unlock()
        var handedOffBackupDir = false
        var createdBackupTempDir = false
        var publishBackups: [PublishBackup] = []

        func cleanupTempBackupDir() {
            if fm.fileExists(atPath: backupTempDir.path) {
                try? fm.removeItem(at: backupTempDir)
            }
            activePublishBackupLock.lock()
            activePublishBackupDirs.remove(backupTempDirName)
            activePublishBackupLock.unlock()
        }
        defer {
            if !handedOffBackupDir {
                cleanupTempBackupDir()
            }
        }

        func applyBackupsInReverse(_ items: [PublishBackup]) -> Bool {
            var allOk = true
            for b in items.reversed() {
                switch b.original {
                case .absent:
                    switch probeFilePresence(at: b.url) {
                    case .error:
                        allOk = false
                    case .present:
                        do {
                            try fm.removeItem(at: b.url)
                            if probeFilePresence(at: b.url) != .missing { allOk = false }
                        } catch {
                            allOk = false
                        }
                    case .missing:
                        break
                    }
                case .bytes(let orig):
                    do {
                        try orig.write(to: b.url, options: .atomic)
                        if (try? Data(contentsOf: b.url)) != orig { allOk = false }
                    } catch {
                        allOk = false
                    }
                case .clonedFile(let bakUrl, let origMtime, let origSize):
                    if !atomicCloneFile(from: bakUrl, to: b.url, preserveMtime: origMtime) {
                        allOk = false
                    } else if let meta = fileSizeAndMtime(at: b.url) {
                        if meta.size != origSize { allOk = false }
                    } else {
                        allOk = false
                    }
                }
            }
            return allOk
        }

        guard isStillAuthorized() else { return (.revoked(rolledBack: true), nil) }

        var txErr: NSError?
        var txResult: PublishSnapshotResult = .failed(rolledBack: true)

        func executePublishTx() {
            func abortInTx(revoked: Bool) {
                let rbOk = applyBackupsInReverse(publishBackups)
                cleanupTempBackupDir()
                txResult = revoked ? .revoked(rolledBack: rbOk) : .failed(rolledBack: rbOk)
            }

            guard isStillAuthorized() else {
                abortInTx(revoked: true)
                return
            }
            // R7-24: Recover any interrupted App Group mirror userdb journal BEFORE publishing!
            guard recoverMirrorUserdbTxJournalLocked(in: groupProfDir) else {
                abortInTx(revoked: false)
                return
            }
            reclaimOrphanedPublishBackupDirs(in: groupDir, fm: fm)

            // 1. custom_phrases.json
            let groupPhrasesUrl = groupProfDir.appendingPathComponent("custom_phrases.json")
            let existingPhrases = readBoundedFile(at: groupPhrasesUrl, maxBytes: maxSnapshotBytes)
            if case .failed = existingPhrases {
                abortInTx(revoked: false)
                return
            }
            let prevPhrasesBytes = dataOf(existingPhrases)
            if let pBytes = hostPhrasesBytes {
                if pBytes != prevPhrasesBytes {
                    guard isStillAuthorized() else { abortInTx(revoked: true); return }
                    do {
                        try pBytes.write(to: groupPhrasesUrl, options: .atomic)
                        publishBackups.append(PublishBackup(url: groupPhrasesUrl, original: prevPhrasesBytes.map { .bytes($0) } ?? .absent))
                    } catch {
                        abortInTx(revoked: false)
                        return
                    }
                }
            } else if fm.fileExists(atPath: groupPhrasesUrl.path) {
                guard isStillAuthorized() else { abortInTx(revoked: true); return }
                do {
                    try fm.removeItem(at: groupPhrasesUrl)
                    publishBackups.append(PublishBackup(url: groupPhrasesUrl, original: prevPhrasesBytes.map { .bytes($0) } ?? .absent))
                } catch {
                    abortInTx(revoked: false)
                    return
                }
            }

            // 2. candidate_prefs.json (read-only toward Host; updates only groupPrefs)
            let hostPrefs = hostDataDir.appendingPathComponent("candidate_prefs.json")
            let groupPrefs = groupProfDir.appendingPathComponent("candidate_prefs.json")
            let hostPrefsRes = readBoundedFile(at: hostPrefs)
            let groupPrefsRes = readBoundedFile(at: groupPrefs)
            if case .failed = hostPrefsRes { abortInTx(revoked: false); return }
            if case .failed = groupPrefsRes { abortInTx(revoked: false); return }
            let prevPrefsBytes = dataOf(groupPrefsRes)
            if !(hostPrefsRes.isMissing && groupPrefsRes.isMissing) {
                guard let mergedPrefs = mergePrefJsonData(base: groupPrefsRes, incoming: hostPrefsRes) else {
                    abortInTx(revoked: false)
                    return
                }
                if mergedPrefs != prevPrefsBytes {
                    guard isStillAuthorized() else { abortInTx(revoked: true); return }
                    do {
                        try mergedPrefs.write(to: groupPrefs, options: .atomic)
                        publishBackups.append(PublishBackup(url: groupPrefs, original: prevPrefsBytes.map { .bytes($0) } ?? .absent))
                    } catch {
                        abortInTx(revoked: false)
                        return
                    }
                }
            }

            // 3. builtin_user_freq.json, builtin_user_bigrams.json & builtin_user_evolution.json (A01 + R5-18)
            let userdbNames = ["builtin_user_freq.json", "builtin_user_bigrams.json", "builtin_user_evolution.json"]
            if explicitSyncUserdb == true {
                let hostFreqRes = readBoundedFile(at: hostDataDir.appendingPathComponent(userdbNames[0]), maxBytes: maxUserFreqBytes)
                let hostBgRes = readBoundedFile(at: hostDataDir.appendingPathComponent(userdbNames[1]), maxBytes: maxUserFreqBytes)
                let hostEvoRes = readBoundedFile(at: hostDataDir.appendingPathComponent(userdbNames[2]), maxBytes: maxUserFreqBytes)
                let groupFreqRes = readBoundedFile(at: groupProfDir.appendingPathComponent(userdbNames[0]), maxBytes: maxUserFreqBytes)
                let groupBgRes = readBoundedFile(at: groupProfDir.appendingPathComponent(userdbNames[1]), maxBytes: maxUserFreqBytes)
                let groupEvoRes = readBoundedFile(at: groupProfDir.appendingPathComponent(userdbNames[2]), maxBytes: maxUserFreqBytes)
                if case .failed = hostFreqRes { abortInTx(revoked: false); return }
                if case .failed = hostBgRes { abortInTx(revoked: false); return }
                if case .failed = hostEvoRes { abortInTx(revoked: false); return }
                if case .failed = groupFreqRes { abortInTx(revoked: false); return }
                if case .failed = groupBgRes { abortInTx(revoked: false); return }
                if case .failed = groupEvoRes { abortInTx(revoked: false); return }

                // R10-11 + R16-10: BOTH `replaceGroupUserdb == true` (standalone cross-table clear/tombstone
                // sanitization against empty base!) AND `false` (2-way merge) route through Rust's single
                // source of truth `mergeUserdbTripletData` -> `reconcileUserdbTriplets`!
                let mergedOpt: (freq: Data?, bigrams: Data?, evo: Data?)?
                if replaceGroupUserdb {
                    mergedOpt = mergeUserdbTripletData(
                        baseFreq: .missing,
                        baseBigrams: .missing,
                        baseEvo: .missing,
                        incomingFreq: hostFreqRes,
                        incomingBigrams: hostBgRes,
                        incomingEvo: hostEvoRes
                    )
                } else {
                    mergedOpt = mergeUserdbTripletData(
                        baseFreq: groupFreqRes,
                        baseBigrams: groupBgRes,
                        baseEvo: groupEvoRes,
                        incomingFreq: hostFreqRes,
                        incomingBigrams: hostBgRes,
                        incomingEvo: hostEvoRes
                    )
                }
                guard let merged = mergedOpt else {
                    abortInTx(revoked: false)
                    return
                }
                let targets: [(String, Data?, Data?)] = [
                    (userdbNames[0], merged.freq, dataOf(groupFreqRes)),
                    (userdbNames[1], merged.bigrams, dataOf(groupBgRes)),
                    (userdbNames[2], merged.evo, dataOf(groupEvoRes)),
                ]
                for (fname, nextBytesOpt, prevBytes) in targets {
                    let groupFile = groupProfDir.appendingPathComponent(fname)
                    if let nextBytes = nextBytesOpt {
                        if nextBytes != prevBytes {
                            guard isStillAuthorized() else { abortInTx(revoked: true); return }
                            do {
                                try nextBytes.write(to: groupFile, options: .atomic)
                                publishBackups.append(PublishBackup(url: groupFile, original: prevBytes.map { .bytes($0) } ?? .absent))
                            } catch {
                                abortInTx(revoked: false)
                                return
                            }
                        }
                    } else if replaceGroupUserdb && fm.fileExists(atPath: groupFile.path) {
                        guard isStillAuthorized() else { abortInTx(revoked: true); return }
                        do {
                            try fm.removeItem(at: groupFile)
                            publishBackups.append(PublishBackup(url: groupFile, original: prevBytes.map { .bytes($0) } ?? .absent))
                        } catch {
                            abortInTx(revoked: false)
                            return
                        }
                    }
                }
            } else if explicitSyncUserdb == false {
                for fname in userdbNames {
                    let groupFile = groupProfDir.appendingPathComponent(fname)
                    if fm.fileExists(atPath: groupFile.path) {
                        let existingFile = readBoundedFile(at: groupFile, maxBytes: maxUserFreqBytes)
                        if case .failed = existingFile { abortInTx(revoked: false); return }
                        let prevBytes = dataOf(existingFile)
                        guard isStillAuthorized() else { abortInTx(revoked: true); return }
                        do {
                            try fm.removeItem(at: groupFile)
                            publishBackups.append(PublishBackup(url: groupFile, original: prevBytes.map { .bytes($0) } ?? .absent))
                        } catch {
                            abortInTx(revoked: false)
                            return
                        }
                    }
                }
            }

            // 4. extra_dicts/*.dict.yaml (IC03A + IC07B: live auth check BEFORE every mutation + APFS clone backup for rollback!)
            let srcExtraDir = privateDir.appendingPathComponent("extra_dicts", isDirectory: true)
            let dstExtraDir = groupDir.appendingPathComponent("extra_dicts", isDirectory: true)
            do {
                try fm.createDirectory(at: dstExtraDir, withIntermediateDirectories: true)
            } catch {
                abortInTx(revoked: false)
                return
            }
            guard let publishExtraIds = discoverExtraDictIds(in: [srcExtraDir, dstExtraDir], fm: fm) else {
                abortInTx(revoked: false)
                return
            }
            for id in publishExtraIds {
                guard isStillAuthorized() else { abortInTx(revoked: true); return }
                let fname = "\(id).dict.yaml"
                let srcFile = srcExtraDir.appendingPathComponent(fname)
                let dstFile = dstExtraDir.appendingPathComponent(fname)
                switch probeFilePresence(at: srcFile) {
                case .error:
                    abortInTx(revoked: false)
                    return
                case .present:
                    guard let srcFp = fileContentFingerprint(at: srcFile),
                          srcFp.size > 0, srcFp.size <= maxExtraDictBytes else {
                        abortInTx(revoked: false)
                        return
                    }
                    let backupPayload: BackupPayload
                    switch probeFilePresence(at: dstFile) {
                    case .error:
                        abortInTx(revoked: false)
                        return
                    case .present:
                        if let dstFp = fileContentFingerprint(at: dstFile),
                           dstFp.size == srcFp.size && abs(dstFp.mtime - srcFp.mtime) < 0.001 && dstFp.head == srcFp.head {
                            continue
                        }
                        guard let dstMeta = fileSizeAndMtime(at: dstFile) else {
                            abortInTx(revoked: false)
                            return
                        }
                        if !createdBackupTempDir {
                            do {
                                try fm.createDirectory(at: backupTempDir, withIntermediateDirectories: true)
                                createdBackupTempDir = true
                            } catch {
                                abortInTx(revoked: false)
                                return
                            }
                        }
                        let bakFile = backupTempDir.appendingPathComponent(fname)
                        guard atomicCloneFile(from: dstFile, to: bakFile, preserveMtime: dstMeta.mtime) else {
                            abortInTx(revoked: false)
                            return
                        }
                        backupPayload = .clonedFile(url: bakFile, mtime: dstMeta.mtime, size: dstMeta.size)
                    case .missing:
                        backupPayload = .absent
                    }
                    let srcMeta = (size: srcFp.size, mtime: srcFp.mtime)
                    guard isStillAuthorized() else { abortInTx(revoked: true); return }
                    guard atomicCloneFile(from: srcFile, to: dstFile, preserveMtime: srcMeta.mtime, isStillAllowed: isStillAuthorized) else {
                        abortInTx(revoked: !isStillAuthorized())
                        return
                    }
                    publishBackups.append(PublishBackup(url: dstFile, original: backupPayload))
                case .missing:
                    switch probeFilePresence(at: dstFile) {
                    case .error:
                        abortInTx(revoked: false)
                        return
                    case .missing:
                        break
                    case .present:
                        guard let dstMeta = fileSizeAndMtime(at: dstFile) else {
                            abortInTx(revoked: false)
                            return
                        }
                        if !createdBackupTempDir {
                            do {
                                try fm.createDirectory(at: backupTempDir, withIntermediateDirectories: true)
                                createdBackupTempDir = true
                            } catch {
                                abortInTx(revoked: false)
                                return
                            }
                        }
                        let bakFile = backupTempDir.appendingPathComponent(fname)
                        guard atomicCloneFile(from: dstFile, to: bakFile, preserveMtime: dstMeta.mtime) else {
                            abortInTx(revoked: false)
                            return
                        }
                        guard isStillAuthorized() else { abortInTx(revoked: true); return }
                        do {
                            try fm.removeItem(at: dstFile)
                            publishBackups.append(PublishBackup(url: dstFile, original: .clonedFile(url: bakFile, mtime: dstMeta.mtime, size: dstMeta.size)))
                        } catch {
                            abortInTx(revoked: false)
                            return
                        }
                    }
                }
            }

            // 5. host_quick_field_ts.json & host_userdb_reset_gen.txt (if changed) right before atomic commit barrier
            if let qOut = nextQtsBytes {
                guard isStillAuthorized() else { abortInTx(revoked: true); return }
                do {
                    try qOut.write(to: qtsUrl, options: .atomic)
                    publishBackups.append(PublishBackup(url: qtsUrl, original: origQtsBytes.map { .bytes($0) } ?? .absent))
                } catch {
                    abortInTx(revoked: false)
                    return
                }
            }
            if let gOut = nextResetGenBytes {
                guard isStillAuthorized() else { abortInTx(revoked: true); return }
                do {
                    try gOut.write(to: resetGenUrl, options: .atomic)
                    publishBackups.append(PublishBackup(url: resetGenUrl, original: origResetGenBytes.map { .bytes($0) } ?? .absent))
                } catch {
                    abortInTx(revoked: false)
                    return
                }
            }

            // 6. Atomically publish `host_snapshot.json` as the commit barrier (IC07B: abort on `.failed` read!)
            let dstEnv = groupDir.appendingPathComponent("host_snapshot.json")
            guard isStillAuthorized() else { abortInTx(revoked: true); return }
            let existingEnv = readBoundedFile(at: dstEnv, maxBytes: maxSnapshotBytes)
            if case .failed = existingEnv {
                abortInTx(revoked: false)
                return
            }
            let prevEnvBytes = dataOf(existingEnv)
            do {
                try envData.write(to: dstEnv, options: .atomic)
                publishBackups.append(PublishBackup(url: dstEnv, original: prevEnvBytes.map { .bytes($0) } ?? .absent))
            } catch {
                abortInTx(revoked: false)
                return
            }

            guard isStillAuthorized() else {
                abortInTx(revoked: true)
                return
            }
            txResult = .ok
        }

        if alreadyHoldingTxLock {
            executePublishTx()
        } else {
            coordinator.coordinate(writingItemAt: txLockUrl, options: .forMerging, error: &txErr) { _ in
                executePublishTx()
            }
        }

        if txErr != nil {
            cleanupTempBackupDir()
            return (.failed(rolledBack: true), nil)
        }
        guard txResult == .ok else {
            cleanupTempBackupDir()
            return (txResult, nil)
        }

        let capturedBackups = publishBackups
        let handle = PublishRollbackHandle(
            rollback: {
                publishLock.lock()
                defer { publishLock.unlock() }
                var rbErr: NSError?
                var rbOk = false
                let rbCoord = NSFileCoordinator(filePresenter: nil)
                rbCoord.coordinate(writingItemAt: txLockUrl, options: .forMerging, error: &rbErr) { _ in
                    rbOk = applyBackupsInReverse(capturedBackups)
                }
                return rbErr == nil && rbOk
            },
            cleanup: {
                cleanupTempBackupDir()
            }
        )
        handedOffBackupDir = true
        return (.ok, handle)
        #endif
    }

    /// APL06: Atomic `O_RDONLY | O_NOFOLLOW | O_NONBLOCK` + `fstat(fd)` regular-file size & mtime.
    private static func fileSizeAndMtime(at url: URL) -> (size: Int, mtime: TimeInterval)? {
        let fd = Darwin.open(url.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else { return nil }
        defer { Darwin.close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0,
              (st.st_mode & S_IFMT) == S_IFREG,
              st.st_size >= 0,
              st.st_size <= Int64(Int.max) else {
            return nil
        }
        let mtime = TimeInterval(st.st_mtimespec.tv_sec) + TimeInterval(st.st_mtimespec.tv_nsec) / 1_000_000_000.0
        return (Int(st.st_size), mtime)
    }

    /// AP-01 / AP-14 / IC03A / APL01 / APL06: Zero-buffer APFS clone copy via FileManager.copyItem + atomic replaceItemAt,
    /// verifying BOTH `src` and copied `tmp` are strict regular files (`S_IFREG`, no symlinks/FIFOs/dirs)
    /// and using 3-state `probeFilePresence` on `dst`!
    private static func atomicCloneFile(
        from src: URL,
        to dst: URL,
        preserveMtime: TimeInterval,
        isStillAllowed: () -> Bool = { true }
    ) -> Bool {
        guard probeFilePresence(at: src) == .present else { return false }
        let fm = FileManager.default
        let tmp = dst.deletingLastPathComponent().appendingPathComponent(".xy_tmp_\(UUID().uuidString)")
        defer {
            if fm.fileExists(atPath: tmp.path) {
                try? fm.removeItem(at: tmp)
            }
        }
        do {
            guard isStillAllowed() else { return false }
            try fm.copyItem(at: src, to: tmp)
            guard probeFilePresence(at: tmp) == .present else { return false }
            if preserveMtime > 0 {
                try? fm.setAttributes([.modificationDate: Date(timeIntervalSince1970: preserveMtime)], ofItemAtPath: tmp.path)
            }
            guard isStillAllowed() else { return false }
            switch probeFilePresence(at: dst) {
            case .error:
                return false
            case .present:
                _ = try fm.replaceItemAt(dst, withItemAt: tmp, backupItemName: nil, options: [.usingNewMetadataOnly])
            case .missing:
                try fm.moveItem(at: tmp, to: dst)
            }
            return true
        } catch {
            return false
        }
    }

    public enum ExtensionStageOutcome {
        case ok(StagedExtensionHostData)
        case failure(String)
    }

    /// IC07B + IC03: Pure read-only harvest of App Group extension data into memory without touching Host files,
    /// serialized under `.xy_appgroup_tx.lock` so Extension writes never race mid-read!
    public static func stageExtensionDataForHost(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        includePrefs: Bool,
        includeUserFreq: Bool
    ) -> ExtensionStageOutcome {
        return stageExtensionDataForHostImpl(
            privateDir: privateDir,
            engine: engine,
            includePrefs: includePrefs,
            includeUserFreq: includeUserFreq,
            alreadyHoldingTxLock: false
        )
    }

    private static func stageExtensionDataForHostImpl(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        includePrefs: Bool,
        includeUserFreq: Bool,
        alreadyHoldingTxLock: Bool,
        deferUserdbMerge: Bool = false
    ) -> ExtensionStageOutcome {
        #if os(macOS)
        guard case .ok(let profileKey, let hostDataDir, let hasLegacy) = resolveHostProfile(privateDir: privateDir, engine: engine) else {
            return .failure("检测到异常旧会话文件 (auth_session.json)")
        }
        return .ok(StagedExtensionHostData(
            profileKey: profileKey,
            personalDir: hostDataDir,
            hasLegacySession: hasLegacy,
            prefsOrigBytes: nil,
            prefsMergedBytes: nil,
            prefsChanged: false,
            freqOrigBytes: nil,
            freqMergedBytes: nil,
            freqChanged: false,
            bigramsOrigBytes: nil,
            bigramsMergedBytes: nil,
            bigramsChanged: false,
            evolutionOrigBytes: nil,
            evolutionMergedBytes: nil,
            evolutionChanged: false,
            groupFreqOrigBytes: nil,
            groupBigramsOrigBytes: nil,
            groupEvolutionOrigBytes: nil
        ))
        #else
        if !alreadyHoldingTxLock {
            publishLock.lock()
        }
        defer {
            if !alreadyHoldingTxLock {
                publishLock.unlock()
            }
        }
        guard let groupDir = appGroupDataDirectory(),
              let txLockUrl = ensureAppGroupTxLock(in: groupDir) else {
            return .failure("App Group 共享容器不可用，已中止上传以防遗漏键盘扩展数据")
        }
        guard case .ok(let profileKey, let hostDataDir, let hasLegacy) = resolveHostProfile(privateDir: privateDir, engine: engine) else {
            return .failure("检测到异常旧会话文件 (auth_session.json)，已中止合并")
        }
        let groupProfDir = groupProfileDir(in: groupDir, profileKey: profileKey)
        let coordinator = NSFileCoordinator(filePresenter: nil)

        var prefsOrig: Data? = nil
        var prefsMerged: Data? = nil
        var prefsChanged = false
        var freqOrig: Data? = nil
        var freqMerged: Data? = nil
        var freqChanged = false
        var bigramsOrig: Data? = nil
        var bigramsMerged: Data? = nil
        var bigramsChanged = false
        var evolutionOrig: Data? = nil
        var evolutionMerged: Data? = nil
        var evolutionChanged = false
        var groupFreqOrig: Data? = nil
        var groupBigramsOrig: Data? = nil
        var groupEvolutionOrig: Data? = nil
        var stepErr: String? = nil

        let hostPrefsRes: BoundedReadResult
        if includePrefs {
            hostPrefsRes = readBoundedFile(at: hostDataDir.appendingPathComponent("candidate_prefs.json"))
            if case .failed = hostPrefsRes {
                return .failure("读取本机候选偏好文件失败")
            }
            prefsOrig = dataOf(hostPrefsRes)
            prefsMerged = prefsOrig
        } else {
            hostPrefsRes = .missing
        }

        let hostFreqRes: BoundedReadResult
        let hostBigramsRes: BoundedReadResult
        let hostEvolutionRes: BoundedReadResult
        if includeUserFreq {
            hostFreqRes = readBoundedFile(at: hostDataDir.appendingPathComponent("builtin_user_freq.json"), maxBytes: maxUserFreqBytes)
            if case .failed = hostFreqRes {
                return .failure("读取本机学习词频文件失败")
            }
            freqOrig = dataOf(hostFreqRes)
            freqMerged = freqOrig

            hostBigramsRes = readBoundedFile(at: hostDataDir.appendingPathComponent("builtin_user_bigrams.json"), maxBytes: maxUserFreqBytes)
            if case .failed = hostBigramsRes {
                return .failure("读取本机二元联想词频文件失败")
            }
            bigramsOrig = dataOf(hostBigramsRes)
            bigramsMerged = bigramsOrig

            hostEvolutionRes = readBoundedFile(at: hostDataDir.appendingPathComponent("builtin_user_evolution.json"), maxBytes: maxUserFreqBytes)
            if case .failed = hostEvolutionRes {
                return .failure("读取本机自进化词库文件失败")
            }
            evolutionOrig = dataOf(hostEvolutionRes)
            evolutionMerged = evolutionOrig
        } else {
            hostFreqRes = .missing
            hostBigramsRes = .missing
            hostEvolutionRes = .missing
        }

        var txErr: NSError?
        func executeStageRead(exclusiveLockHeld: Bool) -> Bool {
            // R7-24 + R8-26: NEVER mutate/recover mirror tx journal inside a shared read lock!
            if includeUserFreq && hasPendingMirrorUserdbTxJournal(in: groupProfDir) {
                if !exclusiveLockHeld {
                    return false // Signal caller to upgrade to exclusive `.forMerging` write lock!
                }
                if !recoverMirrorUserdbTxJournalLocked(in: groupProfDir) {
                    stepErr = "恢复键盘扩展共享词库事务日志失败，已中止汇总以保护数据"
                    return true
                }
            }
            if includePrefs {
                let groupPrefs = groupProfDir.appendingPathComponent("candidate_prefs.json")
                let groupRes = readBoundedFile(at: groupPrefs)
                switch groupRes {
                case .failed:
                    stepErr = "读取键盘扩展候选偏好失败"
                    return true
                case .missing:
                    break
                case .ok:
                    guard let merged = mergePrefJsonData(base: hostPrefsRes, incoming: groupRes) else {
                        stepErr = "合并键盘扩展候选偏好校验失败"
                        return true
                    }
                    prefsMerged = merged
                    prefsChanged = (merged != prefsOrig)
                }
            }
            if includeUserFreq {
                // R5-18: Jointly read & merge all 3 App Group userdb files so clear watermark & forgotten_words
                // filter each side independently against its own timestamps BEFORE max-merging counts!
                let groupFreqRes = readBoundedFile(at: groupProfDir.appendingPathComponent("builtin_user_freq.json"), maxBytes: maxUserFreqBytes)
                let groupBigramsRes = readBoundedFile(at: groupProfDir.appendingPathComponent("builtin_user_bigrams.json"), maxBytes: maxUserFreqBytes)
                let groupEvoRes = readBoundedFile(at: groupProfDir.appendingPathComponent("builtin_user_evolution.json"), maxBytes: maxUserFreqBytes)
                if case .failed = groupFreqRes { stepErr = "读取键盘扩展学习词频失败"; return true }
                if case .failed = groupBigramsRes { stepErr = "读取键盘扩展二元联想失败"; return true }
                if case .failed = groupEvoRes { stepErr = "读取键盘扩展自进化词库失败"; return true }
                groupFreqOrig = dataOf(groupFreqRes)
                groupBigramsOrig = dataOf(groupBigramsRes)
                groupEvolutionOrig = dataOf(groupEvoRes)
                // R19-20: When `deferUserdbMerge` is true (iCloud 3-way sync), skip premature 2-way
                // `mergeUserdbTripletData(Host, Ext)` so Host + Ext tombstones > 512 KiB do NOT fail
                // before iCloud's newer `cleared_at_ms` gets a chance to prune them in 3-way reconciliation!
                if !deferUserdbMerge {
                    guard let merged = mergeUserdbTripletData(
                        baseFreq: hostFreqRes,
                        baseBigrams: hostBigramsRes,
                        baseEvo: hostEvolutionRes,
                        incomingFreq: groupFreqRes,
                        incomingBigrams: groupBigramsRes,
                        incomingEvo: groupEvoRes
                    ) else {
                        stepErr = "联合合并键盘扩展学习词库校验失败"
                        return true
                    }
                    if let mf = merged.freq {
                        freqMerged = mf
                        freqChanged = (mf != freqOrig)
                    }
                    if let mb = merged.bigrams {
                        bigramsMerged = mb
                        bigramsChanged = (mb != bigramsOrig)
                    }
                    if let me = merged.evo {
                        evolutionMerged = me
                        evolutionChanged = (me != evolutionOrig)
                    }
                }
            }
            return true
        }
        if alreadyHoldingTxLock {
            _ = executeStageRead(exclusiveLockHeld: true)
        } else {
            var needsExclusiveUpgrade = false
            coordinator.coordinate(readingItemAt: txLockUrl, options: .withoutChanges, error: &txErr) { _ in
                if !executeStageRead(exclusiveLockHeld: false) {
                    needsExclusiveUpgrade = true
                }
            }
            if txErr == nil && needsExclusiveUpgrade {
                coordinator.coordinate(writingItemAt: txLockUrl, options: .forMerging, error: &txErr) { _ in
                    _ = executeStageRead(exclusiveLockHeld: true)
                }
            }
        }
        if txErr != nil { return .failure("协调读取键盘扩展共享容器失败") }
        if let e = stepErr { return .failure(e) }

        return .ok(StagedExtensionHostData(
            profileKey: profileKey,
            personalDir: hostDataDir,
            hasLegacySession: hasLegacy,
            prefsOrigBytes: prefsOrig,
            prefsMergedBytes: prefsMerged,
            prefsChanged: prefsChanged,
            freqOrigBytes: freqOrig,
            freqMergedBytes: freqMerged,
            freqChanged: freqChanged,
            bigramsOrigBytes: bigramsOrig,
            bigramsMergedBytes: bigramsMerged,
            bigramsChanged: bigramsChanged,
            evolutionOrigBytes: evolutionOrig,
            evolutionMergedBytes: evolutionMerged,
            evolutionChanged: evolutionChanged,
            groupFreqOrigBytes: groupFreqOrig,
            groupBigramsOrigBytes: groupBigramsOrig,
            groupEvolutionOrigBytes: groupEvolutionOrig
        ))
        #endif
    }

    /// IC07B: Atomic foreground harvest for Host App (stages both files in memory before writing, rolls back on partial failure).
    @discardableResult
    public static func mergeExtensionDataIntoHost(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        includeUserFreq: Bool
    ) -> Bool {
        return mergeExtensionDataIntoHostImpl(
            privateDir: privateDir,
            engine: engine,
            includeUserFreq: includeUserFreq,
            alreadyHoldingTxLock: false
        )
    }

    /// R30-09 + R32-13 + R32-14: Shared cross-process POSIX `flock` matching Rust `settings::with_settings_lock`
    /// on `<dir>/.xingyu_settings.lock`. Always acquired strictly INNER to App Group `NSFileCoordinator` when nested!
    private static func acquireSettingsFileLock(in dir: URL, timeout: TimeInterval = 10.0) -> Int32 {
        let lockPath = dir.appendingPathComponent(".xingyu_settings.lock").path
        let fd = open(lockPath, O_CREAT | O_RDWR, S_IRUSR | S_IWUSR)
        guard fd >= 0 else { return -1 }
        let deadline = Date().addingTimeInterval(timeout)
        while true {
            if flock(fd, LOCK_EX | LOCK_NB) == 0 {
                return fd
            }
            if errno == EWOULDBLOCK || errno == EINTR {
                if Date() >= deadline {
                    close(fd)
                    return -1
                }
                Thread.sleep(forTimeInterval: 0.012)
            } else {
                close(fd)
                return -1
            }
        }
    }

    private static func releaseSettingsFileLock(_ fd: inout Int32) {
        if fd >= 0 {
            _ = flock(fd, LOCK_UN)
            close(fd)
            fd = -1
        }
    }

    private static func mergeExtensionDataIntoHostImpl(
        privateDir: URL,
        engine: XingYuEngine? = nil,
        includeUserFreq: Bool,
        alreadyHoldingTxLock: Bool
    ) -> Bool {
        #if os(macOS)
        return true
        #else
        let fm = FileManager.default
        // R32-13: Hold `.xingyu_settings.lock` (strictly INNER to App Group `NSFileCoordinator`)
        // continuously across Rust `.xy_e2ee_tx.journal` recovery check, Host file reads, merge,
        // and atomic write-back so concurrent Rust writes can NEVER be clobbered!
        func performLockedHostMerge() -> Bool {
            // R34-14: Snapshot engine profile identity strictly OUTSIDE `.xingyu_settings.lock` so Swift
            // NEVER acquires Rust `core.lock()` while holding `.xingyu_settings.lock` (eliminates ABBA deadlock)!
            var engineProfileSnap: (profileKey: String, personalDirPath: String, hasLegacy: Bool)? = nil
            if let eng = engine {
                guard case .ok(let engKey, let engDir, let engLegacy) = resolveHostProfile(privateDir: privateDir, engine: eng) else {
                    return false
                }
                engineProfileSnap = (engKey, engDir.standardizedFileURL.path, engLegacy)
            }

            var lockFd = acquireSettingsFileLock(in: privateDir)
            guard lockFd >= 0 else { return false }
            defer { releaseSettingsFileLock(&lockFd) }

            let rustTxJournal = privateDir.appendingPathComponent(".xy_e2ee_tx.journal")
            if fm.fileExists(atPath: rustTxJournal.path) {
                releaseSettingsFileLock(&lockFd)
                let recOk = engine?.reloadSettings() ?? false
                guard recOk else { return false }
                if let eng = engine {
                    guard case .ok(let engKey, let engDir, let engLegacy) = resolveHostProfile(privateDir: privateDir, engine: eng) else {
                        return false
                    }
                    engineProfileSnap = (engKey, engDir.standardizedFileURL.path, engLegacy)
                }
                lockFd = acquireSettingsFileLock(in: privateDir)
                guard lockFd >= 0, !fm.fileExists(atPath: rustTxJournal.path) else {
                    return false
                }
            }
            if fm.fileExists(atPath: privateDir.appendingPathComponent("profile_switch.journal").path) {
                return false
            }

            // R34-14: Verify live disk profile strictly with `engine: nil` (ZERO Rust `core.lock()` inside file lock!)
            // and confirm it still matches our pre-lock engine identity snapshot!
            guard case .ok(let diskKey, let diskDir, let diskLegacy) = resolveHostProfile(privateDir: privateDir, engine: nil) else {
                return false
            }
            if let snap = engineProfileSnap {
                guard diskKey == snap.profileKey
                    && diskDir.standardizedFileURL.path == snap.personalDirPath
                    && diskLegacy == snap.hasLegacy else {
                    return false
                }
            }

            switch stageExtensionDataForHostImpl(
                privateDir: privateDir,
                engine: nil,
                includePrefs: true,
                includeUserFreq: includeUserFreq,
                alreadyHoldingTxLock: true
            ) {
            case .failure:
                return false
            case .ok(let staged):
                do {
                    try fm.createDirectory(at: staged.personalDir, withIntermediateDirectories: true)
                } catch {
                    return false
                }
                let targets: [(url: URL, changed: Bool, merged: Data?, orig: Data?, isUserdb: Bool)] = [
                    (staged.personalDir.appendingPathComponent("candidate_prefs.json"), staged.prefsChanged, staged.prefsMergedBytes, staged.prefsOrigBytes, false),
                    (staged.personalDir.appendingPathComponent("builtin_user_freq.json"), staged.freqChanged, staged.freqMergedBytes, staged.freqOrigBytes, true),
                    (staged.personalDir.appendingPathComponent("builtin_user_bigrams.json"), staged.bigramsChanged, staged.bigramsMergedBytes, staged.bigramsOrigBytes, true),
                    (staged.personalDir.appendingPathComponent("builtin_user_evolution.json"), staged.evolutionChanged, staged.evolutionMergedBytes, staged.evolutionOrigBytes, true),
                ]
                let changedTargets = targets.filter { $0.changed && $0.merged != nil }
                if changedTargets.isEmpty {
                    return true
                }
                // R33-14: Persist durable Rust-compatible `.xy_e2ee_tx.journal` (`settings-hostmerge-*`)
                // BEFORE writing the first target file so a mid-merge crash rolls back ALL 4 files atomically!
                let txId = "settings-hostmerge-\(UUID().uuidString)"
                let journalEntries: [[String: Any]] = changedTargets.map { t in
                    var entry: [String: Any] = [
                        "path": t.url.path,
                        "is_userdb": t.isUserdb,
                    ]
                    if let orig = t.orig {
                        entry["orig_bytes"] = orig.map { Int($0) }
                    } else {
                        entry["orig_bytes"] = NSNull()
                    }
                    return entry
                }
                let preJournal: [String: Any] = [
                    "tx_id": txId,
                    "committed": false,
                    "entries": journalEntries,
                ]
                guard let preJournalBytes = try? JSONSerialization.data(withJSONObject: preJournal, options: []),
                      (try? preJournalBytes.write(to: rustTxJournal, options: .atomic)) != nil,
                      (try? Data(contentsOf: rustTxJournal)) == preJournalBytes else {
                    return false
                }
                var written: [(url: URL, orig: Data?)] = []
                do {
                    for t in changedTargets {
                        if let bytes = t.merged {
                            try bytes.write(to: t.url, options: .atomic)
                            written.append((t.url, t.orig))
                        }
                    }
                    let committedJournal: [String: Any] = [
                        "tx_id": txId,
                        "committed": true,
                        "entries": [],
                    ]
                    let committedBytes = try JSONSerialization.data(withJSONObject: committedJournal, options: [])
                    try committedBytes.write(to: rustTxJournal, options: .atomic)
                    try? fm.removeItem(at: rustTxJournal)
                    return true
                } catch {
                    var restoredAll = true
                    for w in written.reversed() {
                        do {
                            if let orig = w.orig {
                                try orig.write(to: w.url, options: .atomic)
                                if (try? Data(contentsOf: w.url)) != orig { restoredAll = false }
                            } else if fm.fileExists(atPath: w.url.path) {
                                try fm.removeItem(at: w.url)
                                if fm.fileExists(atPath: w.url.path) { restoredAll = false }
                            }
                        } catch {
                            restoredAll = false
                        }
                    }
                    if restoredAll {
                        try? fm.removeItem(at: rustTxJournal)
                    }
                    return false
                }
            }
        }

        if alreadyHoldingTxLock {
            return performLockedHostMerge()
        }
        publishLock.lock()
        defer { publishLock.unlock() }
        guard let groupDir = appGroupDataDirectory(),
              let txLockUrl = ensureAppGroupTxLock(in: groupDir) else {
            return false
        }
        let coordinator = NSFileCoordinator(filePresenter: nil)
        var txErr: NSError?
        var ok = false
        coordinator.coordinate(writingItemAt: txLockUrl, options: .forMerging, error: &txErr) { _ in
            ok = performLockedHostMerge()
        }
        return txErr == nil && ok
        #endif
    }

    /// R2-09 (SYNC07): Single coordinated `.xy_appgroup_tx.lock` transaction for E2EE Phase 3 on iOS:
    /// holds `publishLock` + exclusive App Group coordinator lock continuously across:
    /// (1) final Extension -> Host harvest -> (2) Host engine userdb reload -> (3) Host E2EE commit ->
    /// (4) forced `replaceGroupUserdb: true` App Group publish, preventing KeyboardExtension writes from
    /// interleaving between final harvest and group replacement!
    public static func runCoordinatedHostE2eeCommit(
        privateDir: URL,
        engine: XingYuEngine,
        includeUserFreq: Bool,
        commitHost: () -> Bool
    ) -> (harvestOk: Bool, reloadOk: Bool, committed: Bool, publishOk: Bool) {
        #if os(macOS)
        let ok = commitHost()
        return (true, true, ok, ok)
        #else
        publishLock.lock()
        defer { publishLock.unlock() }
        guard let groupDir = appGroupDataDirectory(),
              let txLockUrl = ensureAppGroupTxLock(in: groupDir) else {
            return (false, false, false, false)
        }
        let coordinator = NSFileCoordinator(filePresenter: nil)
        var txErr: NSError?
        var harvestOk = false
        var reloadOk = false
        var committed = false
        var publishOk = false
        coordinator.coordinate(writingItemAt: txLockUrl, options: .forMerging, error: &txErr) { _ in
            harvestOk = mergeExtensionDataIntoHostImpl(
                privateDir: privateDir,
                engine: engine,
                includeUserFreq: includeUserFreq,
                alreadyHoldingTxLock: true
            )
            guard harvestOk else { return }
            if includeUserFreq {
                reloadOk = engine.replaceUserFreqFromDisk()
                guard reloadOk else { return }
            } else {
                reloadOk = true
            }
            committed = commitHost()
            guard committed else { return }
            // R4-23 + R5-19: Replace shared group userdb when `includeUserFreq == true`, WITHOUT bumping
            // `userdb_reset_gen` (which is reserved strictly for genuine clear/reset/forget so un-mirrored
            // private extension typing is never dropped by ordinary E2EE sync!).
            let pub = publishSanitizedSnapshotFromHostWithRollbackImpl(
                privateDir: privateDir,
                engine: engine,
                isRemoteApply: false,
                replaceGroupUserdb: includeUserFreq,
                bumpResetGen: false,
                isStillAuthorized: { true },
                alreadyHoldingTxLock: true
            )
            publishOk = (pub.result == .ok)
        }
        if txErr != nil {
            return (false, false, false, false)
        }
        return (harvestOk, reloadOk, committed, publishOk)
        #endif
    }

    /// B16A + PRIV01-D2 + AP04-R1 + AP02-R3-05: Distinguishes `.synced` vs `.noHostSnapshotYet` (first-time Full Access
    /// before Host App has saved/published) vs `.failed`.
    @discardableResult
    public static func syncReadOnlySnapshotFromHost(
        into privateDir: URL,
        force: Bool = false,
        isStillAllowed: () -> Bool = { true }
    ) -> Bool {
        return syncReadOnlySnapshotFromHostDetailed(into: privateDir, force: force, isStillAllowed: isStillAllowed) == .synced
    }

    /// AG01C: Transactional Extension profile switch + personal-file + extra_dicts sync + engine reload!
    /// - Reads ALL App Group files consistently under `.xy_appgroup_tx.lock` BEFORE mutating any Extension file.
    /// - Snapshots ALL root files (`settings.json`, `mobile_quick_overrides.json`, personal files) AND `extra_dicts/*.dict.yaml`
    ///   before any mutation, with a strict `fromKey|toKey|hadMarker|STAGING` undo journal.
    /// - Startup recovery ALWAYS undoes any `STAGING` journal (even if `marker == toKey`!), restoring full `fromCache`
    ///   + original marker + both `reloadEngine()` and `replaceEngineFreq()`.
    /// - Verifies BOTH `reloadEngine()` and `replaceEngineFreq()` on commit AND runs both without short-circuiting on rollback;
    ///   rolls back cleanly even if final journal removal fails!
    public static func syncReadOnlySnapshotFromHostDetailed(
        into privateDir: URL,
        force: Bool = false,
        isStillAllowed: () -> Bool = { true },
        onTargetProfileConfirmed: ((String, Bool) -> Void)? = nil,
        reloadEngine: (() -> Bool)? = nil,
        replaceEngineFreq: (() -> Bool)? = nil
    ) -> HostSyncOutcome {
        extensionStorageLock.lock()
        defer { extensionStorageLock.unlock() }
        // A03: Drain temporary Foundation buffers immediately to keep iOS Keyboard Extension well below Jetsam!
        return autoreleasepool {
            syncReadOnlySnapshotFromHostDetailedLocked(
                into: privateDir,
                force: force,
                isStillAllowed: isStillAllowed,
                onTargetProfileConfirmed: onTargetProfileConfirmed,
                reloadEngine: reloadEngine,
                replaceEngineFreq: replaceEngineFreq
            )
        }
    }

    /// R32-01: Public crash-recovery entry point invoked by Extension sync callers BEFORE calling
    /// `eng.flushUserFreq()` so a leftover `profile_switch.journal` from an earlier crash never
    /// deadlocks pre-sync flushing!
    @discardableResult
    public static func recoverInterruptedExtensionSwitchIfNeeded(
        in privateDir: URL,
        reloadEngine: (() -> Bool)? = nil,
        replaceEngineFreq: (() -> Bool)? = nil
    ) -> Bool {
        extensionStorageLock.lock()
        defer { extensionStorageLock.unlock() }
        return autoreleasepool {
            recoverInterruptedExtensionSwitchLocked(
                in: privateDir,
                reloadEngine: reloadEngine,
                replaceEngineFreq: replaceEngineFreq
            ) != nil
        }
    }

    private static func recoverInterruptedExtensionSwitchLocked(
        in privateDir: URL,
        reloadEngine: (() -> Bool)?,
        replaceEngineFreq: (() -> Bool)?
    ) -> (prevKey: String, hadMarker: Bool)? {
        let dirKey = privateDir.standardizedFileURL.path
        let dstEnv = privateDir.appendingPathComponent("host_snapshot.json")
        let unknownMeta = HostMeta(known: false, aiRequiresToken: true, syncUserdb: false, profileKey: "local")
        let fm = FileManager.default
        let marker = privateDir.appendingPathComponent("active_profile_key.txt")
        let journal = privateDir.appendingPathComponent("profile_switch.journal")
        let cacheRoot = privateDir.appendingPathComponent("profile_cache", isDirectory: true)
        let extExtraDir = privateDir.appendingPathComponent("extra_dicts", isDirectory: true)
        let personalFiles = ["candidate_prefs.json", "builtin_user_freq.json", "builtin_user_bigrams.json", "builtin_user_evolution.json", "applied_userdb_reset_gen.txt", "custom_phrases.json", "deleted_custom_phrases.json"]
        let allRollbackFiles = ["settings.json", "mobile_quick_overrides.json"] + personalFiles

        var lockFd: Int32 = -1
        defer { releaseSettingsFileLock(&lockFd) }

        var prevKey: String
        var hadMarker: Bool
        switch readBoundedFile(at: marker, maxBytes: 256) {
        case .missing:
            prevKey = "local"
            hadMarker = false
        case .failed:
            return nil
        case .ok(let data):
            guard let s = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  isValidProfileKey(s) else {
                return nil
            }
            prevKey = s
            hadMarker = true
        }

        switch readBoundedFile(at: journal, maxBytes: 256) {
        case .failed:
            return nil
        case .missing:
            return (prevKey, hadMarker)
        case .ok(let jData):
            guard let raw = String(data: jData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) else {
                return nil
            }
            let parts = raw.split(separator: "|", omittingEmptySubsequences: false).map(String.init)
            let fromKey: String
            let toKey: String
            let origHadMarker: Bool
            let requireFullSnap: Bool
            if parts.count == 4, isValidProfileKey(parts[0]), isValidProfileKey(parts[1]),
               (parts[2] == "0" || parts[2] == "1"), parts[3] == "STAGING" {
                fromKey = parts[0]
                toKey = parts[1]
                origHadMarker = (parts[2] == "1")
                requireFullSnap = true
            } else if parts.count == 2, isValidProfileKey(parts[0]), isValidProfileKey(parts[1]) {
                fromKey = parts[0]
                toKey = parts[1]
                origHadMarker = (fromKey != "local")
                requireFullSnap = false
            } else {
                return nil
            }
            guard prevKey == fromKey || prevKey == toKey else {
                return nil
            }
            let fromCache = cacheRoot.appendingPathComponent(fromKey, isDirectory: true)
            let hasFullSnap = fm.fileExists(atPath: fromCache.appendingPathComponent(".full_snap_v2").path)
            if requireFullSnap && !hasFullSnap {
                return nil
            }
            lockFd = acquireSettingsFileLock(in: privateDir)
            guard lockFd >= 0 else { return nil }
            let filesToRecover = hasFullSnap ? allRollbackFiles : personalFiles
            for fname in filesToRecover {
                let src = fromCache.appendingPathComponent(fname)
                let dst = privateDir.appendingPathComponent(fname)
                let limit = (fname == "mobile_quick_overrides.json") ? (16 * 1024) : maxBytesForPersonalFile(fname)
                switch readBoundedFile(at: src, maxBytes: limit) {
                case .ok(let bytes):
                    do {
                        try bytes.write(to: dst, options: .atomic)
                        guard (try? Data(contentsOf: dst)) == bytes else { return nil }
                    } catch { return nil }
                case .missing:
                    if fm.fileExists(atPath: dst.path) {
                        do { try fm.removeItem(at: dst) } catch { return nil }
                    }
                case .failed:
                    return nil
                }
            }
            if hasFullSnap {
                let fromExtraCache = fromCache.appendingPathComponent("extra_dicts", isDirectory: true)
                do { try fm.createDirectory(at: extExtraDir, withIntermediateDirectories: true) } catch { return nil }
                guard let recoverExtraIds = discoverExtraDictIds(in: [fromExtraCache, extExtraDir], fm: fm) else {
                    return nil
                }
                var recoveredTotalExtraBytes = 0
                for id in recoverExtraIds {
                    let fname = "\(id).dict.yaml"
                    let src = fromExtraCache.appendingPathComponent(fname)
                    let dst = extExtraDir.appendingPathComponent(fname)
                    switch probeFilePresence(at: src) {
                    case .error:
                        return nil
                    case .present:
                        guard let metaSrc = fileSizeAndMtime(at: src) else { return nil }
                        if metaSrc.size > maxExtensionExtraDictBytes
                            || (recoveredTotalExtraBytes + metaSrc.size) > maxExtensionTotalExtraDictBytes {
                            switch probeFilePresence(at: dst) {
                            case .error: return nil
                            case .present: do { try fm.removeItem(at: dst) } catch { return nil }
                            case .missing: break
                            }
                            continue
                        }
                        recoveredTotalExtraBytes += metaSrc.size
                        guard atomicCloneFile(from: src, to: dst, preserveMtime: metaSrc.mtime) else { return nil }
                    case .missing:
                        switch probeFilePresence(at: dst) {
                        case .error: return nil
                        case .present: do { try fm.removeItem(at: dst) } catch { return nil }
                        case .missing: break
                        }
                    }
                }
            }
            if origHadMarker {
                do {
                    try Data(fromKey.utf8).write(to: marker, options: .atomic)
                    guard readMarkerState(at: marker) == .valid(fromKey) else { return nil }
                } catch { return nil }
            } else if fm.fileExists(atPath: marker.path) {
                do { try fm.removeItem(at: marker) } catch { return nil }
            }
            releaseSettingsFileLock(&lockFd)
            let r1 = reloadEngine?() ?? true
            let r2 = replaceEngineFreq?() ?? true
            guard r1 && r2 else { return nil }
            invalidatedEnvDirs.insert(dirKey)
            if fm.fileExists(atPath: dstEnv.path) {
                do { try fm.removeItem(at: dstEnv) } catch { return nil }
            }
            var journalRemoveFailed = false
            metaCacheLock.lock()
            cachedHostMetaByDir[dirKey] = unknownMeta
            metaCacheGenByDir[dirKey] = (metaCacheGenByDir[dirKey] ?? 0) &+ 1
            do {
                try fm.removeItem(at: journal)
            } catch {
                journalRemoveFailed = true
            }
            metaCacheLock.unlock()
            if journalRemoveFailed { return nil }
            return (fromKey, origHadMarker)
        }
    }

    private static func syncReadOnlySnapshotFromHostDetailedLocked(
        into privateDir: URL,
        force: Bool = false,
        isStillAllowed: () -> Bool = { true },
        onTargetProfileConfirmed: ((String, Bool) -> Void)? = nil,
        reloadEngine: (() -> Bool)? = nil,
        replaceEngineFreq: (() -> Bool)? = nil
    ) -> HostSyncOutcome {

        let dirKey = privateDir.standardizedFileURL.path
        let dstEnv = privateDir.appendingPathComponent("host_snapshot.json")
        let unknownMeta = HostMeta(known: false, aiRequiresToken: true, syncUserdb: false, profileKey: "local")
        let fm = FileManager.default

        // APL04: Always reclaim any orphaned `.xy_ext_stage_*` / `.xy_ext_bak_*` dirs immediately after acquiring
        // `extensionStorageLock` (BEFORE reading marker/journal, so even repeated early recovery failures never leak)!
        reclaimOrphanedExtTempDirs(in: privateDir, excluding: [], fm: fm)

        func failSync(_ outcome: HostSyncOutcome = .failed) -> HostSyncOutcome {
            invalidatedEnvDirs.insert(dirKey)
            updateCachedHostMeta(unknownMeta, forDirKey: dirKey)
            if fm.fileExists(atPath: dstEnv.path) {
                do { try fm.removeItem(at: dstEnv) } catch {
                    try? Data().write(to: dstEnv, options: .atomic)
                }
            }
            lastSyncGroupFpByDir.removeValue(forKey: dirKey)
            return outcome
        }

        let marker = privateDir.appendingPathComponent("active_profile_key.txt")
        let journal = privateDir.appendingPathComponent("profile_switch.journal")
        let cacheRoot = privateDir.appendingPathComponent("profile_cache", isDirectory: true)
        let extExtraDir = privateDir.appendingPathComponent("extra_dicts", isDirectory: true)
        let personalFiles = ["candidate_prefs.json", "builtin_user_freq.json", "builtin_user_bigrams.json", "builtin_user_evolution.json", "applied_userdb_reset_gen.txt", "custom_phrases.json", "deleted_custom_phrases.json"]
        let allRollbackFiles = ["settings.json", "mobile_quick_overrides.json"] + personalFiles

        // R30-09 + R32-01: Delegate interrupted-journal recovery to the shared helper, then manage
        // `.xingyu_settings.lock` via class-level helpers across Stages 1-4a & rollback!
        guard let recoveredState = recoverInterruptedExtensionSwitchLocked(
            in: privateDir,
            reloadEngine: reloadEngine,
            replaceEngineFreq: replaceEngineFreq
        ) else {
            return failSync()
        }
        var prevKey = recoveredState.prevKey
        var hadMarker = recoveredState.hadMarker

        var settingsLockFd: Int32 = -1
        func acquireSettingsFileLock() -> Bool {
            if settingsLockFd >= 0 { return true }
            settingsLockFd = Self.acquireSettingsFileLock(in: privateDir)
            return settingsLockFd >= 0
        }
        func releaseSettingsFileLock() {
            Self.releaseSettingsFileLock(&settingsLockFd)
        }
        defer { releaseSettingsFileLock() }

        guard isStillAllowed() else {
            return failSync()
        }

        guard let groupDir = appGroupDataDirectory(),
              let txLockUrl = ensureAppGroupTxLock(in: groupDir) else {
            return failSync()
        }
        // R2-D02: Zero wall-clock reliance! Compare exact (envMtime, extraMod, profMod) captured INSIDE Stage 0 txLockUrl
        // plus exact `host_snapshot.json` bytes; ANY change to snapshot, extra_dicts, OR profile dir (prefs/phrases/freq) syncs immediately!
        if !force && !invalidatedEnvDirs.contains(dirKey),
           let saved = lastSyncGroupFpByDir[dirKey] {
            let groupEnvUrl = groupDir.appendingPathComponent("host_snapshot.json")
            let groupExtraDir = groupDir.appendingPathComponent("extra_dicts", isDirectory: true)
            let groupProfDirFast = groupDir.appendingPathComponent("profiles", isDirectory: true)
                .appendingPathComponent(saved.profileKey, isDirectory: true)
            if case .ok(let gBytes) = readBoundedFile(at: groupEnvUrl),
               case .ok(let lBytes) = readBoundedFile(at: dstEnv),
               gBytes == lBytes,
               let gMeta = fileSizeAndMtime(at: groupEnvUrl),
               gMeta.mtime == saved.envMtime {
                let extraMod = (try? fm.attributesOfItem(atPath: groupExtraDir.path)[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
                let profMod = (try? fm.attributesOfItem(atPath: groupProfDirFast.path)[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
                if extraMod == saved.extraMod && profMod == saved.profMod {
                    return .synced
                }
            }
        }
        let coordinator = NSFileCoordinator(filePresenter: nil)

        // Stage 0: Read ALL App Group payloads & clone extra_dicts into a private staging dir atomically under `.xy_appgroup_tx.lock`!
        let extStageDir = privateDir.appendingPathComponent(".xy_ext_stage_\(UUID().uuidString)", isDirectory: true)
        defer {
            if fm.fileExists(atPath: extStageDir.path) {
                try? fm.removeItem(at: extStageDir)
            }
        }
        enum StagedExtraAction {
            case delete
            case unchanged
            case copyFrom(url: URL, mtime: TimeInterval, size: Int)
        }

        var hostMeta: HostMeta? = nil
        var envBytes: Data? = nil
        var parsedSettings: [String: Any]? = nil
        var parsedQuickTs: [String: Int64] = [:]
        var envMissing = false
        var stagedPhrasesRes: BoundedReadResult = .missing
        var stagedPrefsRes: BoundedReadResult = .missing
        var stagedFreqRes: BoundedReadResult = .missing
        var stagedBigramsRes: BoundedReadResult = .missing
        var stagedEvolutionRes: BoundedReadResult = .missing
        var stagedExtraActions: [String: StagedExtraAction] = [:]
        var stagedGroupEnvMtime: TimeInterval = -1
        var stagedGroupExtraMod: TimeInterval = 0
        var stagedGroupProfMod: TimeInterval = 0
        var readStageOk = false

        var txErr: NSError?
        var needsExclusiveJournalUpgrade = false
        func performAppGroupReadStage(exclusiveLockHeld: Bool) {
            guard isStillAllowed() else { return }
            let srcEnv = groupDir.appendingPathComponent("host_snapshot.json")
            let envRead = readBoundedFile(at: srcEnv)
            if case .missing = envRead {
                envMissing = true
                return
            }
            guard case .ok(let data) = envRead,
                  let parsed = parseEnvelope(at: srcEnv),
                  let envMeta = fileSizeAndMtime(at: srcEnv) else { return }
            let groupProfDir = groupProfileDir(in: groupDir, profileKey: parsed.meta.profileKey)
            // R7-24 + R8-26: NEVER mutate/recover mirror tx journal inside a shared `.withoutChanges` read lock!
            if parsed.meta.syncUserdb && hasPendingMirrorUserdbTxJournal(in: groupProfDir) {
                if !exclusiveLockHeld {
                    needsExclusiveJournalUpgrade = true
                    return
                }
                guard recoverMirrorUserdbTxJournalLocked(in: groupProfDir) else {
                    return
                }
            }
            envBytes = data
            hostMeta = parsed.meta
            parsedSettings = parsed.settings
            parsedQuickTs = parsed.quickFieldTs
            stagedGroupEnvMtime = envMeta.mtime
            stagedGroupProfMod = (try? fm.attributesOfItem(atPath: groupProfDir.path)[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
            stagedPhrasesRes = readBoundedFile(at: groupProfDir.appendingPathComponent("custom_phrases.json"), maxBytes: maxSnapshotBytes)
            if case .failed = stagedPhrasesRes { return }
            stagedPrefsRes = readBoundedFile(at: groupProfDir.appendingPathComponent("candidate_prefs.json"))
            if case .failed = stagedPrefsRes { return }
            if parsed.meta.syncUserdb {
                stagedFreqRes = readBoundedFile(at: groupProfDir.appendingPathComponent("builtin_user_freq.json"), maxBytes: maxUserFreqBytes)
                if case .failed = stagedFreqRes { return }
                stagedBigramsRes = readBoundedFile(at: groupProfDir.appendingPathComponent("builtin_user_bigrams.json"), maxBytes: maxUserFreqBytes)
                if case .failed = stagedBigramsRes { return }
                stagedEvolutionRes = readBoundedFile(at: groupProfDir.appendingPathComponent("builtin_user_evolution.json"), maxBytes: maxUserFreqBytes)
                if case .failed = stagedEvolutionRes { return }
            }

            let srcExtraDir = groupDir.appendingPathComponent("extra_dicts", isDirectory: true)
            stagedGroupExtraMod = (try? fm.attributesOfItem(atPath: srcExtraDir.path)[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
            guard let rawSyncExtraIds = discoverExtraDictIds(in: [srcExtraDir, extExtraDir], fm: fm) else {
                return
            }
            // A03: Prioritize enabled extra dicts and enforce an aggregate 4 MiB Jetsam ceiling across ALL synced dicts!
            let enabledOrder = ((parsed.settings["dict"] as? [String: Any])?["enabled_extra_dicts"] as? [String]) ?? []
            let enabledRank: [String: Int] = Dictionary(enabledOrder.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
            let syncExtraIds = rawSyncExtraIds.sorted { a, b in
                let ra = enabledRank[a] ?? Int.max
                let rb = enabledRank[b] ?? Int.max
                return ra != rb ? ra < rb : a < b
            }
            var createdStage = false
            var totalExtExtraBytes = 0
            for id in syncExtraIds {
                guard isStillAllowed() else { return }
                let fname = "\(id).dict.yaml"
                let srcFile = srcExtraDir.appendingPathComponent(fname)
                let curDstFile = extExtraDir.appendingPathComponent(fname)
                switch probeFilePresence(at: srcFile) {
                case .error:
                    return
                case .missing:
                    stagedExtraActions[id] = .delete
                    continue
                case .present:
                    break
                }
                guard let srcFp = fileContentFingerprint(at: srcFile),
                      srcFp.size > 0, srcFp.size <= maxExtraDictBytes else {
                    return
                }
                // AP-01 + A03: Skip dicts exceeding single-file OR aggregate 4 MiB budget in Keyboard Extension!
                if srcFp.size > maxExtensionExtraDictBytes || (totalExtExtraBytes + srcFp.size) > maxExtensionTotalExtraDictBytes {
                    stagedExtraActions[id] = .delete
                    continue
                }
                totalExtExtraBytes += srcFp.size
                switch probeFilePresence(at: curDstFile) {
                case .error:
                    return
                case .present:
                    if let dstFp = fileContentFingerprint(at: curDstFile),
                       dstFp.size == srcFp.size && abs(dstFp.mtime - srcFp.mtime) < 0.001 && dstFp.head == srcFp.head {
                        stagedExtraActions[id] = .unchanged
                        continue
                    }
                case .missing:
                    break
                }
                if !createdStage {
                    do {
                        try fm.createDirectory(at: extStageDir, withIntermediateDirectories: true)
                        createdStage = true
                    } catch {
                        return
                    }
                }
                let stageFile = extStageDir.appendingPathComponent(fname)
                guard atomicCloneFile(from: srcFile, to: stageFile, preserveMtime: srcFp.mtime, isStillAllowed: isStillAllowed) else {
                    return
                }
                stagedExtraActions[id] = .copyFrom(url: stageFile, mtime: srcFp.mtime, size: srcFp.size)
            }
            readStageOk = true
        }
        coordinator.coordinate(readingItemAt: txLockUrl, options: .withoutChanges, error: &txErr) { _ in
            performAppGroupReadStage(exclusiveLockHeld: false)
        }
        if txErr == nil && needsExclusiveJournalUpgrade {
            coordinator.coordinate(writingItemAt: txLockUrl, options: .forMerging, error: &txErr) { _ in
                performAppGroupReadStage(exclusiveLockHeld: true)
            }
        }

        if isStillAllowed() && txErr == nil && envMissing {
            return failSync(.noHostSnapshotYet)
        }
        guard isStillAllowed(),
              txErr == nil,
              readStageOk,
              let meta = hostMeta, meta.known,
              let finalEnvBytes = envBytes,
              let remoteSettings = parsedSettings else {
            return failSync()
        }

        // R31-05 + R31-08: Acquire `.xingyu_settings.lock` BEFORE reading marker or snapshotting ANY
        // root file, recover any pending Rust `.xy_e2ee_tx.journal` on the untouched current profile
        // first (refusing sync if still present!), then re-read marker + snapshot under the lock!
        guard acquireSettingsFileLock() else {
            return failSync()
        }
        let rustTxJournal = privateDir.appendingPathComponent(".xy_e2ee_tx.journal")
        if fm.fileExists(atPath: rustTxJournal.path) {
            releaseSettingsFileLock()
            let recovered = reloadEngine?() ?? false
            guard recovered, acquireSettingsFileLock(), !fm.fileExists(atPath: rustTxJournal.path) else {
                return failSync()
            }
        }
        switch readBoundedFile(at: marker, maxBytes: 256) {
        case .missing:
            prevKey = "local"
            hadMarker = false
        case .failed:
            return failSync()
        case .ok(let data):
            guard let s = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  isValidProfileKey(s) else {
                return failSync()
            }
            prevKey = s
            hadMarker = true
        }

        // Snapshot ALL current root files AND current extra_dicts STRICTLY INSIDE `.xingyu_settings.lock`!
        var prevRootSnapshot: [String: Data] = [:]
        for fname in allRollbackFiles {
            let limit = (fname == "mobile_quick_overrides.json") ? (16 * 1024) : maxBytesForPersonalFile(fname)
            switch readBoundedFile(at: privateDir.appendingPathComponent(fname), maxBytes: limit) {
            case .ok(let bytes): prevRootSnapshot[fname] = bytes
            case .missing: break
            case .failed: return failSync()
            }
        }

        let extBakDir = privateDir.appendingPathComponent(".xy_ext_bak_\(UUID().uuidString)", isDirectory: true)
        var createdExtBakDir = false
        var prevExtraSnapshot: [String: (url: URL, mtime: TimeInterval, size: Int)] = [:]
        do {
            try fm.createDirectory(at: extExtraDir, withIntermediateDirectories: true)
        } catch {
            return failSync()
        }
        guard let discoveredExtIds = discoverExtraDictIds(in: [extExtraDir], fm: fm) else {
            return failSync()
        }
        let allSyncedExtraIds = Array(Set(stagedExtraActions.keys).union(discoveredExtIds)).sorted()
        for id in allSyncedExtraIds {
            let fname = "\(id).dict.yaml"
            let curFile = extExtraDir.appendingPathComponent(fname)
            switch probeFilePresence(at: curFile) {
            case .error:
                if createdExtBakDir { try? fm.removeItem(at: extBakDir) }
                return failSync()
            case .missing:
                break
            case .present:
                guard let metaCur = fileSizeAndMtime(at: curFile) else {
                    if createdExtBakDir { try? fm.removeItem(at: extBakDir) }
                    return failSync()
                }
                // APL03: Never snapshot/restore oversized (>4 MiB) extra dicts into Keyboard Extension cache!
                if metaCur.size > maxExtensionExtraDictBytes {
                    continue
                }
                if !createdExtBakDir {
                    do {
                        try fm.createDirectory(at: extBakDir, withIntermediateDirectories: true)
                        createdExtBakDir = true
                    } catch {
                        return failSync()
                    }
                }
                let bakFile = extBakDir.appendingPathComponent(fname)
                guard atomicCloneFile(from: curFile, to: bakFile, preserveMtime: metaCur.mtime) else {
                    try? fm.removeItem(at: extBakDir)
                    return failSync()
                }
                prevExtraSnapshot[id] = (url: bakFile, mtime: metaCur.mtime, size: metaCur.size)
            }
        }
        defer {
            if createdExtBakDir && fm.fileExists(atPath: extBakDir.path) {
                try? fm.removeItem(at: extBakDir)
            }
        }

        let newKey = meta.profileKey
        let switchingProfile = (prevKey != newKey)
        // R40-01: Notify caller of the validated transaction target profile BEFORE writing
        // `profile_switch.journal`, mutating files, or invoking `reloadEngine`!
        onTargetProfileConfirmed?(newKey, switchingProfile)
        var nextCacheSnapshot: [String: Data] = [:]
        var wroteJournal = false

        // R31-06: UNCONDITIONALLY snapshot `prevCache` + `.full_snap_v2` and write `profile_switch.journal`
        // for BOTH switching-profile AND same-profile syncs so Stage 4 reload callbacks & final `dstEnv`
        // commit ALWAYS have an active write barrier blocking concurrent Rust mutations!
        do {
            let prevCache = cacheRoot.appendingPathComponent(prevKey, isDirectory: true)
            let prevExtraCache = prevCache.appendingPathComponent("extra_dicts", isDirectory: true)
            try fm.createDirectory(at: prevCache, withIntermediateDirectories: true)
            try fm.createDirectory(at: prevExtraCache, withIntermediateDirectories: true)
            if switchingProfile {
                let nextCache = cacheRoot.appendingPathComponent(newKey, isDirectory: true)
                try fm.createDirectory(at: nextCache, withIntermediateDirectories: true)
                for fname in personalFiles {
                    switch readBoundedFile(at: nextCache.appendingPathComponent(fname), maxBytes: maxBytesForPersonalFile(fname)) {
                    case .ok(let bytes): nextCacheSnapshot[fname] = bytes
                    case .missing: break
                    case .failed: return failSync()
                    }
                }
            }
            for fname in allRollbackFiles {
                let pf = prevCache.appendingPathComponent(fname)
                if let bytes = prevRootSnapshot[fname] {
                    try bytes.write(to: pf, options: .atomic)
                } else if fm.fileExists(atPath: pf.path) {
                    try fm.removeItem(at: pf)
                }
            }
            guard let prevCacheDiscovered = discoverExtraDictIds(in: [prevExtraCache], fm: fm) else {
                return failSync()
            }
            let cacheExtraIds = Array(Set(allSyncedExtraIds).union(prevCacheDiscovered)).sorted()
            for id in cacheExtraIds {
                let fname = "\(id).dict.yaml"
                let dstCache = prevExtraCache.appendingPathComponent(fname)
                if let bak = prevExtraSnapshot[id], bak.size <= maxExtensionExtraDictBytes {
                    guard atomicCloneFile(from: bak.url, to: dstCache, preserveMtime: bak.mtime) else {
                        return failSync()
                    }
                } else {
                    switch probeFilePresence(at: dstCache) {
                    case .error: return failSync()
                    case .present: try fm.removeItem(at: dstCache)
                    case .missing: break
                    }
                }
            }
            try Data("2".utf8).write(to: prevCache.appendingPathComponent(".full_snap_v2"), options: .atomic)
            var writeJournalFailed = false
            metaCacheLock.lock()
            do {
                try Data("\(prevKey)|\(newKey)|\(hadMarker ? 1 : 0)|STAGING".utf8).write(to: journal, options: .atomic)
                cachedHostMetaByDir[dirKey] = unknownMeta
                metaCacheGenByDir[dirKey] = (metaCacheGenByDir[dirKey] ?? 0) &+ 1
            } catch {
                writeJournalFailed = true
            }
            metaCacheLock.unlock()
            if writeJournalFailed {
                return failSync()
            }
            wroteJournal = true
        } catch {
            return failSync()
        }

        var markerWasUpdated = false
        func rollbackTransaction() {
            var restoredAll = acquireSettingsFileLock()
            if restoredAll {
                for fname in allRollbackFiles {
                    let rootFile = privateDir.appendingPathComponent(fname)
                    if let bytes = prevRootSnapshot[fname] {
                        do {
                            try bytes.write(to: rootFile, options: .atomic)
                            if (try? Data(contentsOf: rootFile)) != bytes { restoredAll = false }
                        } catch {
                            restoredAll = false
                        }
                    } else if fm.fileExists(atPath: rootFile.path) {
                        do {
                            try fm.removeItem(at: rootFile)
                            if fm.fileExists(atPath: rootFile.path) { restoredAll = false }
                        } catch {
                            restoredAll = false
                        }
                    }
                }
                // AG01C + APL03: Restore/remove extra_dicts/*.dict.yaml from pre-transaction snapshot (<= 4 MiB only)!
                for id in allSyncedExtraIds {
                    let fname = "\(id).dict.yaml"
                    let dstFile = extExtraDir.appendingPathComponent(fname)
                    if let bak = prevExtraSnapshot[id], bak.size <= maxExtensionExtraDictBytes {
                        if !atomicCloneFile(from: bak.url, to: dstFile, preserveMtime: bak.mtime) {
                            restoredAll = false
                        } else if let meta = fileSizeAndMtime(at: dstFile) {
                            if meta.size != bak.size { restoredAll = false }
                        } else {
                            restoredAll = false
                        }
                    } else {
                        switch probeFilePresence(at: dstFile) {
                        case .error:
                            restoredAll = false
                        case .present:
                            do {
                                try fm.removeItem(at: dstFile)
                                if probeFilePresence(at: dstFile) != .missing { restoredAll = false }
                            } catch {
                                restoredAll = false
                            }
                        case .missing:
                            break
                        }
                    }
                }
                if markerWasUpdated {
                    if hadMarker {
                        do {
                            try Data(prevKey.utf8).write(to: marker, options: .atomic)
                            if readMarkerState(at: marker) != .valid(prevKey) { restoredAll = false }
                        } catch {
                            restoredAll = false
                        }
                    } else if fm.fileExists(atPath: marker.path) {
                        do {
                            try fm.removeItem(at: marker)
                            if fm.fileExists(atPath: marker.path) { restoredAll = false }
                        } catch {
                            restoredAll = false
                        }
                    }
                }
            }
            // R30-09: Release `.xingyu_settings.lock` right before calling Rust reload callbacks so
            // `xingyu_reload_settings` can acquire it cleanly while `profile_switch.journal` blocks mutations!
            releaseSettingsFileLock()
            // AG01C: Run BOTH engine reload & freq disk replacement WITHOUT short-circuiting and verify BOTH!
            let r1 = reloadEngine?() ?? true
            let r2 = replaceEngineFreq?() ?? true
            if !r1 || !r2 {
                restoredAll = false
            }
            // AG01C-01: Remove uncommitted `host_snapshot.json` BEFORE deleting `profile_switch.journal`, then
            // atomically reset metadata cache + bump generation + remove journal under `metaCacheLock`!
            invalidatedEnvDirs.insert(dirKey)
            if fm.fileExists(atPath: dstEnv.path) {
                do {
                    try fm.removeItem(at: dstEnv)
                    if fm.fileExists(atPath: dstEnv.path) { restoredAll = false }
                } catch {
                    restoredAll = false
                }
            }
            metaCacheLock.lock()
            pendingMetaPublishDirs.remove(dirKey)
            cachedHostMetaByDir[dirKey] = unknownMeta
            metaCacheGenByDir[dirKey] = (metaCacheGenByDir[dirKey] ?? 0) &+ 1
            if restoredAll && wroteJournal {
                try? fm.removeItem(at: journal)
            }
            metaCacheLock.unlock()
        }

        // Stage 1: If switching profile, swap root personal files to target profile's cache first (WITHOUT updating marker yet!)
        if switchingProfile {
            for fname in personalFiles {
                let rootFile = privateDir.appendingPathComponent(fname)
                if let bytes = nextCacheSnapshot[fname] {
                    do { try bytes.write(to: rootFile, options: .atomic) } catch {
                        rollbackTransaction()
                        return failSync()
                    }
                } else if fm.fileExists(atPath: rootFile.path) {
                    do { try fm.removeItem(at: rootFile) } catch {
                        rollbackTransaction()
                        return failSync()
                    }
                }
            }
        }

        // Stage 2: Write merged settings.json (applying newer local quick overrides) & verify overrides write!
        let dstSettings = privateDir.appendingPathComponent("settings.json")
        var mergedSettings = remoteSettings
        let overridesUrl = privateDir.appendingPathComponent("mobile_quick_overrides.json")
        if let ovData = prevRootSnapshot["mobile_quick_overrides.json"],
           var overrides = (try? JSONSerialization.jsonObject(with: ovData)) as? [String: [String: Any]] {
            var nextInput = (mergedSettings["input"] as? [String: Any]) ?? [:]
            var overridesChanged = false
            for key in ["input_mode", "shuangpin_scheme", "mobile_layout", "one_handed_mode"] {
                guard let entry = overrides[key],
                      let localVal = entry["value"] as? String else { continue }
                let localTs = (entry["updated_at_ms"] as? NSNumber)?.int64Value ?? 0
                let hostFieldTs = parsedQuickTs[key] ?? 0
                if hostFieldTs > localTs {
                    overrides.removeValue(forKey: key)
                    overridesChanged = true
                } else {
                    nextInput[key] = localVal
                }
            }
            mergedSettings["input"] = nextInput
            if overridesChanged {
                guard let cleanOv = try? JSONSerialization.data(withJSONObject: overrides, options: [.sortedKeys]) else {
                    rollbackTransaction()
                    return failSync()
                }
                do {
                    try cleanOv.write(to: overridesUrl, options: .atomic)
                } catch {
                    rollbackTransaction()
                    return failSync()
                }
            }
        }
        guard isStillAllowed(),
              let outSettingsData = try? JSONSerialization.data(withJSONObject: mergedSettings, options: [.sortedKeys]),
              outSettingsData.count <= maxSnapshotBytes else {
            rollbackTransaction()
            return failSync()
        }
        do {
            try outSettingsData.write(to: dstSettings, options: .atomic)
        } catch {
            rollbackTransaction()
            return failSync()
        }

        // Stage 3: Apply staged personal files & extra_dicts into Extension privateDir BEFORE committing marker!
        let dstPhrases = privateDir.appendingPathComponent("custom_phrases.json")
        switch stagedPhrasesRes {
        case .failed:
            rollbackTransaction()
            return failSync()
        case .missing:
            if fm.fileExists(atPath: dstPhrases.path) {
                do { try fm.removeItem(at: dstPhrases) } catch {
                    rollbackTransaction()
                    return failSync()
                }
            }
        case .ok(let pData):
            do { try pData.write(to: dstPhrases, options: .atomic) } catch {
                rollbackTransaction()
                return failSync()
            }
        }

        let dstPrefs = privateDir.appendingPathComponent("candidate_prefs.json")
        if case .ok = stagedPrefsRes {
            let localRes = readBoundedFile(at: dstPrefs)
            guard !localRes.isFailed,
                  let merged = mergePrefJsonData(base: localRes, incoming: stagedPrefsRes) else {
                rollbackTransaction()
                return failSync()
            }
            if merged != dataOf(localRes) {
                do { try merged.write(to: dstPrefs, options: .atomic) } catch {
                    rollbackTransaction()
                    return failSync()
                }
            }
        }

        // R2-D01 + R3-D01 + R6-21: Read per-profile `applied_userdb_reset_gen.txt` and ALWAYS merge the
        // 3 userdb files jointly via `mergeUserdbTripletData` (never per-file max-merge!) so remote clear
        // watermarks & per-word tombstones from E2EE / iCloud never resurrect stale extension counts!
        let appliedResetUrl = privateDir.appendingPathComponent("applied_userdb_reset_gen.txt")
        let prevResetGen = readResetGenFile(at: appliedResetUrl)
            ?? (switchingProfile ? 0 : (parseEnvelope(at: dstEnv).map { $0.meta.syncUserdb ? $0.meta.userdbResetGen : 0 } ?? 0))
        let forceReplaceUserdb = (meta.userdbResetGen > prevResetGen)
        if meta.syncUserdb {
            let dstFreqUrl = privateDir.appendingPathComponent("builtin_user_freq.json")
            let dstBgUrl = privateDir.appendingPathComponent("builtin_user_bigrams.json")
            let dstEvoUrl = privateDir.appendingPathComponent("builtin_user_evolution.json")
            if forceReplaceUserdb && switchingProfile {
                // R17-25: Route switching-profile forced reset through unified `mergeUserdbTripletData` with
                // empty base so malformed JSON, truncated 0-byte files, and stale pre-clear entries are strictly
                // validated & sanitized BEFORE writing into Extension privateDir or advancing resetGen!
                guard let sanitized = mergeUserdbTripletData(
                    baseFreq: .missing,
                    baseBigrams: .missing,
                    baseEvo: .missing,
                    incomingFreq: stagedFreqRes,
                    incomingBigrams: stagedBigramsRes,
                    incomingEvo: stagedEvolutionRes
                ) else {
                    rollbackTransaction()
                    return failSync()
                }
                let replaceTargets: [(URL, Data?)] = [
                    (dstFreqUrl, sanitized.freq),
                    (dstBgUrl, sanitized.bigrams),
                    (dstEvoUrl, sanitized.evo),
                ]
                for (dstFile, sBytes) in replaceTargets {
                    if let b = sBytes {
                        do { try b.write(to: dstFile, options: .atomic) } catch {
                            rollbackTransaction()
                            return failSync()
                        }
                    } else if fm.fileExists(atPath: dstFile.path) {
                        do { try fm.removeItem(at: dstFile) } catch {
                            rollbackTransaction()
                            return failSync()
                        }
                    }
                }
            } else if forceReplaceUserdb {
                // R8-25: Same-account clear (`resetGen` bumped): merge Extension's own un-mirrored private userdb
                // against Host's cleared triplet via `mergeUserdbTripletData` so pre-clear words are purged while
                // any post-clear words typed in Extension AFTER Host's `cleared_at_ms` are preserved!
                let localFreqRes = readBoundedFile(at: dstFreqUrl, maxBytes: maxUserFreqBytes)
                let localBgRes = readBoundedFile(at: dstBgUrl, maxBytes: maxUserFreqBytes)
                let localEvoRes = readBoundedFile(at: dstEvoUrl, maxBytes: maxUserFreqBytes)
                guard !localFreqRes.isFailed, !localBgRes.isFailed, !localEvoRes.isFailed,
                      let merged = mergeUserdbTripletData(
                          baseFreq: stagedFreqRes,
                          baseBigrams: stagedBigramsRes,
                          baseEvo: stagedEvolutionRes,
                          incomingFreq: localFreqRes,
                          incomingBigrams: localBgRes,
                          incomingEvo: localEvoRes
                      ) else {
                    rollbackTransaction()
                    return failSync()
                }
                let mergedTargets: [(URL, Data?)] = [
                    (dstFreqUrl, merged.freq),
                    (dstBgUrl, merged.bigrams),
                    (dstEvoUrl, merged.evo),
                ]
                for (dstFile, mBytes) in mergedTargets {
                    if let b = mBytes {
                        do { try b.write(to: dstFile, options: .atomic) } catch {
                            rollbackTransaction()
                            return failSync()
                        }
                    } else if fm.fileExists(atPath: dstFile.path) {
                        do { try fm.removeItem(at: dstFile) } catch {
                            rollbackTransaction()
                            return failSync()
                        }
                    }
                }
            } else {
                let localFreqRes = readBoundedFile(at: dstFreqUrl, maxBytes: maxUserFreqBytes)
                let localBgRes = readBoundedFile(at: dstBgUrl, maxBytes: maxUserFreqBytes)
                let localEvoRes = readBoundedFile(at: dstEvoUrl, maxBytes: maxUserFreqBytes)
                guard !localFreqRes.isFailed, !localBgRes.isFailed, !localEvoRes.isFailed,
                      let merged = mergeUserdbTripletData(
                          baseFreq: localFreqRes,
                          baseBigrams: localBgRes,
                          baseEvo: localEvoRes,
                          incomingFreq: stagedFreqRes,
                          incomingBigrams: stagedBigramsRes,
                          incomingEvo: stagedEvolutionRes
                      ) else {
                    rollbackTransaction()
                    return failSync()
                }
                let writeTriplet: [(URL, Data?, Data?)] = [
                    (dstFreqUrl, merged.freq, dataOf(localFreqRes)),
                    (dstBgUrl, merged.bigrams, dataOf(localBgRes)),
                    (dstEvoUrl, merged.evo, dataOf(localEvoRes)),
                ]
                for (dstFile, nextOpt, prevOpt) in writeTriplet {
                    if let nextBytes = nextOpt, nextBytes != prevOpt {
                        do { try nextBytes.write(to: dstFile, options: .atomic) } catch {
                            rollbackTransaction()
                            return failSync()
                        }
                    }
                }
            }
            if meta.userdbResetGen != prevResetGen || !fm.fileExists(atPath: appliedResetUrl.path) {
                do {
                    try Data("\(meta.userdbResetGen)".utf8).write(to: appliedResetUrl, options: .atomic)
                } catch {
                    rollbackTransaction()
                    return failSync()
                }
            }
        }

        for id in allSyncedExtraIds {
            guard isStillAllowed() else {
                rollbackTransaction()
                return failSync()
            }
            let fname = "\(id).dict.yaml"
            let dstFile = extExtraDir.appendingPathComponent(fname)
            switch stagedExtraActions[id] ?? .unchanged {
            case .unchanged:
                break
            case .delete:
                switch probeFilePresence(at: dstFile) {
                case .error:
                    rollbackTransaction()
                    return failSync()
                case .present:
                    do { try fm.removeItem(at: dstFile) } catch {
                        rollbackTransaction()
                        return failSync()
                    }
                case .missing:
                    break
                }
            case .copyFrom(let stageFile, let mtime, _):
                guard atomicCloneFile(from: stageFile, to: dstFile, preserveMtime: mtime, isStillAllowed: isStillAllowed) else {
                    rollbackTransaction()
                    return failSync()
                }
            }
        }

        // Stage 4 (AG01C commit point): Write marker ONLY AFTER all files succeeded, reload BOTH settings & freq,
        // write local `host_snapshot.json`, and remove journal — rolling back cleanly on ANY failure!
        guard isStillAllowed() else {
            rollbackTransaction()
            return failSync()
        }
        if switchingProfile || !hadMarker {
            do {
                try Data(newKey.utf8).write(to: marker, options: .atomic)
                markerWasUpdated = true
                guard readMarkerState(at: marker) == .valid(newKey) else {
                    rollbackTransaction()
                    return failSync()
                }
            } catch {
                rollbackTransaction()
                return failSync()
            }
        }
        // R30-09: Release `.xingyu_settings.lock` BEFORE invoking Rust engine reloads (profile_switch.journal
        // remains on disk until Stage 4 completes to block any concurrent Rust mutation!).
        releaseSettingsFileLock()
        if let reloadFn = reloadEngine {
            guard reloadFn() else {
                rollbackTransaction()
                return failSync()
            }
        }
        if let replaceFreqFn = replaceEngineFreq {
            guard replaceFreqFn() else {
                rollbackTransaction()
                return failSync()
            }
        }
        // AG01C: Re-verify `isStillAllowed()` AFTER engine reloads and BEFORE writing `host_snapshot.json` or removing journal!
        guard isStillAllowed() else {
            rollbackTransaction()
            return failSync()
        }
        // AG01C-02: Mark `dirKey` pending under `metaCacheLock` BEFORE writing `dstEnv` so even same-profile
        // syncs (without `profile_switch.journal`) block cold `readHostMeta` from caching an uncommitted envelope!
        metaCacheLock.lock()
        pendingMetaPublishDirs.insert(dirKey)
        metaCacheGenByDir[dirKey] = (metaCacheGenByDir[dirKey] ?? 0) &+ 1
        metaCacheLock.unlock()
        do {
            try finalEnvBytes.write(to: dstEnv, options: .atomic)
        } catch {
            rollbackTransaction()
            return failSync()
        }
        guard isStillAllowed() else {
            rollbackTransaction()
            return failSync()
        }
        // AG01C-01 + AG01C-02: Remove `profile_switch.journal`, clear pending mark, and commit new `cachedHostMetaByDir`
        // INSIDE the same `metaCacheLock` critical section!
        var removeJournalFailed = false
        metaCacheLock.lock()
        if wroteJournal {
            do {
                try fm.removeItem(at: journal)
            } catch {
                removeJournalFailed = true
            }
        }
        if !removeJournalFailed {
            pendingMetaPublishDirs.remove(dirKey)
            cachedHostMetaByDir[dirKey] = meta
            metaCacheGenByDir[dirKey] = (metaCacheGenByDir[dirKey] ?? 0) &+ 1
        }
        metaCacheLock.unlock()
        if removeJournalFailed {
            rollbackTransaction()
            return failSync()
        }

        invalidatedEnvDirs.remove(dirKey)
        lastSyncGroupFpByDir[dirKey] = (stagedGroupEnvMtime, stagedGroupExtraMod, stagedGroupProfMod, meta.profileKey)
        return .synced
    }

    /// PRIV01-D2 + NEW-SYNC01 + AP04-R1 + IC07B + R32-14: Serialized under `extensionStorageLock`,
    /// snapshots private Extension files atomically under `.xingyu_settings.lock` (refusing pending
    /// `.xy_e2ee_tx.journal` / `profile_switch.journal`), releases `.xingyu_settings.lock` BEFORE
    /// entering `.xy_appgroup_tx.lock` (acyclic lock order!) so App Group never sees torn/uncommitted triplets!
    public static func mirrorExtensionChangesIfAllowed(
        from privateDir: URL,
        hasFullAccess: Bool,
        isStillAllowed: () -> Bool = { true }
    ) {
        extensionStorageLock.lock()
        defer { extensionStorageLock.unlock() }
        guard hasFullAccess && isStillAllowed(),
              let groupDir = appGroupDataDirectory(),
              let txLockUrl = ensureAppGroupTxLock(in: groupDir) else { return }

        let fm = FileManager.default
        var lockFd = acquireSettingsFileLock(in: privateDir)
        guard lockFd >= 0 else { return }
        if fm.fileExists(atPath: privateDir.appendingPathComponent("profile_switch.journal").path)
            || fm.fileExists(atPath: privateDir.appendingPathComponent(".xy_e2ee_tx.journal").path)
        {
            releaseSettingsFileLock(&lockFd)
            return
        }
        guard let localProfileKey = currentExtensionProfileKey(in: privateDir) else {
            releaseSettingsFileLock(&lockFd)
            return
        }
        let localResetGen = readResetGenFile(at: privateDir.appendingPathComponent("applied_userdb_reset_gen.txt"))
            ?? (parseEnvelope(at: privateDir.appendingPathComponent("host_snapshot.json")).map { $0.meta.syncUserdb ? $0.meta.userdbResetGen : 0 } ?? 0)
        let srcPrefs = privateDir.appendingPathComponent("candidate_prefs.json")
        let localPrefsRes = readBoundedFile(at: srcPrefs)
        let srcFreq = privateDir.appendingPathComponent("builtin_user_freq.json")
        let localFreqRes = readBoundedFile(at: srcFreq, maxBytes: maxUserFreqBytes)
        let srcBigrams = privateDir.appendingPathComponent("builtin_user_bigrams.json")
        let localBigramsRes = readBoundedFile(at: srcBigrams, maxBytes: maxUserFreqBytes)
        let srcEvolution = privateDir.appendingPathComponent("builtin_user_evolution.json")
        let localEvolutionRes = readBoundedFile(at: srcEvolution, maxBytes: maxUserFreqBytes)
        releaseSettingsFileLock(&lockFd)

        let coordinator = NSFileCoordinator(filePresenter: nil)
        var txErr: NSError?
        coordinator.coordinate(writingItemAt: txLockUrl, options: .forMerging, error: &txErr) { _ in
            guard isStillAllowed() else { return }
            let liveEnvUrl = groupDir.appendingPathComponent("host_snapshot.json")
            guard let meta = parseEnvelope(at: liveEnvUrl)?.meta,
                  meta.known && meta.profileKey == localProfileKey else { return }
            let groupProfDir = groupProfileDir(in: groupDir, profileKey: meta.profileKey)

            if case .ok = localPrefsRes {
                let dstPrefs = groupProfDir.appendingPathComponent("candidate_prefs.json")
                let existingRes = readBoundedFile(at: dstPrefs)
                if let merged = mergePrefJsonData(base: existingRes, incoming: localPrefsRes),
                   merged != dataOf(existingRes) {
                    guard isStillAllowed() else { return }
                    try? merged.write(to: dstPrefs, options: .atomic)
                }
            }

            // D01 + R6-21 + R7-24: Jointly merge all 3 userdb files via `mergeUserdbTripletData` with durable
            // crash-recovery journal & read-back verified rollback so partial failures NEVER expose mixed versions!
            let canMirrorUserdb = meta.syncUserdb && (meta.userdbResetGen <= localResetGen) && isStillAllowed()
            if canMirrorUserdb {
                guard recoverMirrorUserdbTxJournalLocked(in: groupProfDir) else { return }
                let dstFreq = groupProfDir.appendingPathComponent("builtin_user_freq.json")
                let dstBigrams = groupProfDir.appendingPathComponent("builtin_user_bigrams.json")
                let dstEvo = groupProfDir.appendingPathComponent("builtin_user_evolution.json")
                let existingFreqRes = readBoundedFile(at: dstFreq, maxBytes: maxUserFreqBytes)
                let existingBgRes = readBoundedFile(at: dstBigrams, maxBytes: maxUserFreqBytes)
                let existingEvoRes = readBoundedFile(at: dstEvo, maxBytes: maxUserFreqBytes)
                if !existingFreqRes.isFailed, !existingBgRes.isFailed, !existingEvoRes.isFailed,
                   !localFreqRes.isFailed, !localBigramsRes.isFailed, !localEvolutionRes.isFailed,
                   let merged = mergeUserdbTripletData(
                       baseFreq: existingFreqRes,
                       baseBigrams: existingBgRes,
                       baseEvo: existingEvoRes,
                       incomingFreq: localFreqRes,
                       incomingBigrams: localBigramsRes,
                       incomingEvo: localEvolutionRes
                   ) {
                    let targets: [(String, URL, Data?, Data?)] = [
                        ("builtin_user_freq.json", dstFreq, merged.freq, dataOf(existingFreqRes)),
                        ("builtin_user_bigrams.json", dstBigrams, merged.bigrams, dataOf(existingBgRes)),
                        ("builtin_user_evolution.json", dstEvo, merged.evo, dataOf(existingEvoRes)),
                    ]
                    let changedTargets = targets.filter { (_, _, nextOpt, prevOpt) in
                        guard let nextBytes = nextOpt else { return false }
                        return nextBytes != prevOpt
                    }
                    if !changedTargets.isEmpty {
                        let journalUrl = groupProfDir.appendingPathComponent(".xy_mirror_userdb_tx.journal")
                        var journalEntries: [[String: Any]] = []
                        for (name, _, _, prevOpt) in changedTargets {
                            var rec: [String: Any] = ["name": name]
                            if let prev = prevOpt {
                                rec["orig_b64"] = prev.base64EncodedString()
                            }
                            journalEntries.append(rec)
                        }
                        let preJournalObj: [String: Any] = [
                            "committed": false,
                            "entries": journalEntries,
                        ]
                        guard let preJournalBytes = try? JSONSerialization.data(withJSONObject: preJournalObj, options: [.sortedKeys]),
                              (try? preJournalBytes.write(to: journalUrl, options: .atomic)) != nil,
                              (try? Data(contentsOf: journalUrl)) == preJournalBytes else {
                            return
                        }
                        var mirrorFailed = false
                        for (_, dstUrl, nextOpt, _) in changedTargets {
                            guard let nextBytes = nextOpt, isStillAllowed() else {
                                mirrorFailed = true
                                break
                            }
                            do {
                                try nextBytes.write(to: dstUrl, options: .atomic)
                            } catch {
                                mirrorFailed = true
                                break
                            }
                        }
                        if mirrorFailed {
                            // Read-back verified rollback; retains journal on failure to block subsequent reads/writes!
                            _ = recoverMirrorUserdbTxJournalLocked(in: groupProfDir)
                        } else {
                            let doneObj: [String: Any] = ["committed": true, "entries": []]
                            if let doneBytes = try? JSONSerialization.data(withJSONObject: doneObj, options: [.sortedKeys]),
                               (try? doneBytes.write(to: journalUrl, options: .atomic)) != nil {
                                _ = try? FileManager.default.removeItem(at: journalUrl)
                            }
                        }
                    }
                }
            }
        }
    }
}
