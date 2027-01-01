import AppKit
import Combine
import CryptoKit
import Darwin
import Foundation

struct MacDownloadProgress: Sendable {
    let fraction: Double?
    let writtenBytes: Int64
    let totalBytes: Int64
    let speedBps: Double
}

struct MacUpdateInfo: Equatable {
    let currentVersion: String
    let latestVersion: String
    let hasUpdate: Bool
    let releaseUrl: String
    let assetName: String
    let assetUrl: String
    let assetSize: Int64
    let expectedSha256: String
    let releaseNotes: String
}

/// Native macOS self-updater with strict security boundaries matching Windows & Android:
/// - Queries GitHub Releases API over HTTPS with redirects disabled on metadata requests
/// - Restricts download redirects strictly to https://github.com and https://*.githubusercontent.com
/// - Enforces mandatory 64-hex SHA-256 verification (sidecar or SHA256SUMS.txt) and 150 MB cap
/// - Verifies extracted bundle ID, SemVer match/non-downgrade, `codesign --verify --deep --strict`,
///   and Apple Developer ID TeamIdentifier (`V9JR96Z9YW`) before atomic same-volume replacement
@MainActor
final class MacUpdater: ObservableObject {
    @Published var isBusy: Bool = false
    @Published var downloadProgress: Double? = nil
    @Published var updateInfo: MacUpdateInfo? = nil
    @Published var statusText: String = ""
    private var activeTask: Task<Void, Never>? = nil
    // AP17-R1: Monotonic operation generation invalidates any late MainActor progress/stage/completion updates.
    private var opGen: UInt64 = 0

    deinit {
        activeTask?.cancel()
    }

    func cancelActiveTask() {
        opGen &+= 1
        activeTask?.cancel()
        activeTask = nil
        isBusy = false
        downloadProgress = nil
    }

    var currentVersion: String {
        let raw = (Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String) ?? "1.4.0"
        return MacUpdateWorker.stripLeadingV(raw)
    }

    private static func formatMB(_ bytes: Int64) -> String {
        String(format: "%.1f MB", Double(bytes) / (1024.0 * 1024.0))
    }

    private static func formatSpeed(_ bps: Double) -> String {
        if bps >= 1024.0 * 1024.0 {
            return String(format: "%.1f MB/s", bps / (1024.0 * 1024.0))
        }
        if bps >= 1024.0 {
            return String(format: "%.0f KB/s", bps / 1024.0)
        }
        return "\(Int(bps.rounded())) B/s"
    }

    func checkForUpdates() {
        guard !isBusy else { return }
        opGen &+= 1
        let myGen = opGen
        isBusy = true
        downloadProgress = nil
        statusText = "正在检查 GitHub 最新正式版…"
        let curVer = currentVersion

        activeTask?.cancel()
        activeTask = Task.detached(priority: .userInitiated) { [weak self] in
            do {
                let info = try await MacUpdateWorker.fetchLatestUpdateInfo(currentVersion: curVer)
                await MainActor.run {
                    guard let self = self, self.opGen == myGen else { return }
                    self.activeTask = nil
                    self.updateInfo = info
                    if info.hasUpdate {
                        let mb = String(format: "%.1f MB", Double(info.assetSize) / (1024.0 * 1024.0))
                        self.statusText = "发现新版本 v\(info.latestVersion)（\(mb) · 已获取 SHA-256 校验值）"
                    } else {
                        self.statusText = "✅ 当前已是最新版本（v\(info.currentVersion)）"
                    }
                    self.isBusy = false
                }
            } catch is CancellationError {
                await MainActor.run {
                    guard let self = self, self.opGen == myGen else { return }
                    self.activeTask = nil
                    self.isBusy = false
                }
            } catch {
                await MainActor.run {
                    guard let self = self, self.opGen == myGen else { return }
                    self.activeTask = nil
                    self.statusText = "❌ 检查更新失败：\(error.localizedDescription)"
                    self.isBusy = false
                }
            }
        }
    }

    func downloadAndInstallUpdate() {
        guard !isBusy, let info = updateInfo, info.hasUpdate else { return }
        opGen &+= 1
        let myGen = opGen
        isBusy = true
        downloadProgress = 0.0
        statusText = "正在下载 v\(info.latestVersion) 官方公证安装包…"

        activeTask?.cancel()
        activeTask = Task.detached(priority: .userInitiated) { [weak self] in
            do {
                let outcome = try await MacUpdateWorker.performVerifiedInstall(
                    info: info,
                    onProgress: { prog in
                        Task { @MainActor in
                            guard let self = self, self.opGen == myGen else { return }
                            self.downloadProgress = prog.fraction
                            let speedStr = prog.speedBps > 0 ? " · \(Self.formatSpeed(prog.speedBps))" : ""
                            if let frac = prog.fraction, prog.totalBytes > 0 {
                                let pct = Int((frac * 100.0).rounded())
                                self.statusText = "正在下载 v\(info.latestVersion)… \(pct)%（\(Self.formatMB(prog.writtenBytes)) / \(Self.formatMB(prog.totalBytes))\(speedStr)）"
                            } else {
                                self.statusText = "正在下载 v\(info.latestVersion)… \(Self.formatMB(prog.writtenBytes))\(speedStr)"
                            }
                        }
                    },
                    onStage: { msg in
                        Task { @MainActor in
                            guard let self = self, self.opGen == myGen else { return }
                            self.downloadProgress = nil
                            self.statusText = msg
                        }
                    }
                )
                await MainActor.run {
                    guard let self = self, self.opGen == myGen else { return }
                    self.activeTask = nil
                    self.downloadProgress = nil
                    self.statusText = outcome.message
                    if outcome.shouldRelaunch {
                        // MAC06 + AP-16: Commit any active composition and flush user freq before terminating IMK.
                        AppDelegate.activeController?.commitComposition(nil)
                        AppDelegate.persistenceQueue.sync {
                            _ = AppDelegate.sharedEngine.flushUserFreq()
                        }
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.9) {
                            NSApp.terminate(nil)
                        }
                    } else {
                        self.isBusy = false
                    }
                }
            } catch is CancellationError {
                await MainActor.run {
                    guard let self = self, self.opGen == myGen else { return }
                    self.activeTask = nil
                    self.downloadProgress = nil
                    self.statusText = "已取消更新"
                    self.isBusy = false
                }
            } catch {
                await MainActor.run {
                    guard let self = self, self.opGen == myGen else { return }
                    self.activeTask = nil
                    self.downloadProgress = nil
                    self.statusText = "❌ 更新失败：\(error.localizedDescription)"
                    self.isBusy = false
                }
            }
        }
    }
}

// MARK: - Background Worker (strictly off MainActor)

private enum MacUpdateWorker {
    static let repo = "swy2018/XingYuIME"
    static let expectedBundleId = "com.xingyuime.inputmethod.XingYu"
    static let expectedTeamId = "V9JR96Z9YW"
    // MAC02: Strict Apple TN3127 Developer ID Application designated requirement
    static let developerIdRequirement =
        "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] " +
        "and certificate leaf[field.1.2.840.113635.100.6.1.13] " +
        "and certificate leaf[subject.OU] = \"V9JR96Z9YW\" " +
        "and identifier \"com.xingyuime.inputmethod.XingYu\""
    static let maxAssetBytes: Int64 = 150 * 1024 * 1024
    static let maxUncompressedArchiveBytes: UInt64 = 250 * 1024 * 1024
    static let maxArchiveEntries: Int = 4096
    static let maxMetadataBytes: Int = 2 * 1024 * 1024
    static let maxChecksumBytes: Int = 512 * 1024
    // AP08-R1: Official macOS release ZIPs bundle these 3 legal files alongside XingYuIME.app
    static let allowedTopLevelRegularFiles: Set<String> = [
        "LICENSE",
        "THIRD_PARTY_NOTICES.md",
        "PRIVACY.md",
    ]
    // AP-16: Dedicated queue so synchronous Process/FileHandle I/O never stalls Swift cooperative pool
    private static let ioQueue = DispatchQueue(label: "com.xingyuime.macos.updater.io", qos: .userInitiated)

    private final class CancelFlag: @unchecked Sendable {
        private let lock = NSLock()
        private var cancelled = false

        func cancel() {
            lock.lock()
            cancelled = true
            lock.unlock()
        }

        var isCancelled: Bool {
            lock.lock()
            defer { lock.unlock() }
            return cancelled
        }
    }

    struct InstallOutcome {
        let message: String
        let shouldRelaunch: Bool
    }

    static func stripLeadingV(_ s: String) -> String {
        let trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("v") || trimmed.hasPrefix("V") {
            return String(trimmed.dropFirst())
        }
        return trimmed
    }

    struct SemVer: Comparable {
        let major: UInt64
        let minor: UInt64
        let patch: UInt64
        let pre: [String]

        init?(_ raw: String) {
            let s = MacUpdateWorker.stripLeadingV(raw)
            let noBuild = s.split(separator: "+", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? s
            let parts = noBuild.split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
            let coreParts = parts[0].split(separator: ".", omittingEmptySubsequences: false)
            guard coreParts.count == 3,
                  let maj = UInt64(coreParts[0]),
                  let min = UInt64(coreParts[1]),
                  let pat = UInt64(coreParts[2]) else {
                return nil
            }
            self.major = maj
            self.minor = min
            self.patch = pat
            if parts.count == 2 && !parts[1].isEmpty {
                self.pre = parts[1].split(separator: ".", omittingEmptySubsequences: false).map(String.init)
            } else {
                self.pre = []
            }
        }

        static func < (lhs: SemVer, rhs: SemVer) -> Bool {
            if lhs.major != rhs.major { return lhs.major < rhs.major }
            if lhs.minor != rhs.minor { return lhs.minor < rhs.minor }
            if lhs.patch != rhs.patch { return lhs.patch < rhs.patch }
            if lhs.pre.isEmpty && rhs.pre.isEmpty { return false }
            if lhs.pre.isEmpty { return false }
            if rhs.pre.isEmpty { return true }
            let count = min(lhs.pre.count, rhs.pre.count)
            for i in 0..<count {
                let a = lhs.pre[i], b = rhs.pre[i]
                if a == b { continue }
                if let na = UInt64(a), let nb = UInt64(b) {
                    return na < nb
                }
                if UInt64(a) != nil { return true }
                if UInt64(b) != nil { return false }
                return a < b
            }
            return lhs.pre.count < rhs.pre.count
        }
    }

    static func isNewerVersion(latest: String, current: String) -> Bool {
        guard let lv = SemVer(latest), let cv = SemVer(current) else {
            return false
        }
        return lv > cv
    }

    static func isAllowedGitHubReleaseUrl(_ raw: String) -> Bool {
        guard let url = URL(string: raw),
              url.scheme?.lowercased() == "https",
              url.user == nil,
              url.password == nil,
              url.host?.lowercased() == "github.com",
              (url.port == nil || url.port == 443) else {
            return false
        }
        let path = url.path
        return path.hasPrefix("/\(repo)/releases/download/") && !path.contains("..")
    }

    static func isAllowedRedirectUrl(_ url: URL) -> Bool {
        guard url.scheme?.lowercased() == "https",
              url.user == nil,
              url.password == nil,
              (url.port == nil || url.port == 443),
              let host = url.host?.lowercased(), !host.isEmpty else {
            return false
        }
        if host == "github.com" { return true }
        if host.hasSuffix(".githubusercontent.com") && host.count > ".githubusercontent.com".count {
            return true
        }
        return false
    }

    static func validateSha256Hex(_ raw: String) -> String? {
        let cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard cleaned.count == 64,
              cleaned.unicodeScalars.allSatisfy({ ($0.value >= 48 && $0.value <= 57) || ($0.value >= 97 && $0.value <= 102) }) else {
            return nil
        }
        return cleaned
    }

    static func parseSha256(content: String, assetName: String, allowBareHash: Bool) -> String? {
        let lines = content.components(separatedBy: .newlines)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        for line in lines {
            let tokens = line.split(maxSplits: 1, whereSeparator: { $0 == " " || $0 == "\t" })
            if tokens.count == 2, let hex = validateSha256Hex(String(tokens[0])) {
                let rawName = String(tokens[1]).trimmingCharacters(in: .whitespaces)
                let cleanedName = rawName.hasPrefix("*") ? String(rawName.dropFirst()) : rawName
                let baseName = (cleanedName as NSString).lastPathComponent
                if cleanedName == assetName || baseName == assetName {
                    return hex
                }
            }
        }
        if allowBareHash && lines.count == 1 {
            return validateSha256Hex(lines[0])
        }
        return nil
    }

    static func updaterError(_ msg: String) -> NSError {
        NSError(domain: "com.xingyuime.updater", code: 1, userInfo: [NSLocalizedDescriptionKey: msg])
    }

    /// MAC07: Chunk-streaming bounded HTTP reader enforcing redirect whitelist & hard byte cap before buffering.
    private final class BoundedDataDelegate: NSObject, URLSessionDataDelegate {
        private let allowDownloadRedirects: Bool
        private let maxBytes: Int
        private let statusValidator: (Int) -> Bool
        private let statusError: (Int) -> String
        private let sizeError: String
        private let lock = NSLock()
        private var continuation: CheckedContinuation<Data, Error>?
        private var task: URLSessionDataTask?
        private var isCancelled = false
        private var buffer = Data()
        private var terminalError: Error?

        init(
            allowDownloadRedirects: Bool,
            maxBytes: Int,
            statusValidator: @escaping (Int) -> Bool,
            statusError: @escaping (Int) -> String,
            sizeError: String
        ) {
            self.allowDownloadRedirects = allowDownloadRedirects
            self.maxBytes = maxBytes
            self.statusValidator = statusValidator
            self.statusError = statusError
            self.sizeError = sizeError
        }

        func start(request: URLRequest, session: URLSession) async throws -> Data {
            try await withTaskCancellationHandler {
                try await withCheckedThrowingContinuation { cont in
                    self.lock.lock()
                    if self.isCancelled {
                        self.lock.unlock()
                        cont.resume(throwing: CancellationError())
                        return
                    }
                    self.continuation = cont
                    let dataTask = session.dataTask(with: request)
                    self.task = dataTask
                    self.lock.unlock()
                    dataTask.resume()
                }
            } onCancel: {
                self.lock.lock()
                self.isCancelled = true
                let t = self.task
                self.lock.unlock()
                t?.cancel()
            }
        }

        private func finish(_ result: Result<Data, Error>) {
            lock.lock()
            let cont = continuation
            continuation = nil
            task = nil
            lock.unlock()
            cont?.resume(with: result)
        }

        func urlSession(
            _ session: URLSession,
            task: URLSessionTask,
            willPerformHTTPRedirection response: HTTPURLResponse,
            newRequest request: URLRequest,
            completionHandler: @escaping (URLRequest?) -> Void
        ) {
            guard allowDownloadRedirects,
                  let nextUrl = request.url,
                  MacUpdateWorker.isAllowedRedirectUrl(nextUrl) else {
                completionHandler(nil)
                return
            }
            completionHandler(request)
        }

        func urlSession(
            _ session: URLSession,
            dataTask: URLSessionDataTask,
            didReceive response: URLResponse,
            completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
        ) {
            guard let http = response as? HTTPURLResponse else {
                lock.lock(); terminalError = MacUpdateWorker.updaterError("网络响应异常"); lock.unlock()
                completionHandler(.cancel)
                return
            }
            guard statusValidator(http.statusCode) else {
                lock.lock(); terminalError = MacUpdateWorker.updaterError(statusError(http.statusCode)); lock.unlock()
                completionHandler(.cancel)
                return
            }
            if http.expectedContentLength > Int64(maxBytes) {
                lock.lock(); terminalError = MacUpdateWorker.updaterError(sizeError); lock.unlock()
                completionHandler(.cancel)
                return
            }
            completionHandler(.allow)
        }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
            lock.lock()
            let nextSize = buffer.count + data.count
            if nextSize > maxBytes {
                terminalError = MacUpdateWorker.updaterError(sizeError)
                lock.unlock()
                dataTask.cancel()
                return
            }
            buffer.append(data)
            lock.unlock()
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
            lock.lock()
            let customErr = terminalError
            let payload = buffer
            lock.unlock()
            if let customErr = customErr {
                finish(.failure(customErr))
                return
            }
            if let error = error {
                finish(.failure(error))
                return
            }
            finish(.success(payload))
        }
    }

    private struct GitHubAsset: Decodable {
        let name: String
        let browser_download_url: String
        let size: Int64
    }

    private struct GitHubRelease: Decodable {
        let tag_name: String
        let html_url: String?
        let body: String?
        let draft: Bool?
        let prerelease: Bool?
        let assets: [GitHubAsset]
    }

    private static func fetchBoundedText(urlStr: String, userAgent: String) async throws -> String {
        guard isAllowedGitHubReleaseUrl(urlStr), let url = URL(string: urlStr) else {
            throw updaterError("校验文件地址不在官方发布白名单内")
        }
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 15
        cfg.timeoutIntervalForResource = 30
        let delegate = BoundedDataDelegate(
            allowDownloadRedirects: true,
            maxBytes: maxChecksumBytes,
            statusValidator: { (200...299).contains($0) },
            statusError: { _ in "获取校验文件失败" },
            sizeError: "校验文件体积超出安全上限"
        )
        let session = URLSession(configuration: cfg, delegate: delegate, delegateQueue: nil)
        defer { session.invalidateAndCancel() }

        var req = URLRequest(url: url)
        req.setValue(userAgent, forHTTPHeaderField: "User-Agent")
        let data = try await delegate.start(request: req, session: session)
        guard let text = String(data: data, encoding: .utf8) else {
            throw updaterError("校验文件编码无效")
        }
        return text
    }

    static func fetchLatestUpdateInfo(currentVersion: String) async throws -> MacUpdateInfo {
        guard let apiUrl = URL(string: "https://api.github.com/repos/\(repo)/releases/latest") else {
            throw updaterError("更新接口地址无效")
        }
        let ua = "XingYuIME/\(currentVersion) (macOS)"
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 15
        cfg.timeoutIntervalForResource = 20
        let delegate = BoundedDataDelegate(
            allowDownloadRedirects: false,
            maxBytes: maxMetadataBytes,
            statusValidator: { $0 == 200 },
            statusError: { "GitHub 接口返回 HTTP \($0)" },
            sizeError: "发布元数据体积异常"
        )
        let session = URLSession(configuration: cfg, delegate: delegate, delegateQueue: nil)
        defer { session.invalidateAndCancel() }

        var req = URLRequest(url: apiUrl)
        req.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        req.setValue(ua, forHTTPHeaderField: "User-Agent")
        let data = try await delegate.start(request: req, session: session)
        let rel = try JSONDecoder().decode(GitHubRelease.self, from: data)
        if rel.draft == true || rel.prerelease == true {
            throw updaterError("最新版本尚未正式发布")
        }
        let latestVer = stripLeadingV(rel.tag_name)
        guard SemVer(latestVer) != nil else {
            throw updaterError("无法解析版本号 \(rel.tag_name)")
        }
        let hasUpdate = isNewerVersion(latest: latestVer, current: currentVersion)
        let releaseUrl = rel.html_url ?? "https://github.com/\(repo)/releases/latest"

        // Strictly require the Apple Developer ID signed & notarized Universal2 asset (never unsigned!)
        let allowedNames = [
            "XingYuIME-macOS-Universal2-signed-notarized.zip",
            "XingYuIME-\(latestVer)-macOS-Universal2-signed-notarized.zip",
        ]
        let matchedAsset = rel.assets.first(where: { allowedNames.contains($0.name) })

        if !hasUpdate {
            return MacUpdateInfo(
                currentVersion: currentVersion,
                latestVersion: latestVer,
                hasUpdate: false,
                releaseUrl: releaseUrl,
                assetName: matchedAsset?.name ?? "",
                assetUrl: matchedAsset?.browser_download_url ?? "",
                assetSize: matchedAsset?.size ?? 0,
                expectedSha256: "",
                releaseNotes: String((rel.body ?? "").prefix(1000))
            )
        }

        guard let asset = matchedAsset else {
            throw updaterError("发现新版本 v\(latestVer)，但尚未包含 Apple 公证签名 macOS 安装包，请稍后重试")
        }
        guard isAllowedGitHubReleaseUrl(asset.browser_download_url) else {
            throw updaterError("发布包下载地址不在官方白名单内")
        }
        guard asset.size > 0 && asset.size <= maxAssetBytes else {
            throw updaterError("发布包体积超出安全上限 (150 MB)")
        }

        var sha: String? = nil
        let sidecarName = "\(asset.name).sha256"
        if let sidecar = rel.assets.first(where: { $0.name == sidecarName }),
           let txt = try? await fetchBoundedText(urlStr: sidecar.browser_download_url, userAgent: ua) {
            sha = parseSha256(content: txt, assetName: asset.name, allowBareHash: true)
        }
        if sha == nil,
           let sums = rel.assets.first(where: { $0.name == "SHA256SUMS.txt" }),
           let txt = try? await fetchBoundedText(urlStr: sums.browser_download_url, userAgent: ua) {
            sha = parseSha256(content: txt, assetName: asset.name, allowBareHash: false)
        }
        guard let validSha = sha else {
            throw updaterError("新版本缺少可验证的 SHA-256 校验值，已拒绝自动更新")
        }

        return MacUpdateInfo(
            currentVersion: currentVersion,
            latestVersion: latestVer,
            hasUpdate: true,
            releaseUrl: releaseUrl,
            assetName: asset.name,
            assetUrl: asset.browser_download_url,
            assetSize: asset.size,
            expectedSha256: validSha,
            releaseNotes: String((rel.body ?? "").prefix(1000))
        )
    }

    private final class BoundedDownloadDelegate: NSObject, URLSessionDownloadDelegate {
        private let destZipURL: URL
        private let expectedSize: Int64
        private let onProgress: (MacDownloadProgress) -> Void
        private var continuation: CheckedContinuation<URL, Error>?
        private var downloadTaskRef: URLSessionDownloadTask?
        private let lock = NSLock()
        private var isCancelled = false
        private var sizeExceeded = false
        private var badStatusCode: Int? = nil
        private var lastReportedFrac: Double = -1.0
        private var lastReportTime: CFAbsoluteTime = 0
        private var startTime: CFAbsoluteTime = CFAbsoluteTimeGetCurrent()
        private var winStartTime: CFAbsoluteTime = CFAbsoluteTimeGetCurrent()
        private var winStartBytes: Int64 = 0
        private var smoothedSpeedBps: Double = 0

        init(destZipURL: URL, expectedSize: Int64, onProgress: @escaping (MacDownloadProgress) -> Void) {
            self.destZipURL = destZipURL
            self.expectedSize = expectedSize
            self.onProgress = onProgress
        }

        func start(request: URLRequest, session: URLSession) async throws -> URL {
            try await withTaskCancellationHandler {
                try await withCheckedThrowingContinuation { cont in
                    self.lock.lock()
                    if self.isCancelled {
                        self.lock.unlock()
                        cont.resume(throwing: CancellationError())
                        return
                    }
                    self.continuation = cont
                    let task = session.downloadTask(with: request)
                    self.downloadTaskRef = task
                    self.lock.unlock()
                    task.resume()
                }
            } onCancel: {
                self.lock.lock()
                self.isCancelled = true
                let t = self.downloadTaskRef
                self.lock.unlock()
                t?.cancel()
            }
        }

        private func finish(_ result: Result<URL, Error>) {
            lock.lock()
            let cont = continuation
            continuation = nil
            downloadTaskRef = nil
            lock.unlock()
            cont?.resume(with: result)
        }

        func urlSession(
            _ session: URLSession,
            task: URLSessionTask,
            willPerformHTTPRedirection response: HTTPURLResponse,
            newRequest request: URLRequest,
            completionHandler: @escaping (URLRequest?) -> Void
        ) {
            guard let nextUrl = request.url, MacUpdateWorker.isAllowedRedirectUrl(nextUrl) else {
                completionHandler(nil)
                return
            }
            completionHandler(request)
        }

        func urlSession(
            _ session: URLSession,
            downloadTask: URLSessionDownloadTask,
            didWriteData bytesWritten: Int64,
            totalBytesWritten: Int64,
            totalBytesExpectedToWrite: Int64
        ) {
            if totalBytesWritten > MacUpdateWorker.maxAssetBytes || totalBytesExpectedToWrite > MacUpdateWorker.maxAssetBytes {
                lock.lock()
                sizeExceeded = true
                lock.unlock()
                downloadTask.cancel()
                return
            }
            let denom = totalBytesExpectedToWrite > 0 ? totalBytesExpectedToWrite : expectedSize
            let now = CFAbsoluteTimeGetCurrent()
            let frac: Double? = denom > 0
                ? min(1.0, max(0.0, Double(totalBytesWritten) / Double(denom)))
                : nil
            var emitPayload: MacDownloadProgress? = nil
            lock.lock()
            let winDt = now - winStartTime
            if winDt >= 0.25 {
                let inst = Double(max(0, totalBytesWritten - winStartBytes)) / winDt
                smoothedSpeedBps = smoothedSpeedBps > 0 ? (smoothedSpeedBps * 0.6 + inst * 0.4) : inst
                winStartTime = now
                winStartBytes = totalBytesWritten
            } else if smoothedSpeedBps == 0 {
                let totDt = now - startTime
                if totDt >= 0.05 {
                    smoothedSpeedBps = Double(totalBytesWritten) / totDt
                }
            }
            let shouldEmit: Bool
            if let f = frac {
                shouldEmit = (f >= 1.0)
                    || (f - lastReportedFrac >= 0.01)
                    || (now - lastReportTime >= 0.1)
                if shouldEmit {
                    lastReportedFrac = f
                    lastReportTime = now
                }
            } else {
                shouldEmit = (now - lastReportTime >= 0.15)
                if shouldEmit {
                    lastReportTime = now
                }
            }
            if shouldEmit {
                emitPayload = MacDownloadProgress(
                    fraction: frac,
                    writtenBytes: totalBytesWritten,
                    totalBytes: denom > 0 ? denom : 0,
                    speedBps: smoothedSpeedBps
                )
            }
            lock.unlock()
            if let payload = emitPayload {
                onProgress(payload)
            }
        }

        func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
            if let http = downloadTask.response as? HTTPURLResponse, http.statusCode != 200 {
                lock.lock()
                badStatusCode = http.statusCode
                lock.unlock()
                return
            }
            do {
                if FileManager.default.fileExists(atPath: destZipURL.path) {
                    try FileManager.default.removeItem(at: destZipURL)
                }
                try FileManager.default.moveItem(at: location, to: destZipURL)
                finish(.success(destZipURL))
            } catch {
                finish(.failure(error))
            }
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
            lock.lock()
            let exceeded = sizeExceeded
            let badCode = badStatusCode
            lock.unlock()
            if exceeded {
                finish(.failure(MacUpdateWorker.updaterError("下载体积超出安全上限 (150 MB)，已中止")))
                return
            }
            if let code = badCode {
                finish(.failure(MacUpdateWorker.updaterError("下载安装包返回 HTTP \(code)")))
                return
            }
            if let error = error {
                finish(.failure(error))
            } else {
                finish(.failure(MacUpdateWorker.updaterError("下载未完成，请重试")))
            }
        }
    }

    private static func sha256FileStreaming(_ url: URL, cancelFlag: CancelFlag) throws -> String {
        let fh = try FileHandle(forReadingFrom: url)
        defer { try? fh.close() }
        var hasher = SHA256()
        var total: Int64 = 0
        while true {
            if cancelFlag.isCancelled { throw CancellationError() }
            let chunk = try fh.read(upToCount: 64 * 1024) ?? Data()
            if chunk.isEmpty { break }
            total += Int64(chunk.count)
            if total > maxAssetBytes {
                throw updaterError("安装包体积超出安全上限 (150 MB)")
            }
            hasher.update(data: chunk)
        }
        let digest = hasher.finalize()
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    /// AP17-R2: Propagates Swift Task cancellation directly into ioQueue work via atomic CancelFlag.
    private static func runOnIOQueue<T>(_ work: @escaping (CancelFlag) throws -> T) async throws -> T {
        try Task.checkCancellation()
        let flag = CancelFlag()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { cont in
                ioQueue.async {
                    if flag.isCancelled {
                        cont.resume(throwing: CancellationError())
                        return
                    }
                    do {
                        cont.resume(returning: try work(flag))
                    } catch {
                        cont.resume(throwing: error)
                    }
                }
            }
        } onCancel: {
            flag.cancel()
        }
    }

    /// AP16-R1 + AP16-R2: Asynchronous subprocess runner with ONE dedicated pipe reader (no concurrent
    /// readabilityHandler/terminationHandler reads), serialized start/cancel locking, hard wall-clock timeout,
    /// and guaranteed child process exit BEFORE returning so staging cleanup never races a live subprocess.
    private final class BoundedProcessRunner: @unchecked Sendable {
        private let lock = NSLock()
        private var output = Data()
        private var resumed = false
        private var started = false
        private var cancelled = false
        private var timedOut = false
        private var procExited = false
        private var eofReached = false
        private var exitStatus: Int32 = -1
        private var continuation: CheckedContinuation<(Int32, String), Error>?
        private var proc: Process?
        private var readHandle: FileHandle?
        private var timeoutWork: DispatchWorkItem?
        private var eofGraceWork: DispatchWorkItem?
        private let maxOutputBytes: Int
        private var timeoutErrMsg: String = ""

        init(maxOutputBytes: Int) {
            self.maxOutputBytes = maxOutputBytes
        }

        private func append(_ chunk: Data) {
            lock.lock()
            let remaining = maxOutputBytes - output.count
            if remaining > 0 {
                output.append(chunk.prefix(remaining))
            }
            lock.unlock()
        }

        private func terminateProcess(_ p: Process) {
            guard p.isRunning else { return }
            p.terminate()
            let pid = p.processIdentifier
            DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + 0.5) {
                if p.isRunning && pid > 0 {
                    _ = Darwin.kill(pid, SIGKILL)
                }
            }
        }

        private func tryCompleteLocked() -> (CheckedContinuation<(Int32, String), Error>, Result<(Int32, String), Error>, FileHandle?, DispatchWorkItem?, DispatchWorkItem?)? {
            if resumed { return nil }
            if timedOut || cancelled {
                // AP16-R2: Wait until child process has actually terminated before returning so defer cleanup is safe!
                guard procExited || !started else { return nil }
                resumed = true
                let cont = continuation
                continuation = nil
                let rh = readHandle
                readHandle = nil
                let tw = timeoutWork
                timeoutWork = nil
                let eg = eofGraceWork
                eofGraceWork = nil
                let err: Error = cancelled ? CancellationError() : MacUpdateWorker.updaterError(timeoutErrMsg)
                return cont.map { ($0, .failure(err), rh, tw, eg) }
            }
            if procExited && eofReached {
                resumed = true
                let cont = continuation
                continuation = nil
                let rh = readHandle
                readHandle = nil
                let tw = timeoutWork
                timeoutWork = nil
                let eg = eofGraceWork
                eofGraceWork = nil
                let text = String(data: output, encoding: .utf8) ?? ""
                return cont.map { ($0, .success((exitStatus, text)), rh, tw, eg) }
            }
            return nil
        }

        private func finishIfReady() {
            lock.lock()
            let ready = tryCompleteLocked()
            lock.unlock()
            if let (cont, result, rh, tw, eg) = ready {
                tw?.cancel()
                eg?.cancel()
                try? rh?.close()
                cont.resume(with: result)
            }
        }

        func run(_ launchPath: String, arguments: [String], timeoutSeconds: TimeInterval) async throws -> (Int32, String) {
            self.timeoutErrMsg = "执行系统工具超时（\(Int(timeoutSeconds))s）"
            return try await withTaskCancellationHandler {
                try await withCheckedThrowingContinuation { cont in
                    let p = Process()
                    p.executableURL = URL(fileURLWithPath: launchPath)
                    p.arguments = arguments
                    let pipe = Pipe()
                    p.standardOutput = pipe
                    p.standardError = pipe
                    let rh = pipe.fileHandleForReading
                    let wh = pipe.fileHandleForWriting

                    p.terminationHandler = { [weak self] finishedProc in
                        guard let self = self else { return }
                        var scheduleEofGrace = false
                        self.lock.lock()
                        self.exitStatus = finishedProc.terminationStatus
                        self.procExited = true
                        if !self.eofReached && !self.cancelled && !self.timedOut {
                            scheduleEofGrace = true
                        }
                        self.lock.unlock()
                        self.finishIfReady()
                        if scheduleEofGrace {
                            let grace = DispatchWorkItem { [weak self] in
                                guard let self = self else { return }
                                self.lock.lock()
                                self.eofReached = true
                                self.lock.unlock()
                                self.finishIfReady()
                            }
                            self.lock.lock()
                            if !self.resumed && !self.eofReached {
                                self.eofGraceWork = grace
                                DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + 1.0, execute: grace)
                            }
                            self.lock.unlock()
                        }
                    }

                    // AP16-R1: Serialize cancel check, process registration, and launch under lock!
                    self.lock.lock()
                    if self.cancelled {
                        self.resumed = true
                        self.lock.unlock()
                        try? rh.close()
                        try? wh.close()
                        cont.resume(throwing: CancellationError())
                        return
                    }
                    self.continuation = cont
                    self.proc = p
                    self.readHandle = rh
                    do {
                        try p.run()
                        self.started = true
                    } catch {
                        self.resumed = true
                        self.continuation = nil
                        self.proc = nil
                        self.readHandle = nil
                        self.lock.unlock()
                        try? rh.close()
                        try? wh.close()
                        cont.resume(throwing: error)
                        return
                    }
                    let tw = DispatchWorkItem { [weak self] in
                        guard let self = self else { return }
                        self.lock.lock()
                        if self.resumed {
                            self.lock.unlock()
                            return
                        }
                        self.timedOut = true
                        let runningProc = self.proc
                        self.lock.unlock()
                        if let runningProc = runningProc {
                            self.terminateProcess(runningProc)
                        }
                        self.finishIfReady()
                    }
                    self.timeoutWork = tw
                    self.lock.unlock()

                    try? wh.close()
                    DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + timeoutSeconds, execute: tw)

                    // AP16-R1: Single dedicated pipe reader drains stdout+stderr sequentially to EOF.
                    DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                        while true {
                            do {
                                guard let chunk = try rh.read(upToCount: 16 * 1024), !chunk.isEmpty else {
                                    break
                                }
                                self?.append(chunk)
                            } catch {
                                break
                            }
                        }
                        try? rh.close()
                        guard let self = self else { return }
                        self.lock.lock()
                        self.eofReached = true
                        self.lock.unlock()
                        self.finishIfReady()
                    }
                }
            } onCancel: {
                self.lock.lock()
                self.cancelled = true
                let runningProc = self.started ? self.proc : nil
                self.lock.unlock()
                if let runningProc = runningProc {
                    self.terminateProcess(runningProc)
                }
                self.finishIfReady()
            }
        }
    }

    private static func runProcessAsync(
        _ launchPath: String,
        arguments: [String],
        timeoutSeconds: TimeInterval = 25,
        maxOutputBytes: Int = 64 * 1024
    ) async throws -> (Int32, String) {
        let runner = BoundedProcessRunner(maxOutputBytes: maxOutputBytes)
        return try await runner.run(launchPath, arguments: arguments, timeoutSeconds: timeoutSeconds)
    }

    private static func readUInt16LE(_ data: Data, at offset: Int) -> UInt16 {
        UInt16(data[offset]) | (UInt16(data[offset + 1]) << 8)
    }

    private static func readUInt32LE(_ data: Data, at offset: Int) -> UInt32 {
        UInt32(data[offset])
            | (UInt32(data[offset + 1]) << 8)
            | (UInt32(data[offset + 2]) << 16)
            | (UInt32(data[offset + 3]) << 24)
    }

    private static func readUInt64LE(_ data: Data, at offset: Int) -> UInt64 {
        let lo = UInt64(readUInt32LE(data, at: offset))
        let hi = UInt64(readUInt32LE(data, at: offset + 4))
        return lo | (hi << 32)
    }

    /// AP08: Pure-Swift ZIP Central Directory pre-validator (entry count, single/total uncompressed byte caps,
    /// path traversal, encryption, and bundle root containment) BEFORE calling `ditto -x -k`.
    private static func validateZipArchiveBeforeExtract(_ zipURL: URL) throws {
        let fh = try FileHandle(forReadingFrom: zipURL)
        defer { try? fh.close() }
        let fileSize = try fh.seekToEnd()
        guard fileSize >= 22 && fileSize <= UInt64(maxAssetBytes) else {
            throw updaterError("更新压缩包体积异常，已中止解压")
        }

        let tailLen = min(fileSize, UInt64(65535 + 22))
        let tailOffset = fileSize - tailLen
        try fh.seek(toOffset: tailOffset)
        let tail = try fh.read(upToCount: Int(tailLen)) ?? Data()
        guard tail.count >= 22 else {
            throw updaterError("更新压缩包格式无效（缺少 ZIP 目录尾）")
        }

        var eocdPos: Int? = nil
        var i = tail.count - 22
        while i >= 0 {
            if readUInt32LE(tail, at: i) == 0x06054b50 {
                let commentLen = Int(readUInt16LE(tail, at: i + 20))
                if i + 22 + commentLen == tail.count {
                    eocdPos = i
                    break
                }
            }
            if i == 0 { break }
            i -= 1
        }
        guard let eocd = eocdPos else {
            throw updaterError("更新压缩包格式无效（无法定位 ZIP 目录）")
        }

        var totalEntries = UInt64(readUInt16LE(tail, at: eocd + 10))
        var cdSize = UInt64(readUInt32LE(tail, at: eocd + 12))
        var cdOffset = UInt64(readUInt32LE(tail, at: eocd + 16))

        if totalEntries == 0xFFFF || cdSize == 0xFFFFFFFF || cdOffset == 0xFFFFFFFF {
            guard eocd >= 20, readUInt32LE(tail, at: eocd - 20) == 0x07064b50 else {
                throw updaterError("更新压缩包 ZIP64 目录结构无效")
            }
            let z64EocdOffset = readUInt64LE(tail, at: eocd - 12)
            // AP08-R2: Overflow-safe subtraction instead of z64EocdOffset + 56
            guard fileSize >= 56 && z64EocdOffset <= fileSize - 56 else {
                throw updaterError("更新压缩包 ZIP64 偏移越界")
            }
            try fh.seek(toOffset: z64EocdOffset)
            let z64 = try fh.read(upToCount: 56) ?? Data()
            guard z64.count == 56, readUInt32LE(z64, at: 0) == 0x06064b50 else {
                throw updaterError("更新压缩包 ZIP64 头无效")
            }
            totalEntries = readUInt64LE(z64, at: 32)
            cdSize = readUInt64LE(z64, at: 40)
            cdOffset = readUInt64LE(z64, at: 48)
        }

        guard totalEntries > 0 && totalEntries <= UInt64(maxArchiveEntries) else {
            throw updaterError("更新压缩包条目数超出安全上限（最多 \(maxArchiveEntries) 个）")
        }
        // AP08-R2: Overflow-safe bounds check on Central Directory size & offset
        guard cdSize <= 8 * 1024 * 1024 && cdSize <= fileSize && cdOffset <= fileSize - cdSize else {
            throw updaterError("更新压缩包中央目录大小或偏移异常")
        }

        try fh.seek(toOffset: cdOffset)
        let cd = try fh.read(upToCount: Int(cdSize)) ?? Data()
        guard cd.count == Int(cdSize) else {
            throw updaterError("无法完整读取更新压缩包中央目录")
        }

        var cursor = 0
        var parsedEntries = 0
        var totalUncompressed: UInt64 = 0
        var sawAppBundleEntry = false

        while cursor < cd.count {
            guard cd.count - cursor >= 46, readUInt32LE(cd, at: cursor) == 0x02014b50 else {
                throw updaterError("更新压缩包中央目录条目损坏")
            }
            let versionMadeBy = readUInt16LE(cd, at: cursor + 4)
            let flags = readUInt16LE(cd, at: cursor + 8)
            if (flags & 0x0001) != 0 {
                throw updaterError("更新压缩包包含加密条目，已拒绝解压")
            }
            let rawComp = readUInt32LE(cd, at: cursor + 20)
            let rawUncomp = readUInt32LE(cd, at: cursor + 24)
            let nameLen = Int(readUInt16LE(cd, at: cursor + 28))
            let extraLen = Int(readUInt16LE(cd, at: cursor + 30))
            let commentLen = Int(readUInt16LE(cd, at: cursor + 32))
            let extAttr = readUInt32LE(cd, at: cursor + 38)
            let rawLocalOff = readUInt32LE(cd, at: cursor + 42)
            let entrySpan = 46 + nameLen + extraLen + commentLen
            guard entrySpan <= cd.count - cursor else {
                throw updaterError("更新压缩包条目长度越界")
            }
            let nextCursor = cursor + entrySpan

            let nameData = cd.subdata(in: (cursor + 46)..<(cursor + 46 + nameLen))
            guard !nameData.contains(0), let name = String(data: nameData, encoding: .utf8), !name.isEmpty else {
                throw updaterError("更新压缩包包含非法文件名")
            }
            if name.hasPrefix("/") || name.hasPrefix("\\") {
                throw updaterError("更新压缩包包含绝对路径条目，已拒绝解压")
            }
            let parts = name.split(separator: "/", omittingEmptySubsequences: true)
            if parts.contains("..") || parts.isEmpty {
                throw updaterError("更新压缩包包含路径穿越条目，已拒绝解压")
            }
            let top = String(parts[0])
            let isAllowedTopFile = allowedTopLevelRegularFiles.contains(top)
            if isAllowedTopFile {
                // AP08-R1: Legal files must be exact regular top-level files (never directories or symlinks)
                guard parts.count == 1 && !name.hasSuffix("/") else {
                    throw updaterError("更新压缩包顶层说明文件结构异常（\(name)），已拒绝解压")
                }
            } else {
                guard top == "XingYuIME.app" || top == "__MACOSX" else {
                    throw updaterError("更新压缩包包含预期外的顶层条目（\(top)），已拒绝解压")
                }
            }
            if top == "XingYuIME.app" {
                sawAppBundleEntry = true
            }

            // AP08-R3: Validate Unix file mode in Central Directory (block FIFO/char/block/socket & top-level symlinks)
            let hostOS = versionMadeBy >> 8
            if hostOS == 3 || hostOS == 19 {
                let fileType = (extAttr >> 16) & 0o170000
                if fileType != 0 {
                    let allowedType = (fileType == 0o100000 || fileType == 0o040000 || fileType == 0o120000)
                    guard allowedType else {
                        throw updaterError("更新压缩包包含非法的特殊文件类型，已拒绝解压")
                    }
                    if isAllowedTopFile && fileType != 0o100000 {
                        throw updaterError("更新压缩包顶层说明文件不是普通文件，已拒绝解压")
                    }
                }
            }

            var uncompSize = UInt64(rawUncomp)
            var compSize = UInt64(rawComp)
            var localHeaderOffset = UInt64(rawLocalOff)
            if rawUncomp == 0xFFFFFFFF || rawComp == 0xFFFFFFFF || rawLocalOff == 0xFFFFFFFF {
                let extraStart = cursor + 46 + nameLen
                let extraEnd = extraStart + extraLen
                var ep = extraStart
                var resolvedUncomp = (rawUncomp != 0xFFFFFFFF)
                var resolvedComp = (rawComp != 0xFFFFFFFF)
                var resolvedLocal = (rawLocalOff != 0xFFFFFFFF)
                while ep + 4 <= extraEnd {
                    let tag = readUInt16LE(cd, at: ep)
                    let sz = Int(readUInt16LE(cd, at: ep + 2))
                    ep += 4
                    guard ep + sz <= extraEnd else { break }
                    if tag == 0x0001 {
                        var zpos = ep
                        let zend = ep + sz
                        if rawUncomp == 0xFFFFFFFF {
                            guard zpos + 8 <= zend else { throw updaterError("更新压缩包 ZIP64 解压大小损坏") }
                            uncompSize = readUInt64LE(cd, at: zpos)
                            zpos += 8
                            resolvedUncomp = true
                        }
                        if rawComp == 0xFFFFFFFF {
                            guard zpos + 8 <= zend else { throw updaterError("更新压缩包 ZIP64 压缩大小损坏") }
                            compSize = readUInt64LE(cd, at: zpos)
                            zpos += 8
                            resolvedComp = true
                        }
                        if rawLocalOff == 0xFFFFFFFF {
                            guard zpos + 8 <= zend else { throw updaterError("更新压缩包 ZIP64 局部头偏移损坏") }
                            localHeaderOffset = readUInt64LE(cd, at: zpos)
                            zpos += 8
                            resolvedLocal = true
                        }
                        break
                    }
                    ep += sz
                }
                guard resolvedUncomp && resolvedComp && resolvedLocal else {
                    throw updaterError("更新压缩包缺少完整的 ZIP64 字段")
                }
            }

            // AP08-R3: Cross-check Local File Header signature, encryption bit, and exact filename against CD!
            guard fileSize >= 30 && localHeaderOffset <= fileSize - 30 else {
                throw updaterError("更新压缩包局部文件头偏移越界")
            }
            try fh.seek(toOffset: localHeaderOffset)
            let lfh = try fh.read(upToCount: 30) ?? Data()
            guard lfh.count == 30, readUInt32LE(lfh, at: 0) == 0x04034b50 else {
                throw updaterError("更新压缩包局部文件头签名无效")
            }
            let lfhFlags = readUInt16LE(lfh, at: 6)
            if (lfhFlags & 0x0001) != 0 {
                throw updaterError("更新压缩包局部文件头标记加密，已拒绝解压")
            }
            let lfhNameLen = Int(readUInt16LE(lfh, at: 26))
            guard lfhNameLen == nameLen,
                  fileSize >= 30 + UInt64(lfhNameLen),
                  localHeaderOffset <= fileSize - 30 - UInt64(lfhNameLen) else {
                throw updaterError("更新压缩包局部文件头文件名长度不匹配")
            }
            let lfhNameData = try fh.read(upToCount: lfhNameLen) ?? Data()
            guard lfhNameData == nameData else {
                throw updaterError("更新压缩包局部文件头与中央目录文件名不一致，已拒绝解压")
            }

            guard compSize <= UInt64(maxAssetBytes) && uncompSize <= UInt64(maxAssetBytes) else {
                throw updaterError("更新压缩包单文件解压体积超出安全上限 (150 MB)")
            }
            let (nextTotal, overflow) = totalUncompressed.addingReportingOverflow(uncompSize)
            guard !overflow && nextTotal <= maxUncompressedArchiveBytes else {
                throw updaterError("更新压缩包总解压体积超出安全上限 (250 MB)")
            }
            totalUncompressed = nextTotal
            parsedEntries += 1
            guard parsedEntries <= maxArchiveEntries else {
                throw updaterError("更新压缩包条目数超出安全上限")
            }
            cursor = nextCursor
        }

        guard UInt64(parsedEntries) == totalEntries && sawAppBundleEntry else {
            throw updaterError("更新压缩包未包含完整的 XingYuIME.app")
        }
    }

    /// AP08-R4: Verify extracted staging tree after `ditto -x -k`:
    /// - Only XingYuIME.app (directory), __MACOSX, or exact allowed regular top-level legal files exist
    /// - Propagate any enumerator traversal errors (never silently stop on error)
    /// - Enforce actual extracted file count, per-file size, total byte cap, regular/dir/symlink-only types,
    ///   and strict containment of every symlink inside the bundle root.
    private static func verifyExtractedStagingTree(extractDir: URL, extractedApp: URL) throws {
        let fm = FileManager.default
        let topEntries = try fm.contentsOfDirectory(
            at: extractDir,
            includingPropertiesForKeys: [.isDirectoryKey, .isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey],
            options: []
        )
        for item in topEntries {
            let name = item.lastPathComponent
            let rv = try item.resourceValues(forKeys: [.isDirectoryKey, .isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey])
            if name == "XingYuIME.app" {
                guard rv.isDirectory == true && rv.isSymbolicLink != true else {
                    throw updaterError("更新包内未找到合法的 XingYuIME.app")
                }
            } else if name == "__MACOSX" {
                guard rv.isSymbolicLink != true else {
                    throw updaterError("更新包包含非法的顶层符号链接")
                }
            } else if allowedTopLevelRegularFiles.contains(name) {
                let sz = Int64(rv.fileSize ?? 0)
                guard rv.isRegularFile == true && rv.isSymbolicLink != true && sz >= 0 && sz <= 2 * 1024 * 1024 else {
                    throw updaterError("更新包顶层说明文件 \(name) 校验失败")
                }
            } else {
                throw updaterError("解压后出现预期外的顶层文件（\(name)），已拒绝安装")
            }
        }

        let canonicalRoot = extractedApp.resolvingSymlinksInPath().standardizedFileURL.path
        let rootPrefix = canonicalRoot.hasSuffix("/") ? canonicalRoot : canonicalRoot + "/"
        var enumError: Error? = nil
        guard let enumerator = fm.enumerator(
            at: extractedApp,
            includingPropertiesForKeys: [.isSymbolicLinkKey, .isRegularFileKey, .isDirectoryKey, .fileSizeKey],
            options: [],
            errorHandler: { _, err in
                enumError = err
                return false
            }
        ) else {
            throw updaterError("无法遍历已解压的应用包目录")
        }
        var count = 0
        var totalBytes: UInt64 = 0
        for case let itemURL as URL in enumerator {
            count += 1
            if count > maxArchiveEntries {
                throw updaterError("解压后的应用包文件数量超出安全上限")
            }
            let rv = try itemURL.resourceValues(forKeys: [.isSymbolicLinkKey, .isRegularFileKey, .isDirectoryKey, .fileSizeKey])
            if rv.isSymbolicLink == true {
                let resolved = itemURL.resolvingSymlinksInPath().standardizedFileURL.path
                guard resolved == canonicalRoot || resolved.hasPrefix(rootPrefix) else {
                    throw updaterError("更新包包含指向应用目录外的符号链接，已拒绝安装")
                }
            } else if rv.isRegularFile == true {
                let sz = UInt64(max(0, rv.fileSize ?? 0))
                guard sz <= UInt64(maxAssetBytes) else {
                    throw updaterError("解压后的单文件体积超出安全上限 (150 MB)")
                }
                let (nextTotal, overflow) = totalBytes.addingReportingOverflow(sz)
                guard !overflow && nextTotal <= maxUncompressedArchiveBytes else {
                    throw updaterError("解压后的总文件体积超出安全上限 (250 MB)")
                }
                totalBytes = nextTotal
            } else if rv.isDirectory != true {
                throw updaterError("解压后的应用包包含非法特殊文件，已拒绝安装")
            }
        }
        if let err = enumError {
            throw updaterError("遍历已解压的应用包失败：\(err.localizedDescription)")
        }
    }

    private static func readBundleSemVer(at appURL: URL) -> (bundleId: String, versionStr: String, semver: SemVer)? {
        let plistURL = appURL.appendingPathComponent("Contents/Info.plist")
        guard let plistData = try? Data(contentsOf: plistURL),
              let plist = try? PropertyListSerialization.propertyList(from: plistData, format: nil) as? [String: Any],
              let bundleId = plist["CFBundleIdentifier"] as? String,
              let rawVer = plist["CFBundleShortVersionString"] as? String else {
            return nil
        }
        let cleaned = stripLeadingV(rawVer)
        guard let sv = SemVer(cleaned) else { return nil }
        return (bundleId, cleaned, sv)
    }

    /// MAC03: Non-destructive unique destination in ~/Downloads so existing user files are never deleted.
    private static func uniqueDownloadsDestination(in downloadsDir: URL, version: String) -> URL {
        let fm = FileManager.default
        let baseName = "XingYuIME-v\(version)"
        let primary = downloadsDir.appendingPathComponent("\(baseName).app", isDirectory: true)
        if !fm.fileExists(atPath: primary.path) {
            return primary
        }
        for idx in 2...99 {
            let candidate = downloadsDir.appendingPathComponent("\(baseName)-\(idx).app", isDirectory: true)
            if !fm.fileExists(atPath: candidate.path) {
                return candidate
            }
        }
        return downloadsDir.appendingPathComponent("\(baseName)-\(Int(Date().timeIntervalSince1970)).app", isDirectory: true)
    }

    static func performVerifiedInstall(
        info: MacUpdateInfo,
        onProgress: @escaping (MacDownloadProgress) -> Void,
        onStage: @escaping (String) -> Void
    ) async throws -> InstallOutcome {
        guard isAllowedGitHubReleaseUrl(info.assetUrl), let url = URL(string: info.assetUrl) else {
            throw updaterError("安装包下载地址不合法")
        }
        guard let expectedSha = validateSha256Hex(info.expectedSha256) else {
            throw updaterError("SHA-256 校验值格式无效")
        }

        let fm = FileManager.default
        let userInputMethodsDir = fm.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Input Methods", isDirectory: true)
        try fm.createDirectory(at: userInputMethodsDir, withIntermediateDirectories: true)

        // Same-volume private staging directory so FileManager.replaceItemAt is truly atomic
        let stageDir = try fm.url(
            for: .itemReplacementDirectory,
            in: .userDomainMask,
            appropriateFor: userInputMethodsDir,
            create: true
        )
        defer { try? fm.removeItem(at: stageDir) }

        let zipURL = stageDir.appendingPathComponent("update.zip")
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 30
        cfg.timeoutIntervalForResource = 300
        let dlDelegate = BoundedDownloadDelegate(destZipURL: zipURL, expectedSize: info.assetSize, onProgress: onProgress)
        let session = URLSession(configuration: cfg, delegate: dlDelegate, delegateQueue: nil)
        defer { session.invalidateAndCancel() }

        var req = URLRequest(url: url)
        req.setValue("XingYuIME/\(info.currentVersion) (macOS)", forHTTPHeaderField: "User-Agent")
        _ = try await dlDelegate.start(request: req, session: session)

        // 1. Verify SHA-256 over downloaded archive + AP08 pre-extraction ZIP inspection (on dedicated IO queue)
        try Task.checkCancellation()
        onStage("正在校验安装包 SHA-256 哈希与压缩包结构…")
        let actualSha = try await runOnIOQueue { flag in try sha256FileStreaming(zipURL, cancelFlag: flag) }
        guard actualSha == expectedSha else {
            throw updaterError("安装包 SHA-256 校验不匹配，已中止安装！\n期望：\(expectedSha.prefix(16))…\n实际：\(actualSha.prefix(16))…")
        }
        try await runOnIOQueue { _ in try validateZipArchiveBeforeExtract(zipURL) }

        // 2. Extract with ditto & verify Developer ID TN3127 signature + built-in macOS Gatekeeper notarization
        try Task.checkCancellation()
        onStage("正在解压并验证 Apple Developer ID 公证签名…")
        let extractDir = stageDir.appendingPathComponent("extracted", isDirectory: true)
        let extractedApp = extractDir.appendingPathComponent("XingYuIME.app", isDirectory: true)
        try await runOnIOQueue { _ in
            try fm.createDirectory(at: extractDir, withIntermediateDirectories: true)
        }
        let (dittoStatus, dittoOut) = try await runProcessAsync(
            "/usr/bin/ditto",
            arguments: ["-x", "-k", zipURL.path, extractDir.path],
            timeoutSeconds: 60
        )
        guard dittoStatus == 0 else {
            throw updaterError("解压更新包失败：\(dittoOut.trimmingCharacters(in: .whitespacesAndNewlines))")
        }

        try await runOnIOQueue { _ in
            let rv = try extractedApp.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
            guard rv.isDirectory == true, rv.isSymbolicLink != true else {
                throw updaterError("更新包内未找到合法的 XingYuIME.app")
            }
            try verifyExtractedStagingTree(extractDir: extractDir, extractedApp: extractedApp)

            // 3. MAC05: Exact SemVer match & strict upgrade check
            guard let extMeta = readBundleSemVer(at: extractedApp),
                  extMeta.bundleId == expectedBundleId,
                  let curSv = SemVer(info.currentVersion),
                  let wantSv = SemVer(info.latestVersion),
                  extMeta.semver == wantSv && extMeta.semver > curSv else {
                throw updaterError("更新包 Bundle 标识或版本号异常（期望严格匹配 v\(info.latestVersion)），已中止安装")
            }
        }

        // 4. AP01 + AP10-R1 + MAC02: Verify strict Apple TN3127 Developer ID chain (`-R=...`) and built-in
        //    Gatekeeper notarization (`spctl` strictly requiring `Notarized Developer ID` — zero Xcode CLT dependency!).
        let (verifyStatus, verifyOut) = try await runProcessAsync(
            "/usr/bin/codesign",
            arguments: ["--verify", "--deep", "--strict", "-R=\(developerIdRequirement)", extractedApp.path],
            timeoutSeconds: 25
        )
        guard verifyStatus == 0 else {
            throw updaterError("Apple Developer ID 签名链校验失败，已拒绝安装：\(verifyOut.trimmingCharacters(in: .whitespacesAndNewlines))")
        }
        let (infoStatus, infoOut) = try await runProcessAsync(
            "/usr/bin/codesign",
            arguments: ["-dv", extractedApp.path],
            timeoutSeconds: 15
        )
        guard infoStatus == 0 else {
            throw updaterError("无法读取签名身份信息，已拒绝安装")
        }
        let signLines = infoOut.components(separatedBy: .newlines).map { $0.trimmingCharacters(in: .whitespaces) }
        guard signLines.contains("Identifier=\(expectedBundleId)"),
              signLines.contains("TeamIdentifier=\(expectedTeamId)") else {
            throw updaterError("签名开发者团队标识不匹配（期望 \(expectedTeamId)），已拒绝安装")
        }
        let (spctlStatus, spctlOut) = try await runProcessAsync(
            "/usr/sbin/spctl",
            arguments: ["--assess", "--type", "exec", "-v", extractedApp.path],
            timeoutSeconds: 25
        )
        guard spctlStatus == 0,
              spctlOut.contains("accepted"),
              spctlOut.contains("Notarized Developer ID") else {
            throw updaterError("Apple 公证（Gatekeeper）校验未通过，已拒绝安装：\(spctlOut.trimmingCharacters(in: .whitespacesAndNewlines))")
        }

        // 5. Handle system-wide root-owned `/Library/Input Methods/XingYuIME.app` non-destructively (MAC03)
        try Task.checkCancellation()
        let runningPath = Bundle.main.bundleURL.standardizedFileURL.path
        if runningPath.hasPrefix("/Library/Input Methods/") {
            let dlDest = try await runOnIOQueue { flag -> URL in
                if flag.isCancelled { throw CancellationError() }
                let downloadsDir = fm.homeDirectoryForCurrentUser.appendingPathComponent("Downloads", isDirectory: true)
                try fm.createDirectory(at: downloadsDir, withIntermediateDirectories: true)
                let dest = uniqueDownloadsDestination(in: downloadsDir, version: info.latestVersion)
                if flag.isCancelled { throw CancellationError() }
                try fm.copyItem(at: extractedApp, to: dest)
                return dest
            }
            await MainActor.run {
                NSWorkspace.shared.activateFileViewerSelecting([dlDest])
            }
            return InstallOutcome(
                message: "✅ v\(info.latestVersion) 已通过 SHA-256、Developer ID 签名与 Apple 公证校验并保存至「下载」文件夹（\(dlDest.lastPathComponent)）；因当前安装于系统目录 /Library/Input Methods，请在访达中手动覆盖更新。",
                shouldRelaunch: false
            )
        }

        // 6. AP09 + AP10 + AP17-R2 + MAC04: Strictly verify existing target bundle identity & version before atomic
        //    replacement, re-check cancel flag right before mutating disk, and NEVER strip com.apple.quarantine.
        try Task.checkCancellation()
        onStage("正在原子替换本地输入法程序…")
        let destApp = userInputMethodsDir.appendingPathComponent("XingYuIME.app", isDirectory: true)
        let replaced = try await runOnIOQueue { flag -> Bool in
            if flag.isCancelled { throw CancellationError() }
            if fm.fileExists(atPath: destApp.path) {
                let destRv = try destApp.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
                guard destRv.isSymbolicLink != true, destRv.isDirectory == true else {
                    throw updaterError("目标路径 ~/Library/Input Methods/XingYuIME.app 不是合法的应用目录，已拒绝覆盖")
                }
                guard let diskMeta = readBundleSemVer(at: destApp),
                      diskMeta.bundleId == expectedBundleId else {
                    throw updaterError("目标路径 ~/Library/Input Methods/XingYuIME.app 非星语输入法应用或元数据异常，已拒绝覆盖")
                }
                guard let wantSv = SemVer(info.latestVersion) else {
                    throw updaterError("目标版本号格式无效")
                }
                if diskMeta.semver >= wantSv {
                    return false
                }
                if flag.isCancelled { throw CancellationError() }
                _ = try fm.replaceItemAt(destApp, withItemAt: extractedApp, backupItemName: nil, options: [.usingNewMetadataOnly])
            } else {
                if flag.isCancelled { throw CancellationError() }
                try fm.moveItem(at: extractedApp, to: destApp)
            }
            return true
        }

        if !replaced {
            return InstallOutcome(
                message: "✅ 磁盘上的星语输入法已是 v\(info.latestVersion) 或更新版本，无需覆盖；重新切换输入法即可生效。",
                shouldRelaunch: false
            )
        }

        return InstallOutcome(
            message: "✅ 已安全更新至 v\(info.latestVersion)（SHA-256、Apple Developer ID 签名与公证均已通过）。星语输入法进程即将退出，macOS 将在您下次输入或切换输入法时自动启动新版本。",
            shouldRelaunch: true
        )
    }
}
