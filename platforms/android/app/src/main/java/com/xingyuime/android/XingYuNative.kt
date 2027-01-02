package com.xingyuime.android

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.os.Build
import android.os.SystemClock
import androidx.core.content.ContextCompat
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.net.URI
import java.net.URL
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import javax.net.ssl.HttpsURLConnection

object XingYuNative {
    @JvmStatic external fun open(dataDir: String): Long
    @JvmStatic external fun warmupStaticModels()
    @JvmStatic external fun close(handle: Long)
    @JvmStatic external fun processKey(handle: Long, keycode: Int, mask: Int, sensitive: Boolean): String
    @JvmStatic external fun selectCandidate(handle: Long, index: Int, expectedRev: Long): String
    @JvmStatic external fun shiftTap(handle: Long): String
    @JvmStatic external fun toggleMode(handle: Long, cmd: Int): String
    @JvmStatic external fun focusApp(handle: Long, pkgName: String): String
    @JvmStatic external fun clearComposition(handle: Long): Int
    @JvmStatic external fun getSnapshotJson(handle: Long): String
    @JvmStatic external fun candidateAction(
        handle: Long,
        action: String,
        schemaId: String,
        code: String,
        word: String,
        fromPos: Int,
        neighbor: String,
    ): String
    @JvmStatic external fun getSettingsJson(handle: Long): String
    @JvmStatic external fun getResolvedSkinJson(handle: Long): String
    @JvmStatic external fun getResolvedSkinForModeJson(handle: Long, systemIsDark: Boolean): String
    @JvmStatic external fun dropExtraDicts(handle: Long): Int
    @JvmStatic external fun getBuiltinSkinsJson(): String
    @JvmStatic external fun getSessionJson(handle: Long): String
    @JvmStatic external fun updateSettingsJson(handle: Long, json: String): Int
    @JvmStatic external fun reloadSettings(handle: Long): Int
    @JvmStatic external fun getActivePrefsJson(handle: Long): String
    @JvmStatic external fun triggerAi(handle: Long, context: String): String
    @JvmStatic external fun aiHealth(handle: Long): String
    @JvmStatic external fun syncNow(handle: Long): String
    @JvmStatic external fun authRegister(
        handle: Long,
        serverUrl: String,
        username: String,
        email: String,
        password: String,
        deviceName: String,
    ): String
    @JvmStatic external fun authLogin(
        handle: Long,
        serverUrl: String,
        identifier: String,
        password: String,
        deviceName: String,
    ): String
    @JvmStatic external fun authLogout(handle: Long): Int
    @JvmStatic external fun setEphemeralMode(handle: Long, enabled: Boolean): Int
    @JvmStatic external fun setMobileEnComposing(handle: Long, enabled: Boolean): Int
    @JvmStatic external fun jaInputKana(handle: Long, kana: String): String
    @JvmStatic external fun jaToggleDakuten(handle: Long): String
    @JvmStatic external fun enUndoAutocorrect(handle: Long): String
    @JvmStatic external fun deleteAccount(handle: Long): String
    @JvmStatic external fun deleteAccountFor(
        handle: Long,
        expectedUserId: String,
        expectedServerUrl: String,
    ): String
    @JvmStatic external fun flushUserFreq(handle: Long): Int
    @JvmStatic external fun listExtraDictsJson(handle: Long): String
    @JvmStatic external fun installExtraDict(handle: Long, dictId: String): String
    @JvmStatic external fun removeExtraDict(handle: Long, dictId: String): String
    @JvmStatic external fun importCustomDict(handle: Long, displayName: String, filePath: String): String
    @JvmStatic external fun exportPersonalBackupJson(handle: Long): String
    @JvmStatic external fun importPersonalBackupJson(handle: Long, json: String, replaceSettings: Boolean): String
    @JvmStatic external fun getSelfEvolutionStatsJson(handle: Long): String
    @JvmStatic external fun forgetLearnedWord(handle: Long, word: String): String
    @JvmStatic external fun clearLearnedData(handle: Long): String
    @JvmStatic external fun getNextKeyWeights(handle: Long): FloatArray
    @JvmStatic external fun e2eeSyncNow(handle: Long): String
    @JvmStatic external fun e2eeSyncPrepare(handle: Long): String
    @JvmStatic external fun e2eeSyncPrepareChecked(handle: Long, expectedManualRev: Long): String
    @JvmStatic external fun e2eeSyncExecute(token: Long): String
    @JvmStatic external fun e2eeSyncCommit(handle: Long, token: Long): String
    @JvmStatic external fun e2eeSyncAbort(token: Long)
    @JvmStatic external fun testE2eeWebdav(handle: Long): String
    @JvmStatic external fun testE2eeWebdavChecked(handle: Long, expectedManualRev: Long): String
    @JvmStatic external fun bumpE2eeAuthRev(): Long
    @JvmStatic external fun currentE2eeAuthRev(): Long
    @JvmStatic external fun voiceStatusJson(handle: Long): String
    @JvmStatic external fun voiceDeployModelJson(handle: Long, modelId: String, downloadSource: String): String
    @JvmStatic external fun voiceCancelDownload(taskId: Long): Int
    @JvmStatic external fun voiceDeleteModelJson(handle: Long, modelId: String): String
    @JvmStatic external fun voiceSetVariantOverrideJson(variant: String): String
    @JvmStatic external fun voiceTranscribePcm16Json(
        handle: Long,
        pcm16: ShortArray,
        sampleRate: Int,
        track: String,
        activeLangHint: String,
        isTraditional: Boolean,
    ): String
    @JvmStatic external fun voiceFinalizeTranscriptJson(
        handle: Long,
        rawText: String,
        apiLang: String,
        pcm16: ShortArray,
        track: String,
        activeLangHint: String,
        isTraditional: Boolean,
    ): String
    @JvmStatic external fun autoUpdateStatusJson(handle: Long): String
    @JvmStatic external fun recordAppUpdateChecked(handle: Long): Int
    @JvmStatic external fun updateInstalledExtraDictsJson(handle: Long, onlyIdsCsv: String): String
    @JvmStatic external fun updateInstalledModelsJson(handle: Long): String
    @JvmStatic external fun cleanupLegacyMobileAiModelsJson(handle: Long): String
}

data class AndroidUpdateInfo(
    val currentVersion: String,
    val latestVersion: String,
    val hasUpdate: Boolean,
    val apkName: String,
    val apkUrl: String,
    val apkSize: Long,
    val expectedSha256: String,
)

data class CandidateItem(
    val text: String,
    val comment: String,
    val kind: String,
    val isPinned: Boolean,
)

data class CompositionSnapshot(
    val schemaId: String,
    val modeBadge: String,
    val isComposing: Boolean,
    val isAsciiMode: Boolean,
    val isAsciiPunct: Boolean,
    val isFullShape: Boolean = false,
    val isTraditional: Boolean,
    val isJaMode: Boolean,
    val isEnComposing: Boolean = false,
    val enAutocorrectArmed: Boolean = false,
    val jaClauses: List<String> = emptyList(),
    val jaActiveClause: Int = -1,
    val chaifenActive: Boolean = false,
    val isRawPassthrough: Boolean = false,
    val preedit: String,
    val rawInput: String,
    val selectedPrefix: String = "",
    val pageSize: Int,
    val pageNo: Int,
    val isLastPage: Boolean,
    val highlightedIndex: Int,
    val candidates: List<CandidateItem>,
    val aiLoading: Boolean,
    val aiStatus: String,
    val candidateNativeRanks: List<Int> = emptyList(),
    val candidatePrevWords: List<String?> = emptyList(),
    val candidateNextWords: List<String?> = emptyList(),
    val t9Syllables: List<String> = emptyList(),
    val nextWordPredictions: List<String> = emptyList(),
)

data class KeyResult(
    val handled: Boolean,
    val commit: String?,
    val revision: Long,
    val snapshot: CompositionSnapshot?,
)

data class EnUndoResult(
    val ok: Boolean,
    val deleteChars: Int,
    val restored: String,
    val revision: Long,
    val snapshot: CompositionSnapshot?,
)

data class ResolvedSkin(
    val id: String,
    val name: String,
    val panelBg: Int,
    val panelBorder: Int,
    val dividerColor: Int,
    val preeditText: Int,
    val textColor: Int,
    val labelColor: Int,
    val commentColor: Int,
    val hiliteBg: Int,
    val hiliteBorder: Int,
    val hiliteText: Int,
    val hiliteLabel: Int,
    val accentColor: Int,
    val cornerRadius: Float,
    val isDark: Boolean,
)

data class SkinPresetItem(
    val id: String,
    val name: String,
    val tagline: String,
    val category: String,
    val panelBg: Int,
    val hiliteBg: Int,
    val hiliteText: Int,
    val textColor: Int,
    val accentColor: Int,
    val panelBorder: Int,
    val cornerRadius: Int,
)

object XingYuCoreHolder {
    const val ACTION_SETTINGS_UPDATED = "com.xingyuime.android.SETTINGS_UPDATED"
    const val EXTRA_IN_PROCESS = "in_process"

    // AND01/AND02/AND03/B05: Process-wide executors & concurrency guards surviving Activity recreation.
    val scheduledUpdateExecutor: java.util.concurrent.ExecutorService =
        java.util.concurrent.Executors.newSingleThreadExecutor()
    val appUpdateExecutor: java.util.concurrent.ExecutorService =
        java.util.concurrent.Executors.newSingleThreadExecutor()
    val scheduledAutoUpdateRunning = AtomicBoolean(false)
    val dictBatchBusy = AtomicBoolean(false)
    // AND03: Process-level listener registry so MainActivity opened mid-batch (or recreated) ALWAYS receives
    // dictBatchBusy completion events even when the batch was triggered by XingYuImeService without an Activity callback!
    private val dictBatchListeners = java.util.concurrent.CopyOnWriteArraySet<(JSONArray?) -> Unit>()

    fun addDictBatchListener(listener: (JSONArray?) -> Unit) {
        dictBatchListeners.add(listener)
    }

    fun removeDictBatchListener(listener: (JSONArray?) -> Unit) {
        dictBatchListeners.remove(listener)
    }

    fun notifyDictBatchStateChanged(refreshed: JSONArray? = null) {
        for (listener in dictBatchListeners) {
            runCatching { listener.invoke(refreshed) }
        }
    }
    private val lastImeAutoUpdateElapsedMs = AtomicLong(0L)
    @Volatile
    var pendingAppUpdate: AndroidUpdateInfo? = null
    // R2-05: Process-wide atomic app-update lock & generation surviving Activity recreation/rotation.
    val appUpdateBusy = AtomicBoolean(false)
    private val appUpdateGen = AtomicLong(0L)

    fun tryBeginAppUpdate(): Long? {
        if (!appUpdateBusy.compareAndSet(false, true)) return null
        return appUpdateGen.incrementAndGet()
    }

    fun endAppUpdate(token: Long) {
        if (appUpdateGen.get() == token) {
            appUpdateBusy.set(false)
        }
    }

    private const val PREFS_AUTO_UPDATE = "xingyu_autoupdate_cache"
    private const val KEY_PENDING_UPDATE_JSON = "pending_update_json"
    private const val KEY_LAST_NOTIFIED_VER = "last_notified_ver"
    private const val UPDATE_NOTIF_CHANNEL_ID = "xingyu_updates"
    private const val UPDATE_NOTIF_ID = 10410
    private val allowedDownloadHosts = setOf(
        "github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
    )

    data class SemVer(val major: Int, val minor: Int, val patch: Int, val pre: String?) : Comparable<SemVer> {
        override fun compareTo(other: SemVer): Int {
            if (major != other.major) return major.compareTo(other.major)
            if (minor != other.minor) return minor.compareTo(other.minor)
            if (patch != other.patch) return patch.compareTo(other.patch)
            if (pre == null && other.pre == null) return 0
            if (pre == null) return 1
            if (other.pre == null) return -1
            val a = pre.split('.')
            val b = other.pre.split('.')
            val len = maxOf(a.size, b.size)
            for (i in 0 until len) {
                if (i >= a.size) return -1
                if (i >= b.size) return 1
                val aNum = a[i].isNotEmpty() && a[i].all { it.isDigit() }
                val bNum = b[i].isNotEmpty() && b[i].all { it.isDigit() }
                val cmp = when {
                    aNum && bNum -> if (a[i].length != b[i].length) a[i].length.compareTo(b[i].length) else a[i].compareTo(b[i])
                    aNum -> -1
                    bNum -> 1
                    else -> a[i].compareTo(b[i])
                }
                if (cmp != 0) return cmp
            }
            return 0
        }
    }

    fun parseSemVer(raw: String): SemVer? {
        val trimmed = raw.trim().trimStart('v', 'V')
        val dash = trimmed.indexOf('-')
        val core: String
        val pre: String?
        if (dash >= 0) {
            core = trimmed.substring(0, dash)
            pre = trimmed.substring(dash + 1)
            val segs = pre.split('.')
            if (pre.isEmpty() || segs.any { s ->
                    s.isEmpty() || !s.all { it.isLetterOrDigit() || it == '-' } ||
                        (s.length > 1 && s[0] == '0' && s.all { it.isDigit() })
                }
            ) return null
        } else {
            core = trimmed
            pre = null
        }
        val parts = core.split('.')
        if (parts.size != 3) return null
        val major = parts[0].toIntOrNull() ?: return null
        val minor = parts[1].toIntOrNull() ?: return null
        val patch = parts[2].toIntOrNull() ?: return null
        return SemVer(major, minor, patch, pre)
    }

    fun isNewerSemVer(current: String, latest: String): Boolean {
        val c = parseSemVer(current) ?: return false
        val l = parseSemVer(latest) ?: return false
        return l > c
    }

    fun computeAppVersion(context: Context): String {
        return runCatching {
            context.applicationContext.packageManager.getPackageInfo(context.packageName, 0).versionName
        }.getOrNull()?.trim()?.trimStart('v', 'V').takeIf { !it.isNullOrEmpty() } ?: "1.4.6"
    }

    fun validateReleaseDownloadUrl(raw: String) {
        val u = URI(raw)
        require(u.scheme == "https") { "仅支持 HTTPS 安全下载" }
        require(u.host == "github.com" && (u.port == -1 || u.port == 443)) { "下载地址不在官方发布域名内" }
        require(u.userInfo == null) { "下载地址格式无效" }
        val p = u.path ?: ""
        require(p.startsWith("/swy2018/XingYuIME/releases/download/") && !p.contains("..")) {
            "下载地址不在官方发布目录内"
        }
    }

    fun openVerifiedHttps(
        context: Context,
        rawUrl: String,
        allowReleaseRedirects: Boolean,
        readTimeoutMs: Int,
    ): HttpsURLConnection {
        var cur = URI(rawUrl)
        val ver = computeAppVersion(context)
        for (hop in 0..5) {
            require(cur.scheme == "https") { "仅支持 HTTPS 安全连接" }
            require(cur.port == -1 || cur.port == 443) { "不支持非标准端口" }
            require(cur.userInfo == null) { "连接地址无效" }
            val host = cur.host ?: throw IllegalArgumentException("无效主机名")
            if (hop == 0 && !allowReleaseRedirects) {
                require(host == "api.github.com") { "更新接口主机不在白名单内" }
            } else {
                require(host in allowedDownloadHosts) { "拒绝跳转至未授权域名" }
            }
            val conn = (URL(cur.toString()).openConnection() as HttpsURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = 12_000
                readTimeout = readTimeoutMs
                setRequestProperty("User-Agent", "XingYuIME-Android/$ver")
                if (!allowReleaseRedirects) {
                    setRequestProperty("Accept", "application/vnd.github+json")
                }
            }
            val code = conn.responseCode
            if (code in 301..303 || code == 307 || code == 308) {
                val loc = conn.getHeaderField("Location")
                conn.disconnect()
                require(allowReleaseRedirects && !loc.isNullOrBlank()) { "拒绝未授权重定向" }
                cur = cur.resolve(loc)
                continue
            }
            return conn
        }
        throw IllegalStateException("下载重定向次数过多")
    }

    private fun readBoundedUtf8(conn: HttpsURLConnection, maxBytes: Int): String {
        val code = conn.responseCode
        require(code in 200..299) { "服务器返回 HTTP $code" }
        conn.inputStream.use { ins ->
            val out = ByteArrayOutputStream()
            val buf = ByteArray(8192)
            var total = 0
            while (true) {
                val n = ins.read(buf)
                if (n <= 0) break
                total += n
                require(total <= maxBytes) { "响应内容超出安全上限" }
                out.write(buf, 0, n)
            }
            return out.toString(Charsets.UTF_8.name())
        }
    }

    private fun parseSha256ForAsset(text: String, filename: String): String? {
        for (line in text.lineSequence()) {
            val trimmed = line.trim()
            if (trimmed.isEmpty() || trimmed.startsWith('#')) continue
            val wsIdx = trimmed.indexOfFirst { it.isWhitespace() }
            if (wsIdx <= 0) continue
            val hash = trimmed.substring(0, wsIdx).trim().lowercase()
            val file = trimmed.substring(wsIdx).trim().removePrefix("*")
            if (file == filename && hash.length == 64 && hash.all { it in '0'..'9' || it in 'a'..'f' }) {
                return hash
            }
        }
        return null
    }

    fun fetchAndroidUpdate(context: Context): AndroidUpdateInfo {
        val appCtx = context.applicationContext
        val currentVer = computeAppVersion(appCtx)
        val apiConn = openVerifiedHttps(
            appCtx,
            "https://api.github.com/repos/swy2018/XingYuIME/releases/latest",
            allowReleaseRedirects = false,
            readTimeoutMs = 12_000,
        )
        val body = try {
            readBoundedUtf8(apiConn, 256 * 1024)
        } finally {
            apiConn.disconnect()
        }
        val rel = JSONObject(body)
        val latestVer = rel.optString("tag_name").trim().trimStart('v', 'V')
        require(parseSemVer(latestVer) != null) { "无法识别版本号：$latestVer" }
        val hasNewer = isNewerSemVer(currentVer, latestVer)
        val expectedApk = "XingYuIME-$latestVer-Android-arm64.apk"
        val assets = rel.optJSONArray("assets") ?: JSONArray()

        var apkUrl = ""
        var apkSize = 0L
        var sidecarUrl = ""
        var sumsUrl = ""
        for (i in 0 until assets.length()) {
            val a = assets.optJSONObject(i) ?: continue
            when (a.optString("name")) {
                expectedApk -> {
                    apkUrl = a.optString("browser_download_url")
                    apkSize = a.optLong("size", 0L)
                }
                "$expectedApk.sha256" -> sidecarUrl = a.optString("browser_download_url")
                "SHA256SUMS.txt" -> sumsUrl = a.optString("browser_download_url")
            }
        }

        if (!hasNewer) {
            return AndroidUpdateInfo(currentVer, latestVer, false, expectedApk, "", 0L, "")
        }
        require(apkUrl.isNotEmpty()) {
            "新版本 v$latestVer 暂未提供 Android 安装包，请稍后重试"
        }

        validateReleaseDownloadUrl(apkUrl)
        var expectedSha = ""
        for (sumUrl in listOf(sidecarUrl, sumsUrl)) {
            if (sumUrl.isEmpty() || expectedSha.isNotEmpty()) continue
            runCatching {
                validateReleaseDownloadUrl(sumUrl)
                val c = openVerifiedHttps(appCtx, sumUrl, allowReleaseRedirects = true, readTimeoutMs = 15_000)
                val txt = try { readBoundedUtf8(c, 64 * 1024) } finally { c.disconnect() }
                parseSha256ForAsset(txt, expectedApk)?.let { expectedSha = it }
            }
        }
        require(expectedSha.length == 64) { "新版本缺少完整性校验信息，已取消更新" }

        return AndroidUpdateInfo(currentVer, latestVer, true, expectedApk, apkUrl, apkSize, expectedSha)
    }

    fun persistPendingAppUpdate(context: Context, info: AndroidUpdateInfo) {
        pendingAppUpdate = info
        runCatching {
            val obj = JSONObject().apply {
                put("latest_version", info.latestVersion)
                put("apk_name", info.apkName)
                put("apk_url", info.apkUrl)
                put("apk_size", info.apkSize)
                put("expected_sha256", info.expectedSha256)
            }
            context.applicationContext.getSharedPreferences(PREFS_AUTO_UPDATE, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_PENDING_UPDATE_JSON, obj.toString())
                .apply()
        }
    }

    fun clearPendingAppUpdate(context: Context) {
        pendingAppUpdate = null
        runCatching {
            context.applicationContext.getSharedPreferences(PREFS_AUTO_UPDATE, Context.MODE_PRIVATE)
                .edit()
                .remove(KEY_PENDING_UPDATE_JSON)
                .apply()
        }
    }

    fun loadValidPendingAppUpdate(context: Context): AndroidUpdateInfo? {
        val appCtx = context.applicationContext
        val curVer = computeAppVersion(appCtx)
        val mem = pendingAppUpdate
        if (mem != null) {
            if (isNewerSemVer(curVer, mem.latestVersion) && mem.expectedSha256.length == 64 &&
                runCatching { validateReleaseDownloadUrl(mem.apkUrl) }.isSuccess
            ) {
                return mem.copy(currentVersion = curVer, hasUpdate = true)
            }
            clearPendingAppUpdate(appCtx)
            return null
        }
        val raw = runCatching {
            appCtx.getSharedPreferences(PREFS_AUTO_UPDATE, Context.MODE_PRIVATE)
                .getString(KEY_PENDING_UPDATE_JSON, null)
        }.getOrNull() ?: return null
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return null
        val latestVer = obj.optString("latest_version").trim()
        val apkName = obj.optString("apk_name").trim()
        val apkUrl = obj.optString("apk_url").trim()
        val apkSize = obj.optLong("apk_size", 0L)
        val sha = obj.optString("expected_sha256").trim().lowercase()
        val valid = latestVer.isNotEmpty() &&
            isNewerSemVer(curVer, latestVer) &&
            apkName == "XingYuIME-$latestVer-Android-arm64.apk" &&
            sha.length == 64 && sha.all { it in '0'..'9' || it in 'a'..'f' } &&
            runCatching { validateReleaseDownloadUrl(apkUrl) }.isSuccess
        if (!valid) {
            clearPendingAppUpdate(appCtx)
            return null
        }
        val restored = AndroidUpdateInfo(curVer, latestVer, true, apkName, apkUrl, apkSize, sha)
        pendingAppUpdate = restored
        return restored
    }

    private fun postUpdateNotificationIfAllowed(context: Context, info: AndroidUpdateInfo) {
        runCatching {
            val appCtx = context.applicationContext
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                ContextCompat.checkSelfPermission(appCtx, Manifest.permission.POST_NOTIFICATIONS) !=
                PackageManager.PERMISSION_GRANTED
            ) {
                return
            }
            val nm = appCtx.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
            if (!nm.areNotificationsEnabled()) return
            val prefs = appCtx.getSharedPreferences(PREFS_AUTO_UPDATE, Context.MODE_PRIVATE)
            if (prefs.getString(KEY_LAST_NOTIFIED_VER, "") == info.latestVersion) return

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val ch = NotificationChannel(
                    UPDATE_NOTIF_CHANNEL_ID,
                    "软件更新提醒",
                    NotificationManager.IMPORTANCE_LOW,
                ).apply {
                    description = "发现星语输入法新版本时的静默提醒"
                }
                nm.createNotificationChannel(ch)
            }
            val openIntent = Intent(appCtx, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            }
            val piFlags = PendingIntent.FLAG_UPDATE_CURRENT or
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) PendingIntent.FLAG_IMMUTABLE else 0
            val pi = PendingIntent.getActivity(appCtx, UPDATE_NOTIF_ID, openIntent, piFlags)
            val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                Notification.Builder(appCtx, UPDATE_NOTIF_CHANNEL_ID)
            } else {
                @Suppress("DEPRECATION")
                Notification.Builder(appCtx)
            }
            val notif = builder
                .setSmallIcon(R.drawable.ic_launcher_fg)
                .setContentTitle("星语输入法有新版本 v${info.latestVersion}")
                .setContentText("点按打开设置并下载更新")
                .setContentIntent(pi)
                .setAutoCancel(true)
                .build()
            nm.notify(UPDATE_NOTIF_ID, notif)
            prefs.edit().putString(KEY_LAST_NOTIFIED_VER, info.latestVersion).apply()
        }
    }

    /**
     * AND01 / AND02 / AND03 / B05: Process-wide scheduled auto-update runner shared by MainActivity and XingYuImeService.
     * - Acquires `scheduledAutoUpdateRunning` safely via CAS + try/catch on submit + try/finally inside runnable.
     * - Runs daily extra-dict updates INDEPENDENTLY of APK update check (never early-returns when an APK update is found/fails).
     * - Coordinates with manual/batch dict operations via atomic `dictBatchBusy`.
     */
    fun runScheduledAutoUpdates(
        context: Context,
        handle: Long,
        postSystemNotification: Boolean,
        onAppUpdateFound: ((AndroidUpdateInfo) -> Unit)? = null,
        onDictsUpdated: ((JSONArray?) -> Unit)? = null,
    ) {
        if (handle == 0L || !nativeAvailable) return
        if (!scheduledAutoUpdateRunning.compareAndSet(false, true)) return
        val appCtx = context.applicationContext
        try {
            scheduledUpdateExecutor.execute {
                try {
                    val statusObj = runCatching { JSONObject(XingYuNative.autoUpdateStatusJson(handle)) }.getOrNull()
                        ?: return@execute
                    val appSupported = statusObj.optBoolean("app_supported", true)
                    val autoApp = statusObj.optBoolean("auto_update_app", true)
                    val appDue = statusObj.optBoolean("app_due", false)
                    val autoDicts = statusObj.optBoolean("auto_update_dicts", true)
                    val dictsDue = statusObj.optBoolean("dicts_due", false)

                    if (appSupported && autoApp && appDue && !appUpdateBusy.get()) {
                        val fetched = runCatching { fetchAndroidUpdate(appCtx) }.getOrNull()
                        if (fetched != null) {
                            runCatching { XingYuNative.recordAppUpdateChecked(handle) }
                            // R3-06: Re-check live auto_update_app after network fetch so disabling mid-fetch never resurrects pending update/notification!
                            val stillAutoApp = runCatching {
                                JSONObject(XingYuNative.autoUpdateStatusJson(handle)).optBoolean("auto_update_app", true)
                            }.getOrDefault(true)
                            if (fetched.hasUpdate && stillAutoApp) {
                                persistPendingAppUpdate(appCtx, fetched)
                                if (onAppUpdateFound != null) {
                                    onAppUpdateFound(fetched)
                                } else if (postSystemNotification) {
                                    postUpdateNotificationIfAllowed(appCtx, fetched)
                                }
                            } else {
                                clearPendingAppUpdate(appCtx)
                            }
                        }
                    }

                    // AND02 + AND03: Run daily extra-dict check independently of APK update status/prompt,
                    // and ALWAYS notify process-wide listeners + onDictsUpdated in finally AFTER clearing dictBatchBusy
                    // so DictTab buttons never stay stuck even when triggered from IME or across Activity recreation!
                    if (autoDicts && dictsDue && dictBatchBusy.compareAndSet(false, true)) {
                        notifyDictBatchStateChanged(null)
                        var refreshed: JSONArray? = null
                        try {
                            val dRes = runCatching {
                                JSONObject(XingYuNative.updateInstalledExtraDictsJson(handle, ""))
                            }.getOrNull()
                            val updated = dRes?.optJSONObject("report")?.optInt("updated", 0) ?: 0
                            if (updated > 0) {
                                notifySettingsUpdated(appCtx, inProcess = true)
                                refreshed = runCatching { JSONArray(XingYuNative.listExtraDictsJson(handle)) }.getOrNull()
                            }
                        } finally {
                            dictBatchBusy.set(false)
                            notifyDictBatchStateChanged(refreshed)
                            runCatching { onDictsUpdated?.invoke(refreshed) }
                        }
                    }

                    // VA01: Re-read live auto_update_models after dict sweep and verify/repair downloaded Track A
                    // base voice models on Android (serialized with manual voice download/delete via voiceDeployLock).
                    val liveStatus = runCatching { JSONObject(XingYuNative.autoUpdateStatusJson(handle)) }.getOrNull()
                    val autoModels = liveStatus?.optBoolean("auto_update_models", true) == true
                    val modelsDue = liveStatus?.optBoolean("models_due", false) == true
                    if (autoModels && modelsDue) {
                        val acquired = synchronized(voiceDeployLock) {
                            if (voiceModelBusy) {
                                false
                            } else {
                                voiceModelBusy = true
                                voiceDownloading = false
                                true
                            }
                        }
                        if (acquired) {
                            var modelCheckOk = false
                            var modelCheckSummary = ""
                            try {
                                val mRes = runCatching {
                                    JSONObject(XingYuNative.updateInstalledModelsJson(handle))
                                }.getOrNull()
                                val report = mRes?.optJSONObject("report")
                                val failedCnt = report?.optInt("failed", 0) ?: 0
                                val updatedCnt = report?.optInt("updated", 0) ?: 0
                                modelCheckOk = mRes?.optBoolean("ok", false) == true && failedCnt == 0
                                modelCheckSummary = report?.optString("summary")?.takeIf { it.isNotBlank() }
                                    ?: mRes?.optString("error")?.takeIf { it.isNotBlank() }
                                    ?: if (modelCheckOk) "已下载语音模型校验完成" else "语音模型校验失败"
                                if (updatedCnt > 0) {
                                    AndroidVoiceEngine.withModelLifecycleLock {
                                        AndroidVoiceEngine.unloadCachedRecognizerLocked()
                                    }
                                    notifySettingsUpdated(appCtx, inProcess = true)
                                }
                            } finally {
                                val finalMsg = synchronized(voiceDeployLock) {
                                    voiceModelBusy = false
                                    if (modelCheckSummary.isNotBlank()) {
                                        voiceOpMessage = modelCheckSummary
                                    }
                                    voiceOpMessage
                                }
                                emitVoiceUi(
                                    VoiceDeployUiEvent(
                                        busy = false,
                                        downloading = false,
                                        message = finalMsg,
                                        pct = 0,
                                        indeterminate = false,
                                        finishedOk = modelCheckOk,
                                    )
                                )
                            }
                        }
                    }
                } finally {
                    scheduledAutoUpdateRunning.set(false)
                }
            }
        } catch (_: Throwable) {
            scheduledAutoUpdateRunning.set(false)
        }
    }

    /**
     * B05: Lightweight 30-minute rate-limited trigger from `XingYuImeService.onStartInputView` so
     * keyboard-only users still receive daily extra-dict updates and APK update notifications/prompts.
     */
    fun maybeTriggerImeScheduledAutoUpdates(context: Context, handle: Long) {
        if (handle == 0L || !nativeAvailable) return
        val now = SystemClock.elapsedRealtime()
        val prev = lastImeAutoUpdateElapsedMs.get()
        if (prev != 0L && (now - prev) < 30L * 60L * 1000L) return
        if (!lastImeAutoUpdateElapsedMs.compareAndSet(prev, now)) return
        runScheduledAutoUpdates(
            context = context.applicationContext,
            handle = handle,
            postSystemNotification = true,
        )
    }

    // AND05/AND06/AND07: Process-wide serial core I/O queue that outlives Activity destruction so
    // queued settings writes, notifications, and sync/auth mutations always run in strict FIFO order.
    val coreIo: java.util.concurrent.ExecutorService = java.util.concurrent.Executors.newSingleThreadExecutor()
    // R7-10: Hoist process-wide coreIo commit sequence & E2EE in-flight/result state so screen rotation
    // during an active E2EE sync or WebDAV check keeps controls locked and delivers the committed snapshot!
    val coreIoCommitSeq = java.util.concurrent.atomic.AtomicLong(0L)
    val e2eeBusy = java.util.concurrent.atomic.AtomicBoolean(false)
    @Volatile
    var e2eeLiveStatusText: String? = null

    data class E2eeCompletionEvent(
        val seq: Long,
        val isSync: Boolean,
        val ok: Boolean,
        val committed: Boolean,
        val message: String,
        val accountKey: String?,
        val refreshedSettings: JSONObject?,
    )

    private val e2eeStateLock = Any()
    @Volatile
    var latestE2eeEvent: E2eeCompletionEvent? = null
    @Volatile
    private var activeE2eeListener: ((Boolean, String?, E2eeCompletionEvent?) -> Unit)? = null

    fun setE2eeListener(listener: (Boolean, String?, E2eeCompletionEvent?) -> Unit) {
        synchronized(e2eeStateLock) {
            activeE2eeListener = listener
        }
    }

    fun clearE2eeListener(listener: ((Boolean, String?, E2eeCompletionEvent?) -> Unit)?) {
        if (listener == null) return
        synchronized(e2eeStateLock) {
            if (activeE2eeListener === listener) {
                activeE2eeListener = null
            }
        }
    }

    fun updateE2eeProgress(busy: Boolean, status: String?, event: E2eeCompletionEvent? = null) {
        val cb = synchronized(e2eeStateLock) {
            e2eeBusy.set(busy)
            if (status != null) {
                e2eeLiveStatusText = status
            } else if (event != null && event.ok && event.isSync) {
                e2eeLiveStatusText = null
            }
            if (event != null) {
                latestE2eeEvent = event
            }
            activeE2eeListener
        }
        cb?.invoke(busy, e2eeLiveStatusText, event)
    }
    // AND17 + AND20: Track failed consent persistence per-field so an unrelated save never clears another failed consent toggle!
    val failedConsentFields: MutableSet<String> = java.util.Collections.synchronizedSet(mutableSetOf())
    // AND32 + AND13b: Immediately block IME AI triggers & queued health probes when user toggles ai.enabled OFF;
    // monotonic revoke generation prevents an older queued enable write from clearing a newer revocation!
    private val aiRevokeLock = Any()
    @Volatile
    private var aiRevokeGen: Long = 0L
    @Volatile
    var aiRevokedPending: Boolean = false

    fun currentAiRevokeGen(): Long = synchronized(aiRevokeLock) { aiRevokeGen }

    fun markAiRevoked(): Long = synchronized(aiRevokeLock) {
        aiRevokedPending = true
        aiRevokeGen += 1L
        aiRevokeGen
    }

    fun clearAiRevokedIfGenMatches(expectedGen: Long) = synchronized(aiRevokeLock) {
        if (aiRevokeGen == expectedGen) {
            aiRevokedPending = false
        }
    }

    // R304: Mirror fail-closed revocation guard for remote Voice ASR (ai_custom_api / LAN relay) so disabling
    // Track B, switching to a local model, or changing API URL IMMEDIATELY blocks remote uploads while save queues!
    private val voiceRemoteRevokeLock = Any()
    @Volatile
    private var voiceRemoteRevokeGen: Long = 0L
    @Volatile
    var voiceRemoteRevokedPending: Boolean = false

    fun currentVoiceRemoteRevokeGen(): Long = synchronized(voiceRemoteRevokeLock) { voiceRemoteRevokeGen }

    fun markVoiceRemoteRevoked(): Long = synchronized(voiceRemoteRevokeLock) {
        voiceRemoteRevokedPending = true
        voiceRemoteRevokeGen += 1L
        voiceRemoteRevokeGen
    }

    fun clearVoiceRemoteRevokedIfGenMatches(expectedGen: Long) = synchronized(voiceRemoteRevokeLock) {
        if (voiceRemoteRevokeGen == expectedGen) {
            voiceRemoteRevokedPending = false
        }
    }

    // B03 + N15: Process-wide Voice Model deploy, cancellation & settings edit generation coordinator
    // (outlives MainActivity destruction so both Cancel and edit-conflict guards survive rotation/recreate!)
    private val voiceDeployLock = Any()
    val voiceSettingsEditGen = java.util.concurrent.atomic.AtomicLong(0L)
    val voiceModelExecutor: java.util.concurrent.ExecutorService =
        java.util.concurrent.Executors.newSingleThreadExecutor()
    private val voiceMainHandler = android.os.Handler(android.os.Looper.getMainLooper())
    @Volatile var voiceModelBusy: Boolean = false
    @Volatile var voiceDownloading: Boolean = false
    @Volatile var voiceOpMessage: String = ""
    @Volatile var voiceLastPct: Int = 0
    @Volatile var voiceLastIndeterminate: Boolean = true
    @Volatile private var activeVoiceDeployGen: Long = 0L
    @Volatile private var activeVoiceTaskId: Long = 0L
    @Volatile private var pendingVoiceCancelGen: Long = 0L
    @Volatile private var activeVoiceUiListener: ((VoiceDeployUiEvent) -> Unit)? = null

    data class VoiceDeployUiEvent(
        val busy: Boolean,
        val downloading: Boolean,
        val message: String,
        val pct: Int,
        val indeterminate: Boolean,
        val finishedOk: Boolean? = null,
        val finishedModelId: String? = null,
        val finishedModelName: String? = null,
        val finishedIsAiTrack: Boolean = false,
        val preEditGen: Long = 0L,
    )

    fun setVoiceUiListener(listener: ((VoiceDeployUiEvent) -> Unit)?) {
        synchronized(voiceDeployLock) {
            activeVoiceUiListener = listener
        }
    }

    fun clearVoiceUiListener(listener: ((VoiceDeployUiEvent) -> Unit)?) {
        if (listener == null) return
        synchronized(voiceDeployLock) {
            if (activeVoiceUiListener === listener) {
                activeVoiceUiListener = null
            }
        }
    }

    private fun emitVoiceUi(ev: VoiceDeployUiEvent) {
        val cb = synchronized(voiceDeployLock) { activeVoiceUiListener }
        voiceMainHandler.post { cb?.invoke(ev) }
    }

    private val voicePollerRunnable = object : Runnable {
        override fun run() {
            val (dl, myGen, wantCancel) = synchronized(voiceDeployLock) {
                Triple(voiceDownloading, activeVoiceDeployGen, pendingVoiceCancelGen == activeVoiceDeployGen && activeVoiceDeployGen > 0L)
            }
            if (!dl) return
            val h = existingHandle()
            if (h != 0L && nativeAvailable) {
                val st = runCatching { JSONObject(XingYuNative.voiceStatusJson(h)) }.getOrNull()
                val task = st?.optJSONObject("task")
                if (task != null && task.optBoolean("busy", false)) {
                    val tid = task.optLong("task_id", 0L)
                    if (tid > 0L) {
                        var shouldCancelNow = false
                        synchronized(voiceDeployLock) {
                            if (activeVoiceDeployGen == myGen) {
                                activeVoiceTaskId = tid
                                if (pendingVoiceCancelGen == myGen) {
                                    pendingVoiceCancelGen = 0L
                                    shouldCancelNow = true
                                }
                            }
                        }
                        if (shouldCancelNow) {
                            runCatching { XingYuNative.voiceCancelDownload(tid) }
                        }
                    }
                    val pct = task.optDouble("percent", 0.0).toInt().coerceIn(0, 100)
                    val dlBytes = task.optLong("downloaded_bytes", 0L)
                    val totBytes = task.optLong("total_bytes", 0L)
                    val spd = task.optLong("speed_bps", 0L)
                    val msg = task.optString("message", "正在下载语音模型…")
                    val detail = if (totBytes > 0L) {
                        val dlMb = dlBytes / 1048576.0
                        val totMb = totBytes / 1048576.0
                        val spdStr = if (spd > 0L) String.format(" · %.1f MB/s", spd / 1048576.0) else ""
                        String.format("%s · %d%% (%.1f / %.1f MB%s)", msg, pct, dlMb, totMb, spdStr)
                    } else {
                        msg
                    }
                    voiceOpMessage = detail
                    voiceLastPct = pct
                    voiceLastIndeterminate = (totBytes <= 0L)
                    emitVoiceUi(
                        VoiceDeployUiEvent(
                            busy = true,
                            downloading = true,
                            message = detail,
                            pct = pct,
                            indeterminate = voiceLastIndeterminate,
                        )
                    )
                }
            }
            if (voiceDownloading) {
                voiceMainHandler.postDelayed(this, if (wantCancel) 80L else 280L)
            }
        }
    }

    fun startVoiceModelDeploy(
        handle: Long,
        modelId: String,
        modelName: String,
        isAiTrack: Boolean,
        preEditGen: Long,
    ): Boolean {
        val myGen = synchronized(voiceDeployLock) {
            if (voiceModelBusy || handle == 0L) return false
            voiceModelBusy = true
            voiceDownloading = true
            activeVoiceDeployGen += 1L
            activeVoiceTaskId = 0L
            pendingVoiceCancelGen = 0L
            voiceOpMessage = "正在下载并准备语音组件：$modelName…"
            voiceLastPct = 0
            voiceLastIndeterminate = true
            activeVoiceDeployGen
        }
        emitVoiceUi(
            VoiceDeployUiEvent(
                busy = true,
                downloading = true,
                message = voiceOpMessage,
                pct = 0,
                indeterminate = true,
            )
        )
        voiceMainHandler.removeCallbacks(voicePollerRunnable)
        voiceMainHandler.postDelayed(voicePollerRunnable, 120L)
        voiceModelExecutor.execute {
            val res = runCatching { JSONObject(XingYuNative.voiceDeployModelJson(handle, modelId, "auto")) }.getOrNull()
            val ok = res?.optBoolean("ok", false) == true
            val errStr = res?.optString("error", "网络或校验异常") ?: "网络或校验异常"
            val finalMsg = if (ok) {
                "$modelName 已准备就绪"
            } else if (errStr.contains("已取消")) {
                "已取消下载"
            } else {
                "下载失败：$errStr"
            }
            synchronized(voiceDeployLock) {
                if (activeVoiceDeployGen == myGen) {
                    voiceModelBusy = false
                    voiceDownloading = false
                    activeVoiceTaskId = 0L
                    pendingVoiceCancelGen = 0L
                }
                voiceOpMessage = finalMsg
                voiceLastPct = if (ok) 100 else 0
                voiceLastIndeterminate = false
            }
            voiceMainHandler.removeCallbacks(voicePollerRunnable)
            emitVoiceUi(
                VoiceDeployUiEvent(
                    busy = false,
                    downloading = false,
                    message = finalMsg,
                    pct = if (ok) 100 else 0,
                    indeterminate = false,
                    finishedOk = ok,
                    finishedModelId = modelId,
                    finishedModelName = modelName,
                    finishedIsAiTrack = isAiTrack,
                    preEditGen = preEditGen,
                )
            )
        }
        return true
    }

    fun cancelVoiceModelDeploy(): String {
        val (dl, tid, myGen) = synchronized(voiceDeployLock) {
            if (!voiceDownloading) return "当前没有进行中的下载任务"
            val curGen = activeVoiceDeployGen
            val curTid = activeVoiceTaskId
            if (curTid <= 0L) {
                pendingVoiceCancelGen = curGen
            }
            Triple(true, curTid, curGen)
        }
        if (!dl) return "当前没有进行中的下载任务"
        val msg = if (tid > 0L) {
            val cancelled = runCatching { XingYuNative.voiceCancelDownload(tid) == 1 }.getOrDefault(false)
            if (cancelled) "正在取消下载并清理临时文件…" else "当前任务已接近完成，正在收尾…"
        } else {
            // Wake process-wide poller immediately so even if Activity closes now, non-zero task_id is cancelled ASAP!
            voiceMainHandler.removeCallbacks(voicePollerRunnable)
            voiceMainHandler.post(voicePollerRunnable)
            "已记录取消请求，正在中止并清理临时文件…"
        }
        synchronized(voiceDeployLock) {
            if (activeVoiceDeployGen == myGen) {
                voiceOpMessage = msg
            }
        }
        emitVoiceUi(
            VoiceDeployUiEvent(
                busy = true,
                downloading = true,
                message = msg,
                pct = voiceLastPct,
                indeterminate = voiceLastIndeterminate,
            )
        )
        return msg
    }

    fun startVoiceModelDelete(handle: Long, modelId: String, modelName: String): Boolean {
        synchronized(voiceDeployLock) {
            if (voiceModelBusy || handle == 0L) return false
            voiceModelBusy = true
            voiceDownloading = false
            voiceOpMessage = "正在删除 $modelName…"
            voiceLastIndeterminate = true
        }
        emitVoiceUi(
            VoiceDeployUiEvent(
                busy = true,
                downloading = false,
                message = voiceOpMessage,
                pct = 0,
                indeterminate = true,
            )
        )
        voiceModelExecutor.execute {
            val res = AndroidVoiceEngine.withModelLifecycleLock {
                AndroidVoiceEngine.unloadCachedRecognizerLocked()
                runCatching { JSONObject(XingYuNative.voiceDeleteModelJson(handle, modelId)) }.getOrNull()
            }
            val ok = res?.optBoolean("ok", false) == true
            val msg = if (ok) "已删除 $modelName 并释放空间" else "删除失败"
            synchronized(voiceDeployLock) {
                voiceModelBusy = false
                voiceOpMessage = msg
                voiceLastIndeterminate = false
            }
            emitVoiceUi(
                VoiceDeployUiEvent(
                    busy = false,
                    downloading = false,
                    message = msg,
                    pct = 0,
                    indeterminate = false,
                    finishedOk = ok,
                )
            )
        }
        return true
    }

    fun startManualVoiceModelsUpdate(handle: Long, context: Context): Boolean {
        synchronized(voiceDeployLock) {
            if (voiceModelBusy || handle == 0L) return false
            voiceModelBusy = true
            voiceDownloading = false
            voiceOpMessage = "正在校验已下载语音模型…"
            voiceLastIndeterminate = true
        }
        emitVoiceUi(
            VoiceDeployUiEvent(
                busy = true,
                downloading = false,
                message = voiceOpMessage,
                pct = 0,
                indeterminate = true,
            )
        )
        val appCtx = context.applicationContext
        voiceModelExecutor.execute {
            val res = runCatching { JSONObject(XingYuNative.updateInstalledModelsJson(handle)) }.getOrNull()
            val report = res?.optJSONObject("report")
            val failed = report?.optInt("failed", 0) ?: 0
            val ok = res?.optBoolean("ok", false) == true && failed == 0
            val updated = report?.optInt("updated", 0) ?: 0
            if (updated > 0) {
                AndroidVoiceEngine.withModelLifecycleLock {
                    AndroidVoiceEngine.unloadCachedRecognizerLocked()
                }
                notifySettingsUpdated(appCtx, inProcess = true)
            }
            val msg = report?.optString("summary")?.takeIf { it.isNotBlank() }
                ?: res?.optString("error")?.takeIf { it.isNotBlank() }
                ?: if (ok) "已下载语音模型校验完成" else "模型校验失败"
            synchronized(voiceDeployLock) {
                voiceModelBusy = false
                voiceOpMessage = msg
                voiceLastIndeterminate = false
            }
            android.os.Handler(android.os.Looper.getMainLooper()).post {
                runCatching {
                    android.widget.Toast.makeText(appCtx, msg, android.widget.Toast.LENGTH_SHORT).show()
                }
            }
            emitVoiceUi(
                VoiceDeployUiEvent(
                    busy = false,
                    downloading = false,
                    message = msg,
                    pct = 100,
                    indeterminate = false,
                    finishedOk = ok,
                )
            )
        }
        return true
    }

    fun hasFailedSyncConsent(): Boolean = synchronized(failedConsentFields) {
        failedConsentFields.any { it.startsWith("sync.") }
    }

    fun hasFailedLanHttpConsent(): Boolean = failedConsentFields.contains("sync.allow_lan_http")

    fun existingHandle(): Long = handle

    private val lock = Any()
    @Volatile
    private var handle: Long = 0L
    @Volatile
    private var loadAttempted: Boolean = false
    @Volatile
    var nativeAvailable: Boolean = false
        private set
    @Volatile
    var nativeLoadError: String? = null
        private set

    fun accountSessionKey(handle: Long): String? {
        if (handle == 0L || !nativeAvailable) return null
        return runCatching {
            val raw = XingYuNative.getSessionJson(handle)
            val sess = JSONObject(raw)
            // AND13b: Strictly require native JSON Boolean for logged_in and non-empty Strings for server_url/user_id!
            val loggedInVal = sess.opt("logged_in")
            if (loggedInVal !is Boolean) return@runCatching null
            if (loggedInVal) {
                val srvVal = sess.opt("server_url")
                val userObj = sess.opt("user") as? JSONObject ?: return@runCatching null
                val uidVal = userObj.opt("user_id")
                if (srvVal !is String || uidVal !is String) return@runCatching null
                val srv = srvVal.trim()
                val uid = uidVal.trim()
                // AND13b-3: Reject embedded NUL bytes so JNI CString conversion can never truncate/empty acct scope!
                if (srv.isNotEmpty() && uid.isNotEmpty() && !srv.contains('\u0000') && !uid.contains('\u0000')) {
                    "acct|$srv|$uid"
                } else {
                    null
                }
            } else {
                "local"
            }
        }.getOrNull()
    }

    fun ensureLibraryLoaded(): Boolean {
        if (loadAttempted) return nativeAvailable
        synchronized(lock) {
            if (!loadAttempted) {
                try {
                    System.loadLibrary("xingyu_ffi")
                    nativeAvailable = true
                    nativeLoadError = null
                } catch (t: Throwable) {
                    nativeAvailable = false
                    nativeLoadError = t.message ?: t.javaClass.simpleName
                } finally {
                    loadAttempted = true
                }
            }
            return nativeAvailable
        }
    }

    fun dataDir(context: Context): File {
        AndroidVoiceEngine.bindAppContext(context)
        return File(context.applicationContext.filesDir, "xingyu_data")
    }

    private val warmupDispatched = AtomicBoolean(false)

    fun ensureOpen(context: Context): Long {
        AndroidVoiceEngine.bindAppContext(context)
        val current = handle
        if (current != 0L) return current
        if (!ensureLibraryLoaded()) return 0L
        val opened = synchronized(lock) {
            if (handle == 0L && nativeAvailable) {
                try {
                    val dir = dataDir(context)
                    dir.mkdirs()
                    handle = XingYuNative.open(dir.absolutePath)
                } catch (t: Throwable) {
                    nativeAvailable = false
                    nativeLoadError = t.message ?: t.javaClass.simpleName
                    handle = 0L
                }
            }
            handle
        }
        // R7: Pre-warm static lexicon/LM/Reranker on an independent background thread AFTER releasing
        // synchronized(lock) so cold-start handle publication & focusApp never stall!
        if (opened != 0L && warmupDispatched.compareAndSet(false, true)) {
            Thread({
                runCatching { XingYuNative.warmupStaticModels() }
            }, "xingyu-static-warmup").apply {
                isDaemon = true
                priority = Thread.NORM_PRIORITY - 1
            }.start()
        }
        return opened
    }

    fun getResolvedSkinSafe(handle: Long, systemIsDark: Boolean): ResolvedSkin {
        if (handle == 0L || !nativeAvailable) return parseResolvedSkin("{}")
        val raw = try {
            XingYuNative.getResolvedSkinForModeJson(handle, systemIsDark)
        } catch (_: UnsatisfiedLinkError) {
            runCatching { XingYuNative.getResolvedSkinJson(handle) }.getOrDefault("{}")
        } catch (_: Throwable) {
            "{}"
        }
        return parseResolvedSkin(raw)
    }

    fun getBuiltinSkinsSafe(): List<SkinPresetItem> {
        if (!ensureLibraryLoaded()) return emptyList()
        val raw = runCatching { XingYuNative.getBuiltinSkinsJson() }.getOrDefault("[]")
        return parseBuiltinSkins(raw)
    }

    fun notifySettingsUpdated(context: Context, inProcess: Boolean = true) {
        val intent = Intent(ACTION_SETTINGS_UPDATED)
            .setPackage(context.packageName)
            .putExtra(EXTRA_IN_PROCESS, inProcess)
        context.sendBroadcast(intent)
    }

    fun parseColorSafe(hex: String?, fallback: Int): Int {
        if (hex.isNullOrBlank()) return fallback
        return try {
            val clean = hex.trim()
            if (clean.startsWith("#") && clean.length == 9) {
                // Rust stores #RRGGBBAA -> Android Color expects #AARRGGBB
                val rrggbb = clean.substring(1, 7)
                val aa = clean.substring(7, 9)
                Color.parseColor("#$aa$rrggbb")
            } else {
                Color.parseColor(clean)
            }
        } catch (_: Throwable) {
            fallback
        }
    }

    fun isDarkColor(color: Int): Boolean {
        val r = Color.red(color) / 255.0
        val g = Color.green(color) / 255.0
        val b = Color.blue(color) / 255.0
        val lum = 0.2126 * r + 0.7152 * g + 0.0722 * b
        return lum < 0.45
    }

    fun parseResolvedSkin(jsonStr: String): ResolvedSkin {
        val obj = runCatching { JSONObject(jsonStr) }.getOrNull() ?: JSONObject()
        val panelBg = parseColorSafe(obj.optString("panel_bg"), Color.parseColor("#F8FAFC"))
        return ResolvedSkin(
            id = obj.optString("skin_id").ifEmpty { obj.optString("id", "porcelain_slate_light") },
            name = obj.optString("name", "瓷白青岩"),
            panelBg = panelBg,
            panelBorder = parseColorSafe(obj.optString("panel_border"), Color.parseColor("#CBD5E1")),
            dividerColor = parseColorSafe(obj.optString("divider_color"), Color.parseColor("#E2E8F0")),
            preeditText = parseColorSafe(obj.optString("preedit_text"), Color.parseColor("#1D4ED8")),
            textColor = parseColorSafe(obj.optString("text_color"), Color.parseColor("#0F172A")),
            labelColor = parseColorSafe(obj.optString("label_color"), Color.parseColor("#64748B")),
            commentColor = parseColorSafe(obj.optString("comment_color"), Color.parseColor("#64748B")),
            hiliteBg = parseColorSafe(obj.optString("hilite_bg"), Color.parseColor("#EFF6FF")),
            hiliteBorder = parseColorSafe(obj.optString("hilite_border"), Color.parseColor("#93C5FD")),
            hiliteText = parseColorSafe(obj.optString("hilite_text"), Color.parseColor("#1D4ED8")),
            hiliteLabel = parseColorSafe(obj.optString("hilite_label"), Color.parseColor("#2563EB")),
            accentColor = parseColorSafe(obj.optString("accent_color"), Color.parseColor("#2563EB")),
            cornerRadius = obj.optDouble("corner_radius", 10.0).toFloat(),
            isDark = isDarkColor(panelBg),
        )
    }

    fun parseBuiltinSkins(jsonStr: String): List<SkinPresetItem> {
        val arr = runCatching { JSONArray(jsonStr) }.getOrNull() ?: return emptyList()
        val out = ArrayList<SkinPresetItem>(arr.length())
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            out.add(
                SkinPresetItem(
                    id = o.optString("id"),
                    name = o.optString("name"),
                    tagline = o.optString("tagline"),
                    category = o.optString("category", "light"),
                    panelBg = parseColorSafe(o.optString("panel_bg"), Color.WHITE),
                    hiliteBg = parseColorSafe(o.optString("hilite_bg"), Color.parseColor("#EFF6FF")),
                    hiliteText = parseColorSafe(o.optString("hilite_text"), Color.parseColor("#1D4ED8")),
                    textColor = parseColorSafe(o.optString("text_color"), Color.parseColor("#0F172A")),
                    accentColor = parseColorSafe(o.optString("accent_color"), Color.parseColor("#2563EB")),
                    panelBorder = parseColorSafe(o.optString("panel_border"), Color.parseColor("#CBD5E1")),
                    cornerRadius = o.optInt("corner_radius", 10),
                )
            )
        }
        return out
    }

    fun parseKeyResult(jsonStr: String): KeyResult {
        val obj = runCatching { JSONObject(jsonStr) }.getOrNull() ?: return KeyResult(false, null, 0L, null)
        val commit = if (obj.isNull("commit")) null else obj.optString("commit").takeIf { it.isNotEmpty() }
        val snapObj = obj.optJSONObject("snapshot")
        val snap = snapObj?.let { parseSnapshot(it) }
        return KeyResult(
            handled = obj.optBoolean("handled", false),
            commit = commit,
            revision = obj.optLong("revision", 0L),
            snapshot = snap,
        )
    }

    fun parseEnUndoResult(jsonStr: String): EnUndoResult {
        val obj = runCatching { JSONObject(jsonStr) }.getOrNull() ?: return EnUndoResult(false, 0, "", 0L, null)
        val snap = obj.optJSONObject("snapshot")?.let { parseSnapshot(it) }
        return EnUndoResult(
            ok = obj.optBoolean("ok", false),
            deleteChars = obj.optInt("delete_chars", 0),
            restored = obj.optString("restored", ""),
            revision = obj.optLong("revision", 0L),
            snapshot = snap,
        )
    }

    private fun parseSnapshot(s: JSONObject): CompositionSnapshot {
        val arr = s.optJSONArray("candidates") ?: JSONArray()
        val cands = ArrayList<CandidateItem>(arr.length())
        for (i in 0 until arr.length()) {
            val c = arr.optJSONObject(i) ?: continue
            cands.add(
                CandidateItem(
                    text = c.optString("text"),
                    comment = c.optString("comment"),
                    kind = c.optString("kind", "native"),
                    isPinned = c.optBoolean("is_pinned", false),
                )
            )
        }
        val ranksArr = s.optJSONArray("candidate_native_ranks")
        val ranks = ArrayList<Int>(ranksArr?.length() ?: 0)
        if (ranksArr != null) {
            for (i in 0 until ranksArr.length()) ranks.add(ranksArr.optInt(i, 0))
        }
        val prevArr = s.optJSONArray("candidate_prev_words")
        val prevWords = ArrayList<String?>(prevArr?.length() ?: 0)
        if (prevArr != null) {
            for (i in 0 until prevArr.length()) {
                prevWords.add(if (prevArr.isNull(i)) null else prevArr.optString(i).takeIf { it.isNotEmpty() })
            }
        }
        val nextArr = s.optJSONArray("candidate_next_words")
        val nextWords = ArrayList<String?>(nextArr?.length() ?: 0)
        if (nextArr != null) {
            for (i in 0 until nextArr.length()) {
                nextWords.add(if (nextArr.isNull(i)) null else nextArr.optString(i).takeIf { it.isNotEmpty() })
            }
        }
        val t9Arr = s.optJSONArray("t9_syllables")
        val t9Syls = ArrayList<String>(t9Arr?.length() ?: 0)
        if (t9Arr != null) {
            for (i in 0 until t9Arr.length()) {
                t9Arr.optString(i).takeIf { it.isNotEmpty() }?.let { t9Syls.add(it) }
            }
        }
        val predArr = s.optJSONArray("next_word_predictions")
        val preds = ArrayList<String>(predArr?.length() ?: 0)
        if (predArr != null) {
            for (i in 0 until predArr.length()) {
                predArr.optString(i).takeIf { it.isNotEmpty() }?.let { preds.add(it) }
            }
        }
        val jaClauseArr = s.optJSONArray("ja_clauses")
        val jaClauses = ArrayList<String>(jaClauseArr?.length() ?: 0)
        if (jaClauseArr != null) {
            for (i in 0 until jaClauseArr.length()) {
                jaClauseArr.optString(i).takeIf { it.isNotEmpty() }?.let { jaClauses.add(it) }
            }
        }
        return CompositionSnapshot(
            schemaId = s.optString("schema_id", "wanxiang_pro"),
            modeBadge = s.optString("mode_badge", "中"),
            isComposing = s.optBoolean("is_composing", false),
            isAsciiMode = s.optBoolean("is_ascii_mode", false),
            isAsciiPunct = s.optBoolean("is_ascii_punct", false),
            isFullShape = s.optBoolean("is_full_shape", false),
            isTraditional = s.optBoolean("is_traditional", false),
            isJaMode = s.optBoolean("is_ja_mode", false),
            isEnComposing = s.optBoolean("is_en_composing", false),
            enAutocorrectArmed = s.optBoolean("en_autocorrect_armed", false),
            jaClauses = jaClauses,
            jaActiveClause = s.optInt("ja_active_clause", -1),
            chaifenActive = s.optBoolean("chaifen_active", false),
            isRawPassthrough = s.optBoolean("is_raw_passthrough", false),
            preedit = s.optString("preedit"),
            rawInput = s.optString("raw_input"),
            selectedPrefix = s.optString("selected_prefix", ""),
            pageSize = s.optInt("page_size", 9),
            pageNo = s.optInt("page_no", 0),
            isLastPage = s.optBoolean("is_last_page", true),
            highlightedIndex = s.optInt("highlighted_index", 0),
            candidates = cands,
            aiLoading = s.optBoolean("ai_loading", false),
            aiStatus = s.optString("ai_status"),
            candidateNativeRanks = ranks,
            candidatePrevWords = prevWords,
            candidateNextWords = nextWords,
            t9Syllables = t9Syls,
            nextWordPredictions = preds,
        )
    }
}
