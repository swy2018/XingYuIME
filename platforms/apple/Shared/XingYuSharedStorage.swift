import CryptoKit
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
    }

    public enum HostSyncOutcome {
        case synced
        case noHostSnapshotYet
        case failed
    }

    private enum BoundedReadResult {
        case missing
        case ok(Data)
        case failed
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
    private static let maxExtraDictBytes: Int = 32 * 1024 * 1024
    // AP-01: Cap extra dict size synced into iOS Keyboard Extension to stay safely below Jetsam (~48-64 MB).
    private static let maxExtensionExtraDictBytes: Int = 4 * 1024 * 1024
    private static let allowedExtraDictIds: Set<String> = [
        "huaxue", "yixue", "yaopin", "wuzhong", "shici", "fangyan", "taifeng"
    ]
    private static var lastSyncTimestamp: TimeInterval = 0
    // B16A: Tracks privateDirs whose cached `host_snapshot.json` was invalidated by a failed sync,
    // guaranteeing `readHostMeta` returns `known: false` even if OS deletion of `dstEnv` fails!
    private static var invalidatedEnvDirs: Set<String> = []
    // AP03-R3-01: Dedicated tiny lock for main-thread `readHostMeta` cache so it NEVER stalls on `extensionStorageLock`
    // while background coordinated App Group I/O is running!
    private static let metaCacheLock = NSLock()
    private static var cachedHostMetaByDir: [String: HostMeta] = [:]
    // PRIV01-D2 + B16A: Single mutex serializing ALL extension-side profile switching, recovery,
    // snapshot syncing, throttle timestamp updates, and mirroring on `privateDir`.
    private static let extensionStorageLock = NSLock()
    // NEW-SYNC02: Serialize full Host publish transactions so background sync & foreground toggles never race!
    private static let publishLock = NSLock()

    /// PRIV01-C: Matches Rust `profile_key_for_session` (`acct_` + first 16 lowercase hex chars of SHA-256(`"{server_url}|{user_id}"`)).
    private static func safeProfileKey(forHostDir privateDir: URL) -> String {
        let authUrl = privateDir.appendingPathComponent("auth_session.json")
        guard case .ok(let data) = readBoundedFile(at: authUrl, maxBytes: 64 * 1024),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rawSrv = obj["server_url"] as? String,
              let user = obj["user"] as? [String: Any],
              let rawUid = user["user_id"] as? String else {
            return "local"
        }
        let srv = rawSrv.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "/+$", with: "", options: .regularExpression)
        let uid = rawUid.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !srv.isEmpty, !uid.isEmpty else { return "local" }
        let input = "\(srv)|\(uid)"
        let digest = SHA256.hash(data: Data(input.utf8))
        let hexPrefix = digest.prefix(8).map { String(format: "%02x", $0) }.joined()
        return "acct_\(hexPrefix)"
    }

    private static func isValidProfileKey(_ key: String) -> Bool {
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
        return fname == "builtin_user_freq.json" ? maxUserFreqBytes : maxSnapshotBytes
    }

    /// PRIV01-D1/D2: Transactional, journaled per-profile switching for extension root personal files
    /// (`candidate_prefs.json`, `builtin_user_freq.json`, `custom_phrases.json`).
    /// - Distinguishes missing `active_profile_key.txt` (defaults to `"local"`) from unreadable/corrupt marker (aborts!).
    /// - Recovers any previously interrupted Phase-2 switch from `profile_switch.journal` + `profile_cache/<fromKey>/`
    ///   without ever overwriting `prevCache` with mixed root files.
    /// - Rolls back root files if any Phase-2 write/remove/marker commit fails, keeping `profile_switch.journal`
    ///   if rollback itself fails so subsequent retries recover deterministically.
    private static func switchExtensionLocalProfileIfNeeded(in privateDir: URL, to newKey: String) -> Bool {
        guard isValidProfileKey(newKey) else { return false }
        let fm = FileManager.default
        let marker = privateDir.appendingPathComponent("active_profile_key.txt")
        let journal = privateDir.appendingPathComponent("profile_switch.journal")
        let cacheRoot = privateDir.appendingPathComponent("profile_cache", isDirectory: true)
        let personalFiles = ["candidate_prefs.json", "builtin_user_freq.json", "custom_phrases.json"]

        // PRIV01-D1: Strictly distinguish missing marker from unreadable or corrupt marker!
        let prevKey: String
        let markerExists: Bool
        switch readBoundedFile(at: marker, maxBytes: 256) {
        case .missing:
            prevKey = "local"
            markerExists = false
        case .failed:
            return false
        case .ok(let data):
            guard let s = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  isValidProfileKey(s) else {
                return false
            }
            prevKey = s
            markerExists = true
        }

        // PRIV01-D2: Recover any previously interrupted Phase-2 switch BEFORE trusting root files!
        switch readBoundedFile(at: journal, maxBytes: 256) {
        case .failed:
            return false
        case .missing:
            break
        case .ok(let jData):
            guard let raw = String(data: jData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) else {
                return false
            }
            let parts = raw.split(separator: "|", omittingEmptySubsequences: false).map(String.init)
            guard parts.count == 2, isValidProfileKey(parts[0]), isValidProfileKey(parts[1]) else {
                return false
            }
            let fromKey = parts[0]
            let toKey = parts[1]
            if markerExists && prevKey == toKey {
                // Previous switch already committed marker; only journal cleanup remained.
                do { try fm.removeItem(at: journal) } catch { return false }
            } else if prevKey == fromKey {
                // Previous switch failed/crashed before marker commit: restore intact backup from `fromCache`!
                let fromCache = cacheRoot.appendingPathComponent(fromKey, isDirectory: true)
                for fname in personalFiles {
                    let src = fromCache.appendingPathComponent(fname)
                    let dst = privateDir.appendingPathComponent(fname)
                    switch readBoundedFile(at: src, maxBytes: maxBytesForPersonalFile(fname)) {
                    case .ok(let bytes):
                        do { try bytes.write(to: dst, options: .atomic) } catch { return false }
                    case .missing:
                        if fm.fileExists(atPath: dst.path) {
                            do { try fm.removeItem(at: dst) } catch { return false }
                        }
                    case .failed:
                        return false
                    }
                }
                do { try fm.removeItem(at: journal) } catch { return false }
            } else {
                return false
            }
        }

        if prevKey == newKey {
            if !markerExists {
                do { try Data(newKey.utf8).write(to: marker, options: .atomic) } catch { return false }
            }
            return true
        }

        let prevCache = cacheRoot.appendingPathComponent(prevKey, isDirectory: true)
        let nextCache = cacheRoot.appendingPathComponent(newKey, isDirectory: true)
        do {
            try fm.createDirectory(at: prevCache, withIntermediateDirectories: true)
            try fm.createDirectory(at: nextCache, withIntermediateDirectories: true)
        } catch {
            return false
        }

        // Phase 1: Read complete snapshots of BOTH `prevKey` (root) and `newKey` (`nextCache`) BEFORE mutating root!
        var prevSnapshot: [String: Data] = [:]
        var nextSnapshot: [String: Data] = [:]
        for fname in personalFiles {
            let limit = maxBytesForPersonalFile(fname)
            switch readBoundedFile(at: privateDir.appendingPathComponent(fname), maxBytes: limit) {
            case .ok(let bytes): prevSnapshot[fname] = bytes
            case .missing: break
            case .failed: return false
            }
            switch readBoundedFile(at: nextCache.appendingPathComponent(fname), maxBytes: limit) {
            case .ok(let bytes): nextSnapshot[fname] = bytes
            case .missing: break
            case .failed: return false
            }
        }

        // Persist complete `prevKey` backup into `prevCache` before touching root or writing journal.
        for fname in personalFiles {
            let prevFile = prevCache.appendingPathComponent(fname)
            if let bytes = prevSnapshot[fname] {
                do { try bytes.write(to: prevFile, options: .atomic) } catch { return false }
            } else if fm.fileExists(atPath: prevFile.path) {
                do { try fm.removeItem(at: prevFile) } catch { return false }
            }
        }

        // Write intent journal atomically before entering Phase 2 mutation.
        do {
            try Data("\(prevKey)|\(newKey)".utf8).write(to: journal, options: .atomic)
        } catch {
            return false
        }

        func rollbackToPrev() {
            var restoredAll = true
            for fname in personalFiles {
                let rootFile = privateDir.appendingPathComponent(fname)
                if let bytes = prevSnapshot[fname] {
                    do { try bytes.write(to: rootFile, options: .atomic) } catch { restoredAll = false }
                } else if fm.fileExists(atPath: rootFile.path) {
                    do { try fm.removeItem(at: rootFile) } catch { restoredAll = false }
                }
            }
            if restoredAll {
                try? fm.removeItem(at: journal)
            }
        }

        // Phase 2: Replace root files with `nextSnapshot` and commit `marker`; roll back on ANY failure!
        for fname in personalFiles {
            let rootFile = privateDir.appendingPathComponent(fname)
            if let bytes = nextSnapshot[fname] {
                do {
                    try bytes.write(to: rootFile, options: .atomic)
                } catch {
                    rollbackToPrev()
                    return false
                }
            } else if fm.fileExists(atPath: rootFile.path) {
                do {
                    try fm.removeItem(at: rootFile)
                } catch {
                    rollbackToPrev()
                    return false
                }
            }
        }
        do {
            try Data(newKey.utf8).write(to: marker, options: .atomic)
        } catch {
            rollbackToPrev()
            return false
        }
        // PRIV01-D2: Do NOT swallow journal removal failure — fail sync so next retry cleanly deletes it
        // (via step 4 `markerExists && prevKey == toKey`) before mirroring resumes.
        do {
            try fm.removeItem(at: journal)
        } catch {
            return false
        }
        return true
    }

    private static func currentExtensionProfileKey(in privateDir: URL) -> String? {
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

    /// B15B: Single-FD bounded read distinguishing missing (`ENOENT`) from I/O error or oversize.
    private static func readBoundedFile(at url: URL, maxBytes: Int = maxSnapshotBytes) -> BoundedReadResult {
        let fh: FileHandle
        do {
            fh = try FileHandle(forReadingFrom: url)
        } catch {
            let nsErr = error as NSError
            if (nsErr.domain == NSCocoaErrorDomain && nsErr.code == NSFileReadNoSuchFileError)
                || (nsErr.domain == NSPOSIXErrorDomain && nsErr.code == Int(ENOENT)) {
                return .missing
            }
            return .failed
        }
        defer { try? fh.close() }
        do {
            let data = try fh.read(upToCount: maxBytes + 1) ?? Data()
            guard data.count <= maxBytes else { return .failed }
            return .ok(data)
        } catch {
            return .failed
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

    /// B15B: Exact validation matching Rust `#[serde(tag = "kind", content = "slot")] enum PrefOp`:
    /// `{"kind": "Pin", "slot": 1..=999}` (strict integer, never floats!), `{"kind": "Delete"}`, or `{"kind": "Cleared"}`.
    private static func isValidPrefOp(_ op: Any?) -> Bool {
        guard let d = op as? [String: Any], let kind = d["kind"] as? String else {
            return false
        }
        switch kind {
        case "Delete", "Cleared":
            return d.count == 1
        case "Pin":
            guard d.count == 2,
                  let v = exactInt64(d["slot"]),
                  v >= 1 && v <= 999 else {
                return false
            }
            return true
        default:
            return false
        }
    }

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
            for rec in arr {
                guard let sc = rec["schema_id"] as? String, !sc.isEmpty,
                      let cd = rec["code"] as? String, !cd.isEmpty,
                      let wd = rec["word"] as? String, !wd.isEmpty,
                      exactInt64(rec["updated_at_ms"]) != nil,
                      rec["device_id"] is String,
                      isValidPrefOp(rec["op"]) else {
                    return nil
                }
            }
            return arr
        }
    }

    private static func mergePrefJsonData(base: BoundedReadResult, incoming: BoundedReadResult) -> Data? {
        guard let baseRecords = parsePrefRecords(base),
              let incomingRecords = parsePrefRecords(incoming) else {
            return nil
        }
        if baseRecords.isEmpty && incomingRecords.isEmpty {
            return nil
        }
        var byKey: [String: [String: Any]] = [:]
        for rec in baseRecords + incomingRecords {
            let sc = rec["schema_id"] as! String
            let cd = rec["code"] as! String
            let wd = rec["word"] as! String
            let key = "\(sc)\u{1F}\(cd)\u{1F}\(wd)"
            let ts = (rec["updated_at_ms"] as! NSNumber).int64Value
            let dev = rec["device_id"] as! String
            if let existing = byKey[key] {
                let ets = (existing["updated_at_ms"] as! NSNumber).int64Value
                let edev = existing["device_id"] as! String
                if ts > ets || (ts == ets && dev > edev) {
                    byKey[key] = rec
                }
            } else {
                byKey[key] = rec
            }
        }
        let sorted = byKey.keys.sorted().compactMap { byKey[$0] }
        guard let out = try? JSONSerialization.data(withJSONObject: sorted, options: [.prettyPrinted]),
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
        if baseMap.isEmpty && incomingMap.isEmpty {
            return nil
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

    private static func dataOf(_ res: BoundedReadResult) -> Data? {
        if case .ok(let d) = res { return d }
        return nil
    }

    private static func parseEnvelope(at url: URL) -> (settings: [String: Any], meta: HostMeta)? {
        guard case .ok(let data) = readBoundedFile(at: url),
              let env = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let settings = env["settings"] as? [String: Any],
              let aiReq = env["ai_requires_token"] as? Bool,
              let syncUdb = env["sync_userdb"] as? Bool,
              let pkey = env["profile_key"] as? String,
              isValidProfileKey(pkey) else {
            return nil
        }
        return (settings, HostMeta(known: true, aiRequiresToken: aiReq, syncUserdb: syncUdb, profileKey: pkey))
    }

    private static func updateCachedHostMeta(_ meta: HostMeta, forDirKey dirKey: String) {
        metaCacheLock.lock()
        cachedHostMetaByDir[dirKey] = meta
        metaCacheLock.unlock()
    }

    public static func readHostMeta(in privateDir: URL) -> HostMeta {
        let dirKey = privateDir.standardizedFileURL.path
        metaCacheLock.lock()
        if let cached = cachedHostMetaByDir[dirKey] {
            metaCacheLock.unlock()
            return cached
        }
        metaCacheLock.unlock()

        // Cold path before first sync: read atomically-written local envelope without contending on extensionStorageLock.
        let url = privateDir.appendingPathComponent("host_snapshot.json")
        let fallback = HostMeta(known: false, aiRequiresToken: true, syncUserdb: false, profileKey: "local")
        let resolved = parseEnvelope(at: url)?.meta ?? fallback
        metaCacheLock.lock()
        let out = cachedHostMetaByDir[dirKey] ?? resolved
        if cachedHostMetaByDir[dirKey] == nil {
            cachedHostMetaByDir[dirKey] = out
        }
        metaCacheLock.unlock()
        return out
    }

    /// NEW-SYNC01/02 + PRIV01-C/E: Serialized under `publishLock`, publishes atomic `host_snapshot.json`,
    /// and ONLY deletes shared `builtin_user_freq.json` when `sync_userdb` explicitly parses as boolean `false`!
    public static func publishSanitizedSnapshotFromHost(privateDir: URL) {
        #if os(macOS)
        return
        #else
        publishLock.lock()
        defer { publishLock.unlock() }
        guard let groupDir = appGroupDataDirectory() else { return }
        let coordinator = NSFileCoordinator(filePresenter: nil)
        let profileKey = safeProfileKey(forHostDir: privateDir)
        let hostDataDir: URL = (profileKey == "local")
            ? privateDir
            : privateDir.appendingPathComponent("profiles", isDirectory: true).appendingPathComponent(profileKey, isDirectory: true)
        let groupProfDir = groupProfileDir(in: groupDir, profileKey: profileKey)

        let srcSettings = privateDir.appendingPathComponent("settings.json")
        guard case .ok(let raw) = readBoundedFile(at: srcSettings),
              var dict = (try? JSONSerialization.jsonObject(with: raw)) as? [String: Any] else {
            return
        }
        var hostHasToken = false
        if var ai = dict["ai"] as? [String: Any] {
            let rawTok = (ai["api_token"] as? String) ?? ""
            hostHasToken = !rawTok.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ai["api_token"] = ""
            dict["ai"] = ai
        }
        // NEW-SYNC01: Strictly distinguish missing/invalid type from explicit boolean false!
        let syncDict = dict["sync"] as? [String: Any]
        let explicitSyncUserdb: Bool? = {
            guard let num = syncDict?["sync_userdb"] as? NSNumber,
                  CFGetTypeID(num) == CFBooleanGetTypeID() else { return nil }
            return num.boolValue
        }()
        let syncUserdbForEnv = explicitSyncUserdb ?? false

        let envelope: [String: Any] = [
            "version": 1,
            "settings": dict,
            "ai_requires_token": hostHasToken,
            "sync_userdb": syncUserdbForEnv,
            "profile_key": profileKey,
        ]
        if let envData = try? JSONSerialization.data(withJSONObject: envelope, options: [.prettyPrinted]),
           envData.count <= maxSnapshotBytes {
            let dstEnv = groupDir.appendingPathComponent("host_snapshot.json")
            var err: NSError?
            coordinator.coordinate(writingItemAt: dstEnv, options: .forReplacing, error: &err) { target in
                try? envData.write(to: target, options: .atomic)
            }
        }

        let hostPrefs = hostDataDir.appendingPathComponent("candidate_prefs.json")
        let groupPrefs = groupProfDir.appendingPathComponent("candidate_prefs.json")
        var coordErr: NSError?
        coordinator.coordinate(writingItemAt: groupPrefs, options: .forMerging, error: &coordErr) { target in
            let hostRes = readBoundedFile(at: hostPrefs)
            let groupRes = readBoundedFile(at: target)
            if let merged = mergePrefJsonData(base: groupRes, incoming: hostRes) {
                try? merged.write(to: target, options: .atomic)
                if merged != dataOf(hostRes) {
                    try? FileManager.default.createDirectory(at: hostDataDir, withIntermediateDirectories: true)
                    try? merged.write(to: hostPrefs, options: .atomic)
                }
            }
        }

        let hostFreq = hostDataDir.appendingPathComponent("builtin_user_freq.json")
        let groupFreq = groupProfDir.appendingPathComponent("builtin_user_freq.json")
        var freqErr: NSError?
        if explicitSyncUserdb == true {
            coordinator.coordinate(writingItemAt: groupFreq, options: .forMerging, error: &freqErr) { target in
                let hostRes = readBoundedFile(at: hostFreq, maxBytes: maxUserFreqBytes)
                let groupRes = readBoundedFile(at: target, maxBytes: maxUserFreqBytes)
                if let merged = mergeUserFreqData(base: groupRes, incoming: hostRes) {
                    try? merged.write(to: target, options: .atomic)
                    if merged != dataOf(hostRes) {
                        try? FileManager.default.createDirectory(at: hostDataDir, withIntermediateDirectories: true)
                        try? merged.write(to: hostFreq, options: .atomic)
                    }
                }
            }
        } else if explicitSyncUserdb == false {
            // Only delete shared copy when sync_userdb is EXPLICITLY boolean false!
            coordinator.coordinate(writingItemAt: groupFreq, options: .forDeleting, error: &freqErr) { target in
                try? FileManager.default.removeItem(at: target)
            }
        }

        _ = mirrorExtraDicts(
            from: privateDir,
            to: groupDir,
            coordinator: coordinator,
            maxBytesPerFile: maxExtraDictBytes,
            coordinateSourceReads: false
        )
        #endif
    }

    private static func fileSizeAndMtime(at url: URL) -> (size: Int, mtime: TimeInterval)? {
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
              let size = (attrs[.size] as? NSNumber)?.intValue else {
            return nil
        }
        let mtime = (attrs[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
        return (size, mtime)
    }

    /// AP-01 / AP-14: Zero-buffer APFS clone copy via FileManager.copyItem + atomic replaceItemAt.
    private static func atomicCloneFile(from src: URL, to dst: URL, preserveMtime: TimeInterval) -> Bool {
        let fm = FileManager.default
        let tmp = dst.deletingLastPathComponent().appendingPathComponent(".xy_tmp_\(UUID().uuidString)")
        defer {
            if fm.fileExists(atPath: tmp.path) {
                try? fm.removeItem(at: tmp)
            }
        }
        do {
            try fm.copyItem(at: src, to: tmp)
            if preserveMtime > 0 {
                try? fm.setAttributes([.modificationDate: Date(timeIntervalSince1970: preserveMtime)], ofItemAtPath: tmp.path)
            }
            if fm.fileExists(atPath: dst.path) {
                _ = try fm.replaceItemAt(dst, withItemAt: tmp, backupItemName: nil, options: [.usingNewMetadataOnly])
            } else {
                try fm.moveItem(at: tmp, to: dst)
            }
            return true
        } catch {
            return false
        }
    }

    @discardableResult
    private static func mirrorExtraDicts(
        from srcBase: URL,
        to dstBase: URL,
        coordinator: NSFileCoordinator,
        maxBytesPerFile: Int = maxExtraDictBytes,
        coordinateSourceReads: Bool = false,
        isStillAllowed: () -> Bool = { true }
    ) -> Bool {
        let fm = FileManager.default
        let srcDir = srcBase.appendingPathComponent("extra_dicts", isDirectory: true)
        let dstDir = dstBase.appendingPathComponent("extra_dicts", isDirectory: true)
        do {
            try fm.createDirectory(at: dstDir, withIntermediateDirectories: true)
        } catch {
            return false
        }
        var allOk = true
        for id in allowedExtraDictIds {
            if !isStillAllowed() { return false }
            let fname = "\(id).dict.yaml"
            let srcFile = srcDir.appendingPathComponent(fname)
            let dstFile = dstDir.appendingPathComponent(fname)

            if coordinateSourceReads {
                // Group -> Extension: coordinate reading App Group source, then clone into private extension dir
                var err: NSError?
                var itemOk = false
                coordinator.coordinate(readingItemAt: srcFile, options: [], error: &err) { coordinatedSrc in
                    guard isStillAllowed() else { return }
                    if !fm.fileExists(atPath: coordinatedSrc.path) {
                        if fm.fileExists(atPath: dstFile.path) {
                            do { try fm.removeItem(at: dstFile) } catch { return }
                        }
                        itemOk = true
                        return
                    }
                    guard let srcMeta = fileSizeAndMtime(at: coordinatedSrc),
                          srcMeta.size > 0, srcMeta.size <= maxExtraDictBytes else {
                        return
                    }
                    // AP-01: Intentionally skip oversized dicts (>4 MB) in Keyboard Extension without failing sync!
                    if srcMeta.size > maxBytesPerFile {
                        if fm.fileExists(atPath: dstFile.path) {
                            try? fm.removeItem(at: dstFile)
                        }
                        itemOk = true
                        return
                    }
                    if let dstMeta = fileSizeAndMtime(at: dstFile),
                       dstMeta.size == srcMeta.size && abs(dstMeta.mtime - srcMeta.mtime) < 0.001 {
                        itemOk = true
                        return
                    }
                    itemOk = atomicCloneFile(from: coordinatedSrc, to: dstFile, preserveMtime: srcMeta.mtime)
                }
                if err != nil || !itemOk {
                    allOk = false
                }
            } else {
                // Host -> Group: source is private Host dir under publishLock, coordinate writing App Group target
                if fm.fileExists(atPath: srcFile.path) {
                    guard let srcMeta = fileSizeAndMtime(at: srcFile),
                          srcMeta.size > 0, srcMeta.size <= maxBytesPerFile else {
                        allOk = false
                        continue
                    }
                    if let dstMeta = fileSizeAndMtime(at: dstFile),
                       dstMeta.size == srcMeta.size && abs(dstMeta.mtime - srcMeta.mtime) < 0.001 {
                        continue
                    }
                    var err: NSError?
                    var wrote = false
                    coordinator.coordinate(writingItemAt: dstFile, options: .forReplacing, error: &err) { target in
                        wrote = atomicCloneFile(from: srcFile, to: target, preserveMtime: srcMeta.mtime)
                    }
                    if err != nil || !wrote {
                        allOk = false
                    }
                } else if fm.fileExists(atPath: dstFile.path) {
                    var err: NSError?
                    var removed = false
                    coordinator.coordinate(writingItemAt: dstFile, options: .forDeleting, error: &err) { target in
                        if !fm.fileExists(atPath: target.path) {
                            removed = true
                            return
                        }
                        do {
                            try fm.removeItem(at: target)
                            removed = true
                        } catch {}
                    }
                    if err != nil || !removed {
                        allOk = false
                    }
                }
            }
        }
        return allOk
    }

    @discardableResult
    public static func mergeExtensionDataIntoHost(privateDir: URL, includeUserFreq: Bool) -> Bool {
        #if os(macOS)
        return true
        #else
        publishLock.lock()
        defer { publishLock.unlock() }
        guard let groupDir = appGroupDataDirectory() else { return true }
        let profileKey = safeProfileKey(forHostDir: privateDir)
        let hostDataDir: URL = (profileKey == "local")
            ? privateDir
            : privateDir.appendingPathComponent("profiles", isDirectory: true).appendingPathComponent(profileKey, isDirectory: true)
        try? FileManager.default.createDirectory(at: hostDataDir, withIntermediateDirectories: true)
        let groupProfDir = groupProfileDir(in: groupDir, profileKey: profileKey)
        let coordinator = NSFileCoordinator(filePresenter: nil)
        var ok = true

        let hostPrefs = hostDataDir.appendingPathComponent("candidate_prefs.json")
        let groupPrefs = groupProfDir.appendingPathComponent("candidate_prefs.json")
        var err1: NSError?
        coordinator.coordinate(readingItemAt: groupPrefs, options: [], error: &err1) { target in
            let groupRes = readBoundedFile(at: target)
            let hostRes = readBoundedFile(at: hostPrefs)
            if case .failed = groupRes { ok = false; return }
            if case .failed = hostRes { ok = false; return }
            if case .missing = groupRes { return }
            guard let merged = mergePrefJsonData(base: hostRes, incoming: groupRes) else {
                ok = false
                return
            }
            if merged != dataOf(hostRes) {
                do { try merged.write(to: hostPrefs, options: .atomic) } catch { ok = false }
            }
        }
        if err1 != nil { ok = false }

        if includeUserFreq && ok {
            let hostFreq = hostDataDir.appendingPathComponent("builtin_user_freq.json")
            let groupFreq = groupProfDir.appendingPathComponent("builtin_user_freq.json")
            var err2: NSError?
            coordinator.coordinate(readingItemAt: groupFreq, options: [], error: &err2) { target in
                let groupRes = readBoundedFile(at: target, maxBytes: maxUserFreqBytes)
                let hostRes = readBoundedFile(at: hostFreq, maxBytes: maxUserFreqBytes)
                if case .failed = groupRes { ok = false; return }
                if case .failed = hostRes { ok = false; return }
                if case .missing = groupRes { return }
                guard let merged = mergeUserFreqData(base: hostRes, incoming: groupRes) else {
                    ok = false
                    return
                }
                if merged != dataOf(hostRes) {
                    do { try merged.write(to: hostFreq, options: .atomic) } catch { ok = false }
                }
            }
            if err2 != nil { ok = false }
        }
        return ok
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

    public static func syncReadOnlySnapshotFromHostDetailed(
        into privateDir: URL,
        force: Bool = false,
        isStillAllowed: () -> Bool = { true }
    ) -> HostSyncOutcome {
        extensionStorageLock.lock()
        defer { extensionStorageLock.unlock() }

        let dirKey = privateDir.standardizedFileURL.path
        let dstEnv = privateDir.appendingPathComponent("host_snapshot.json")
        let unknownMeta = HostMeta(known: false, aiRequiresToken: true, syncUserdb: false, profileKey: "local")
        func failSync(_ outcome: HostSyncOutcome = .failed) -> HostSyncOutcome {
            invalidatedEnvDirs.insert(dirKey)
            updateCachedHostMeta(unknownMeta, forDirKey: dirKey)
            let fm = FileManager.default
            if fm.fileExists(atPath: dstEnv.path) {
                do { try fm.removeItem(at: dstEnv) } catch {
                    // Best-effort truncate/invalidate fallback; `cachedHostMetaByDir` already blocks `readHostMeta`!
                    try? Data().write(to: dstEnv, options: .atomic)
                }
            }
            lastSyncTimestamp = 0
            return outcome
        }

        guard isStillAllowed() else {
            return failSync()
        }

        let now = Date().timeIntervalSince1970
        if !force && lastSyncTimestamp > 0 && (now - lastSyncTimestamp) < 3.0 {
            return .synced
        }

        guard let groupDir = appGroupDataDirectory() else {
            return failSync()
        }
        let coordinator = NSFileCoordinator(filePresenter: nil)

        let srcEnv = groupDir.appendingPathComponent("host_snapshot.json")
        let dstSettings = privateDir.appendingPathComponent("settings.json")
        var hostMeta: HostMeta? = nil
        var envMissing = false
        var envWritten = false
        var settingsWritten = false

        var err1: NSError?
        coordinator.coordinate(readingItemAt: srcEnv, options: [], error: &err1) { target in
            guard isStillAllowed() else { return }
            let envRead = readBoundedFile(at: target)
            if case .missing = envRead {
                envMissing = true
                return
            }
            guard case .ok(let envData) = envRead,
                  let parsed = parseEnvelope(at: target) else { return }
            hostMeta = parsed.meta
            // B16A: Verify atomic write of local host_snapshot.json succeeds — never ignore write error!
            do {
                try envData.write(to: dstEnv, options: .atomic)
                envWritten = true
            } catch {
                return
            }

            let srcDate = (try? FileManager.default.attributesOfItem(atPath: target.path)[.modificationDate] as? Date) ?? .distantPast
            let dstDate = (try? FileManager.default.attributesOfItem(atPath: dstSettings.path)[.modificationDate] as? Date) ?? .distantPast

            var mergedSettings = parsed.settings
            if FileManager.default.fileExists(atPath: dstSettings.path) && dstDate > srcDate,
               case .ok(let localData) = readBoundedFile(at: dstSettings),
               let localDict = (try? JSONSerialization.jsonObject(with: localData)) as? [String: Any],
               let localInput = localDict["input"] as? [String: Any] {
                var nextInput = (mergedSettings["input"] as? [String: Any]) ?? [:]
                if let m = localInput["input_mode"] as? String { nextInput["input_mode"] = m }
                if let sp = localInput["shuangpin_scheme"] as? String { nextInput["shuangpin_scheme"] = sp }
                mergedSettings["input"] = nextInput
            }
            if let outData = try? JSONSerialization.data(withJSONObject: mergedSettings, options: [.prettyPrinted]),
               outData.count <= maxSnapshotBytes {
                do {
                    try outData.write(to: dstSettings, options: .atomic)
                    settingsWritten = true
                } catch {}
            }
        }

        if isStillAllowed() && err1 == nil && envMissing {
            return failSync(.noHostSnapshotYet)
        }
        guard isStillAllowed(), let meta = hostMeta, meta.known, err1 == nil, envWritten, settingsWritten else {
            return failSync()
        }

        // PRIV01-D: Abort merge and invalidate cached envelope if switching local personal profile failed!
        guard switchExtensionLocalProfileIfNeeded(in: privateDir, to: meta.profileKey) else {
            return failSync()
        }
        let groupProfDir = groupProfileDir(in: groupDir, profileKey: meta.profileKey)

        let srcPrefs = groupProfDir.appendingPathComponent("candidate_prefs.json")
        let dstPrefs = privateDir.appendingPathComponent("candidate_prefs.json")
        var err2: NSError?
        var prefsOk = false
        coordinator.coordinate(readingItemAt: srcPrefs, options: [], error: &err2) { target in
            guard isStillAllowed() else { return }
            let groupRes = readBoundedFile(at: target)
            let localRes = readBoundedFile(at: dstPrefs)
            if case .failed = groupRes { return }
            if case .failed = localRes { return }
            if case .missing = groupRes {
                prefsOk = true
                return
            }
            guard let merged = mergePrefJsonData(base: localRes, incoming: groupRes) else { return }
            if merged == dataOf(localRes) {
                prefsOk = true
                return
            }
            do {
                try merged.write(to: dstPrefs, options: .atomic)
                prefsOk = true
            } catch {}
        }
        guard isStillAllowed(), err2 == nil, prefsOk else {
            return failSync()
        }

        if meta.syncUserdb {
            let srcFreq = groupProfDir.appendingPathComponent("builtin_user_freq.json")
            let dstFreq = privateDir.appendingPathComponent("builtin_user_freq.json")
            var err3: NSError?
            var freqOk = false
            coordinator.coordinate(readingItemAt: srcFreq, options: [], error: &err3) { target in
                guard isStillAllowed() else { return }
                let groupRes = readBoundedFile(at: target, maxBytes: maxUserFreqBytes)
                let localRes = readBoundedFile(at: dstFreq, maxBytes: maxUserFreqBytes)
                if case .failed = groupRes { return }
                if case .failed = localRes { return }
                if case .missing = groupRes {
                    freqOk = true
                    return
                }
                guard let merged = mergeUserFreqData(base: localRes, incoming: groupRes) else { return }
                if merged == dataOf(localRes) {
                    freqOk = true
                    return
                }
                do {
                    try merged.write(to: dstFreq, options: .atomic)
                    freqOk = true
                } catch {}
            }
            guard isStillAllowed(), err3 == nil, freqOk else {
                return failSync()
            }
        }

        guard mirrorExtraDicts(
            from: groupDir,
            to: privateDir,
            coordinator: coordinator,
            maxBytesPerFile: maxExtensionExtraDictBytes,
            coordinateSourceReads: true,
            isStillAllowed: isStillAllowed
        ) else {
            return failSync()
        }

        invalidatedEnvDirs.remove(dirKey)
        updateCachedHostMeta(meta, forDirKey: dirKey)
        lastSyncTimestamp = Date().timeIntervalSince1970
        return .synced
    }

    /// PRIV01-D2 + NEW-SYNC01 + AP04-R1: Serialized under `extensionStorageLock`, re-verifies Full Access
    /// inside EVERY coordinated App Group callback, and only mirrors when `active_profile_key.txt` matches LIVE Host.
    public static func mirrorExtensionChangesIfAllowed(
        from privateDir: URL,
        hasFullAccess: Bool,
        isStillAllowed: () -> Bool = { true }
    ) {
        extensionStorageLock.lock()
        defer { extensionStorageLock.unlock() }
        guard hasFullAccess && isStillAllowed(), let groupDir = appGroupDataDirectory() else { return }
        guard let localProfileKey = currentExtensionProfileKey(in: privateDir) else { return }
        let coordinator = NSFileCoordinator(filePresenter: nil)
        let liveEnvUrl = groupDir.appendingPathComponent("host_snapshot.json")

        var liveMeta: HostMeta? = nil
        var envErr: NSError?
        coordinator.coordinate(readingItemAt: liveEnvUrl, options: [], error: &envErr) { target in
            guard isStillAllowed() else { return }
            liveMeta = parseEnvelope(at: target)?.meta
        }
        guard isStillAllowed(), let meta = liveMeta, meta.known, meta.profileKey == localProfileKey else { return }
        let groupProfDir = groupProfileDir(in: groupDir, profileKey: meta.profileKey)

        let srcPrefs = privateDir.appendingPathComponent("candidate_prefs.json")
        let dstPrefs = groupProfDir.appendingPathComponent("candidate_prefs.json")
        let localPrefsRes = readBoundedFile(at: srcPrefs)
        if case .ok = localPrefsRes {
            var err1: NSError?
            coordinator.coordinate(writingItemAt: dstPrefs, options: .forMerging, error: &err1) { target in
                guard isStillAllowed(),
                      let cur = parseEnvelope(at: liveEnvUrl)?.meta,
                      cur.known && cur.profileKey == localProfileKey else { return }
                let existingRes = readBoundedFile(at: target)
                if let merged = mergePrefJsonData(base: existingRes, incoming: localPrefsRes),
                   merged != dataOf(existingRes) {
                    guard isStillAllowed() else { return }
                    try? merged.write(to: target, options: .atomic)
                }
            }
        }

        if meta.syncUserdb && isStillAllowed() {
            let srcFreq = privateDir.appendingPathComponent("builtin_user_freq.json")
            let dstFreq = groupProfDir.appendingPathComponent("builtin_user_freq.json")
            let localFreqRes = readBoundedFile(at: srcFreq, maxBytes: maxUserFreqBytes)
            if case .ok = localFreqRes {
                var err2: NSError?
                coordinator.coordinate(writingItemAt: dstFreq, options: .forMerging, error: &err2) { target in
                    guard isStillAllowed(),
                          let current = parseEnvelope(at: liveEnvUrl)?.meta,
                          current.known && current.syncUserdb && current.profileKey == localProfileKey else {
                        return
                    }
                    let existingRes = readBoundedFile(at: target, maxBytes: maxUserFreqBytes)
                    if let merged = mergeUserFreqData(base: existingRes, incoming: localFreqRes),
                       merged != dataOf(existingRes) {
                        guard isStillAllowed() else { return }
                        try? merged.write(to: target, options: .atomic)
                    }
                }
            }
        }
    }
}
