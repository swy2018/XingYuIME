package com.xingyuime.android

import android.content.Context
import android.content.Intent
import android.graphics.Color
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

object XingYuNative {
    @JvmStatic external fun open(dataDir: String): Long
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
}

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
            voiceOpMessage = "正在下载并执行 SHA-256 校验：$modelName（请保持网络畅通）…"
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
                "✅ $modelName 已校验安装完成！"
            } else if (errStr.contains("已取消")) {
                "已取消下载并清理临时文件"
            } else {
                "❌ 下载失败：$errStr"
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
            AndroidVoiceEngine.unloadCachedRecognizer()
            val res = runCatching { JSONObject(XingYuNative.voiceDeleteModelJson(handle, modelId)) }.getOrNull()
            val ok = res?.optBoolean("ok", false) == true
            val msg = if (ok) "✅ 已删除 $modelName 并回收磁盘空间" else "❌ 删除失败"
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

    fun dataDir(context: Context): File = File(context.applicationContext.filesDir, "xingyu_data")

    fun ensureOpen(context: Context): Long {
        val current = handle
        if (current != 0L) return current
        if (!ensureLibraryLoaded()) return 0L
        synchronized(lock) {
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
            return handle
        }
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
