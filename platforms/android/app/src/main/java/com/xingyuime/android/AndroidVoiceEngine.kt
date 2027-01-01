package com.xingyuime.android

import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Build
import com.k2fsa.sherpa.onnx.FeatureConfig
import com.k2fsa.sherpa.onnx.OfflineModelConfig
import com.k2fsa.sherpa.onnx.OfflineMoonshineModelConfig
import com.k2fsa.sherpa.onnx.OfflineRecognizer
import com.k2fsa.sherpa.onnx.OfflineRecognizerConfig
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.sqrt

/**
 * Android Dual-Track Offline Voice-to-Text Engine:
 * - Captures 16 kHz mono PCM16 via native AudioRecord with live normalized amplitude callback.
 * - Executes built-in Track A monolingual models (base_zh / base_en / base_ja) via official 16KB-aligned sherpa-onnx JNI.
 * - Mobile Voice Policy: Track B routes exclusively to LAN Relay (user's PC/Mac Qwen3-ASR 1.7B) or Remote ASR API
 *   (`ai_custom_api`) via Rust FFI; desktop-only local Track B models (`ai_sensevoice` / `ai_qwen3_*`) are refused.
 * - Feeds ALL transcripts through Rust `voiceFinalizeTranscriptJson` for identical 3-layer Mainland/Taiwan
 *   adaptive routing, s2twp Taiwan vocabulary alignment, and CJK/EN/JA mixed formatting.
 */
object AndroidVoiceEngine {
    private const val SAMPLE_RATE = 16_000
    private const val MAX_SAMPLES = SAMPLE_RATE * 60 // 60 seconds safety cap

    data class VoiceResult(
        val ok: Boolean,
        val text: String,
        val detectedLang: String = "",
        val detectedVariant: String = "",
        val dialectLabel: String = "",
        val modelId: String = "",
        val latencyMs: Long = 0L,
        val error: String = "",
    )

    // N11: Isolated per-recording session object so a slow-exiting old AudioRecord thread can NEVER
    // append audio into a newly started recording session!
    private class RecordingSession {
        val active = AtomicBoolean(true)
        val pcmLock = Any()
        val pcmChunks = ArrayList<ShortArray>()
        var totalSamples = 0
        @Volatile var thread: Thread? = null
    }

    private val sessionLock = Any()
    @Volatile private var activeSession: RecordingSession? = null

    private val recognizerLock = Any()
    private var cachedModelId: String = ""
    private var cachedRecognizer: OfflineRecognizer? = null

    private val builtinStageLock = Any()
    @Volatile private var builtinStageCompletedStamp: String? = null
    @Volatile private var appContextRef: Context? = null
    private val allowedBuiltinVoiceModels = setOf("base_zh", "base_en", "base_ja")
    // AND07: Official archive digests for bundled Track A models matching Rust `VOICE_MODEL_CATALOG`
    private val expectedBuiltinArchiveSha256 = mapOf(
        "base_zh" to "6495d4240f66bcdd2bbbbfefaa687c463150d467854001270934e88940b733c1",
        "base_en" to "9ec31b342d8fa3240c3b81b8f82e1cf7e3ac467c93ca5a999b741d5887164f8d",
        "base_ja" to "880305c9a6c33572ab269ff9731977ea42ca34c8cffcdd5d99558a9ea2b47cc2",
    )
    // On-disk manifest filename required by Rust `verify_voice_model_manifest`
    private const val VOICE_MODEL_MANIFEST_FILE = ".xingyu_manifest.sha256"
    // AND01: Non-hidden filename packaged into Android APK assets/ so AAPT2 does not strip it
    private const val VOICE_MODEL_ASSET_MANIFEST_FILE = "xingyu_manifest.sha256"

    fun bindAppContext(context: Context) {
        appContextRef = context.applicationContext
    }

    private fun sha256HexFile(file: File): String? {
        if (!file.isFile) return null
        return runCatching {
            val md = MessageDigest.getInstance("SHA-256")
            val buf = ByteArray(64 * 1024)
            FileInputStream(file).use { ins ->
                while (true) {
                    val n = ins.read(buf)
                    if (n <= 0) break
                    md.update(buf, 0, n)
                }
            }
            md.digest().joinToString("") { "%02x".format(it) }
        }.getOrNull()
    }

    private fun verifyManifestFile(
        dir: File,
        manifestFile: File,
        expectedArchiveSha256: String? = null,
        verifySha256: Boolean = true,
    ): Boolean {
        if (!dir.isDirectory || !manifestFile.isFile) return false
        val lines = runCatching { manifestFile.readLines(Charsets.UTF_8) }.getOrNull() ?: return false
        var declaredArchiveSha: String? = null
        val expected = HashMap<String, Pair<Long, String>>()
        for (rawLine in lines) {
            val trimmed = rawLine.trim()
            if (trimmed.isEmpty()) continue
            if (trimmed.startsWith("# archive-sha256:")) {
                declaredArchiveSha = trimmed.substring(17).trim().lowercase()
                continue
            }
            if (trimmed.startsWith("#")) continue
            val parts = trimmed.split(" ", limit = 3)
            if (parts.size != 3) return false
            val sz = parts[0].toLongOrNull() ?: return false
            val sha = parts[1].lowercase()
            val rel = parts[2]
            if (sz < 0L || sha.length != 64 || !sha.all { it in '0'..'9' || it in 'a'..'f' }) return false
            if (rel.isEmpty() || rel.startsWith("/") || rel.contains('\\') ||
                rel.split('/').any { it.isEmpty() || it == ".." || it == "." }
            ) {
                return false
            }
            if (expected.containsKey(rel)) return false
            expected[rel] = sz to sha
        }
        if (expected.isEmpty()) return false
        if (expectedArchiveSha256 != null &&
            !declaredArchiveSha.equals(expectedArchiveSha256, ignoreCase = true)
        ) {
            return false
        }

        val rootPath = runCatching { dir.canonicalPath.trimEnd(File.separatorChar) }.getOrNull() ?: return false
        val rootPrefix = rootPath + File.separator
        val manifestCanon = runCatching { manifestFile.canonicalPath }.getOrNull() ?: return false
        val actualFiles = HashMap<String, File>()
        for (f in dir.walkTopDown()) {
            if (!f.isFile) continue
            val canon = runCatching { f.canonicalPath }.getOrNull() ?: return false
            if (canon == manifestCanon) continue
            if (!canon.startsWith(rootPrefix)) return false
            val rel = canon.removePrefix(rootPrefix).replace(File.separatorChar, '/')
            actualFiles[rel] = f
        }
        if (actualFiles.size != expected.size) return false
        for ((rel, exp) in expected) {
            val f = actualFiles[rel] ?: return false
            if (f.length() != exp.first) return false
            if (verifySha256) {
                val actualSha = sha256HexFile(f) ?: return false
                if (!actualSha.equals(exp.second, ignoreCase = true)) return false
            }
        }
        return true
    }

    /**
     * Validates that a model directory contains non-empty Moonshine encoder + merged decoder + tokens.txt,
     * AND verifies `.xingyu_manifest.sha256` (including full SHA-256 digests and archive digest when requested).
     */
    private fun isModelDirValid(
        dir: File,
        modelId: String? = null,
        verifyManifestSha256: Boolean = true,
        requireManifest: Boolean = true,
    ): Boolean {
        if (!dir.isDirectory) return false
        val enc = findFile(dir) {
            it.startsWith("encoder") && (it.endsWith(".ort") || it.endsWith(".onnx"))
        } ?: return false
        val dec = findFile(dir) {
            it.startsWith("decoder") && (it.endsWith(".ort") || it.endsWith(".onnx"))
        } ?: return false
        val tok = findFile(dir) { it == "tokens.txt" } ?: return false
        if (enc.length() <= 0L || dec.length() <= 0L || tok.length() <= 0L) return false
        val mf = File(dir, VOICE_MODEL_MANIFEST_FILE)
        if (!mf.isFile) return !requireManifest
        return verifyManifestFile(
            dir = dir,
            manifestFile = mf,
            expectedArchiveSha256 = modelId?.let { expectedBuiltinArchiveSha256[it] },
            verifySha256 = verifyManifestSha256,
        )
    }

    /**
     * AND01 / AND04 / AND07 / B06: Stages bundled built-in voice models (`base_zh`, `base_en`, `base_ja`) atomically:
     * when `apkStamp` changes or a model fails full SHA-256 manifest verification, stages into `<model>.stage`,
     * copies `xingyu_manifest.sha256` from APK assets to `.xingyu_manifest.sha256`, verifies every extracted file's
     * exact SHA-256 digest against it, removes obsolete `<model>` directories, and atomically swaps
     * `<model>.stage` -> `<model>`.
     */
    fun ensureBuiltinVoiceModelsStaged(context: Context, dataDir: File): Boolean {
        val appCtx = context.applicationContext
        appContextRef = appCtx
        val apkStamp = computeApkStamp(appCtx)
        val destModelsRoot = File(File(dataDir, "voice_builtin"), "models")
        if (builtinStageCompletedStamp == apkStamp &&
            allowedBuiltinVoiceModels.all {
                isModelDirValid(File(destModelsRoot, it), modelId = it, verifyManifestSha256 = false, requireManifest = true)
            }
        ) {
            return false
        }
        synchronized(builtinStageLock) {
            if (builtinStageCompletedStamp == apkStamp &&
                allowedBuiltinVoiceModels.all {
                    isModelDirValid(File(destModelsRoot, it), modelId = it, verifyManifestSha256 = false, requireManifest = true)
                }
            ) {
                return false
            }
            return restageBuiltinModelsLocked(
                appCtx = appCtx,
                dataDir = dataDir,
                targetModelIds = null,
                forceRestage = false,
            )
        }
    }

    /**
     * Must be called while holding `builtinStageLock` (and NEVER while holding `recognizerLock`!).
     * Lock ordering across AndroidVoiceEngine is strictly `builtinStageLock` -> `recognizerLock`.
     */
    private fun restageBuiltinModelsLocked(
        appCtx: Context,
        dataDir: File,
        targetModelIds: Set<String>?,
        forceRestage: Boolean,
    ): Boolean {
        val apkStamp = computeApkStamp(appCtx)
        val destModelsRoot = File(File(dataDir, "voice_builtin"), "models")
        val am = appCtx.assets
        val topModels = runCatching { am.list("voice_builtin/models") }.getOrNull()
            ?.filter { it in allowedBuiltinVoiceModels && (targetModelIds == null || it in targetModelIds) }
            .orEmpty()
        if (topModels.isEmpty()) {
            return false
        }
        destModelsRoot.mkdirs()

        // Clean any interrupted leftovers from previous crashes
        destModelsRoot.listFiles()?.forEach { child ->
            if (child.name.endsWith(".stage") || child.name.endsWith(".old")) {
                child.deleteRecursively()
            }
        }

        val stampFile = File(destModelsRoot, ".staged_apk_stamp")
        val diskStampMatches = runCatching {
            stampFile.isFile && stampFile.readText(Charsets.UTF_8).trim() == apkStamp
        }.getOrDefault(false)

        var copiedAny = false
        var hadError = false

        fun copySingleAsset(assetPath: String, target: File): Boolean {
            val parent = target.parentFile ?: return false
            if (!parent.exists() && !parent.mkdirs()) return false
            return runCatching {
                am.open(assetPath).use { ins ->
                    FileOutputStream(target).use { fos ->
                        val buf = ByteArray(64 * 1024)
                        while (true) {
                            val n = ins.read(buf)
                            if (n <= 0) break
                            fos.write(buf, 0, n)
                        }
                        fos.fd.sync()
                    }
                }
            }.isSuccess
        }

        fun copyAssetTree(assetPath: String, target: File, skipRootManifestFiles: Boolean = false): Boolean {
            val children = runCatching { am.list(assetPath) }.getOrNull()
            if (!children.isNullOrEmpty()) {
                if (!target.exists() && !target.mkdirs()) return false
                for (child in children) {
                    if (child.isEmpty() || child == "." || child == ".." || child.contains('/') || child.contains('\\')) {
                        continue
                    }
                    if (skipRootManifestFiles &&
                        (child == VOICE_MODEL_ASSET_MANIFEST_FILE || child == VOICE_MODEL_MANIFEST_FILE)
                    ) {
                        continue
                    }
                    if (!copyAssetTree("$assetPath/$child", File(target, child), skipRootManifestFiles = false)) {
                        return false
                    }
                }
                return true
            }
            return copySingleAsset(assetPath, target)
        }

        for (modelName in topModels) {
            val targetDir = File(destModelsRoot, modelName)
            val assetModelPath = "voice_builtin/models/$modelName"
            val assetEntries = runCatching { am.list(assetModelPath)?.toSet() }.getOrNull().orEmpty()
            val assetManifestName = when {
                VOICE_MODEL_ASSET_MANIFEST_FILE in assetEntries -> VOICE_MODEL_ASSET_MANIFEST_FILE
                VOICE_MODEL_MANIFEST_FILE in assetEntries -> VOICE_MODEL_MANIFEST_FILE
                else -> null
            }
            if (assetManifestName == null) {
                hadError = true
                continue
            }

            // AND07: Skip re-staging ONLY when not forced, APK stamp matches, AND target model passes FULL SHA-256 manifest verification!
            if (!forceRestage &&
                diskStampMatches &&
                isModelDirValid(targetDir, modelId = modelName, verifyManifestSha256 = true, requireManifest = true)
            ) {
                continue
            }

            val stageDir = File(destModelsRoot, "$modelName.stage")
            val backupDir = File(destModelsRoot, "$modelName.old")
            stageDir.deleteRecursively()
            backupDir.deleteRecursively()

            val copyFilesOk = copyAssetTree(assetModelPath, stageDir, skipRootManifestFiles = true)
            val copyManifestOk = copySingleAsset(
                "$assetModelPath/$assetManifestName",
                File(stageDir, VOICE_MODEL_MANIFEST_FILE),
            )
            // AND07: Cryptographically verify EVERY extracted file's SHA-256 digest before atomic swap!
            val validStage = copyFilesOk &&
                copyManifestOk &&
                isModelDirValid(stageDir, modelId = modelName, verifyManifestSha256 = true, requireManifest = true)
            if (!validStage) {
                stageDir.deleteRecursively()
                hadError = true
                continue
            }

            // Release cached recognizer if it currently points to this model before replacing its directory
            synchronized(recognizerLock) {
                if (cachedModelId == modelName) {
                    runCatching { cachedRecognizer?.release() }
                    cachedRecognizer = null
                    cachedModelId = ""
                }
            }

            var movedOld = false
            if (targetDir.exists()) {
                if (targetDir.renameTo(backupDir)) {
                    movedOld = true
                } else {
                    targetDir.deleteRecursively()
                }
            }
            if (stageDir.renameTo(targetDir)) {
                backupDir.deleteRecursively()
                copiedAny = true
            } else {
                if (movedOld && backupDir.exists() && !targetDir.exists()) {
                    backupDir.renameTo(targetDir)
                }
                stageDir.deleteRecursively()
                hadError = true
            }
        }
        if (hadError) {
            builtinStageCompletedStamp = null
        } else if (targetModelIds == null) {
            val tmpStamp = File(destModelsRoot, ".staged_apk_stamp.part")
            runCatching {
                FileOutputStream(tmpStamp).use { fos ->
                    fos.write(apkStamp.toByteArray(Charsets.UTF_8))
                    fos.fd.sync()
                }
                if (!tmpStamp.renameTo(stampFile)) {
                    if (stampFile.exists()) stampFile.delete()
                    tmpStamp.renameTo(stampFile)
                }
            }.onFailure { tmpStamp.delete() }
            builtinStageCompletedStamp = apkStamp
        }
        return copiedAny
    }

    @Suppress("DEPRECATION")
    private fun computeApkStamp(context: Context): String {
        return runCatching {
            val pi = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                context.packageManager.getPackageInfo(context.packageName, PackageManager.PackageInfoFlags.of(0L))
            } else {
                context.packageManager.getPackageInfo(context.packageName, 0)
            }
            val verCode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) pi.longVersionCode else pi.versionCode.toLong()
            "$verCode:${pi.lastUpdateTime}"
        }.getOrDefault("unknown")
    }

    fun isRecording(): Boolean = activeSession?.active?.get() == true

    @SuppressLint("MissingPermission")
    fun startRecording(
        onLevel: (level0To100: Int, durationMs: Long) -> Unit,
        onAutoStop: (reason: String, reachedLimit: Boolean) -> Unit = { _, _ -> },
    ): Result<Unit> {
        synchronized(sessionLock) {
            val prev = activeSession
            if (prev != null) {
                if (prev.active.get()) {
                    return Result.failure(IllegalStateException("已在录音中"))
                }
                // Wait briefly for prior AudioRecord thread to finish releasing hardware before opening a new one
                runCatching { prev.thread?.join(600) }
                if (prev.thread?.isAlive == true) {
                    return Result.failure(IllegalStateException("上一次录音正在释放麦克风，请稍后再试"))
                }
                activeSession = null
            }

            val minBuf = AudioRecord.getMinBufferSize(
                SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
            )
            if (minBuf <= 0) {
                return Result.failure(IllegalStateException("设备不支持 16kHz 音频采集"))
            }
            val recorder = runCatching {
                AudioRecord(
                    MediaRecorder.AudioSource.VOICE_RECOGNITION,
                    SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    maxOf(minBuf * 2, 8192),
                )
            }.getOrElse {
                return Result.failure(it)
            }
            if (recorder.state != AudioRecord.STATE_INITIALIZED) {
                recorder.release()
                return Result.failure(IllegalStateException("初始化麦克风失败，请检查录音权限"))
            }

            val session = RecordingSession()
            activeSession = session

            val startMs = System.currentTimeMillis()
            val t = Thread({
                val buf = ShortArray(1600) // 100 ms chunks
                var autoStopReason: String? = null
                var hitLimit = false
                try {
                    recorder.startRecording()
                    if (recorder.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
                        session.active.set(false)
                        autoStopReason = "无法启动麦克风录音，请检查系统录音权限或是否被其他应用占用"
                    } else {
                        while (session.active.get()) {
                            val n = recorder.read(buf, 0, buf.size)
                            if (n < 0) {
                                // B10: Break immediately on AudioRecord read error (avoid busy loop)
                                session.active.set(false)
                                autoStopReason = "麦克风读取异常 (错误码 $n)"
                                break
                            }
                            if (n > 0 && session.active.get()) {
                                val copy = buf.copyOf(n)
                                var sumSq = 0.0
                                for (i in 0 until n) {
                                    val norm = copy[i] / 32768.0
                                    sumSq += norm * norm
                                }
                                val rms = sqrt(sumSq / n)
                                val level = (min(1.0, rms * 6.5) * 100.0).toInt().coerceIn(5, 100)
                                val reachedCap = synchronized(session.pcmLock) {
                                    if (session.totalSamples < MAX_SAMPLES) {
                                        val take = min(n, MAX_SAMPLES - session.totalSamples)
                                        session.pcmChunks.add(if (take == n) copy else copy.copyOf(take))
                                        session.totalSamples += take
                                    }
                                    session.totalSamples >= MAX_SAMPLES
                                }
                                onLevel(level, (System.currentTimeMillis() - startMs).coerceAtMost(60_000L))
                                if (reachedCap) {
                                    // B10: Release mic hardware immediately when 60s safety cap is reached!
                                    session.active.set(false)
                                    hitLimit = true
                                    autoStopReason = "已达 60 秒录音上限，正在自动识别…"
                                    break
                                }
                            }
                        }
                    }
                } catch (err: Throwable) {
                    session.active.set(false)
                    autoStopReason = "录音异常中断：${err.message ?: "音频硬件不可用"}"
                } finally {
                    runCatching { recorder.stop() }
                    runCatching { recorder.release() }
                }
                autoStopReason?.let { reason ->
                    runCatching { onAutoStop(reason, hitLimit) }
                }
            }, "xingyu-android-voice-rec")
            session.thread = t
            t.start()
            return Result.success(Unit)
        }
    }

    fun cancelRecording() {
        val session = synchronized(sessionLock) {
            activeSession?.also { it.active.set(false) }
        } ?: return
        runCatching { session.thread?.join(500) }
        synchronized(session.pcmLock) {
            session.pcmChunks.clear()
            session.totalSamples = 0
        }
        synchronized(sessionLock) {
            if (activeSession === session && session.thread?.isAlive != true) {
                activeSession = null
            }
        }
    }

    fun stopAndCollectPcm16(): ShortArray {
        val session = synchronized(sessionLock) {
            activeSession?.also { it.active.set(false) }
        } ?: return ShortArray(0)
        runCatching { session.thread?.join(1500) }
        val out = synchronized(session.pcmLock) {
            val arr = ShortArray(session.totalSamples)
            var off = 0
            for (c in session.pcmChunks) {
                System.arraycopy(c, 0, arr, off, c.size)
                off += c.size
            }
            session.pcmChunks.clear()
            session.totalSamples = 0
            arr
        }
        synchronized(sessionLock) {
            if (activeSession === session && session.thread?.isAlive != true) {
                activeSession = null
            }
        }
        return out
    }

    /**
     * VA03: Serializes model load, unload, and disk deletion under the single `builtinStageLock`
     * (preserving strict lock ordering `builtinStageLock -> recognizerLock`) so a concurrent dictation
     * can never reload a model between cache eviction and on-disk deletion.
     */
    fun <T> withModelLifecycleLock(block: () -> T): T = synchronized(builtinStageLock) { block() }

    fun unloadCachedRecognizerLocked() {
        synchronized(recognizerLock) {
            runCatching { cachedRecognizer?.release() }
            cachedRecognizer = null
            cachedModelId = ""
        }
    }

    fun unloadCachedRecognizer() {
        synchronized(recognizerLock) {
            runCatching { cachedRecognizer?.release() }
            cachedRecognizer = null
            cachedModelId = ""
        }
    }

    private fun findFile(dir: File, pred: (String) -> Boolean): File? {
        if (!dir.isDirectory) return null
        dir.walkTopDown().maxDepth(4).forEach { f ->
            if (f.isFile && pred(f.name)) return f
        }
        return null
    }

    /**
     * AND07: Must be called while holding `builtinStageLock` (and NEVER while holding `recognizerLock`!).
     * Verifies full SHA-256 manifest integrity of the built-in model directory; if missing or corrupted
     * (including same-length bit flips), forces verified re-extraction from APK assets before atomic swap,
     * and ONLY returns a directory that passes full SHA-256 integrity verification!
     */
    private fun resolveVerifiedModelDirLocked(dataDir: File, modelId: String): File {
        if (modelId !in allowedBuiltinVoiceModels) {
            error("请先在「设置 → AI 与语音」中配置局域网中继或远程语音接口")
        }
        // Prefer user-downloaded Track A model directory (with full SHA-256 manifest verification)
        val userDir = File(File(File(dataDir, "voice_asr"), "models"), modelId)
        if (isModelDirValid(userDir, modelId = modelId, verifyManifestSha256 = true, requireManifest = true)) {
            return userDir
        }
        // Also accept any verified staged copy if present (e.g. local dev builds)
        val builtinDir = File(File(dataDir, "voice_builtin"), "models/$modelId")
        if (isModelDirValid(builtinDir, modelId = modelId, verifyManifestSha256 = true, requireManifest = true)) {
            return builtinDir
        }
        val ctx = appContextRef
        if (ctx != null) {
            val hasBundled = runCatching { ctx.assets.list("voice_builtin/models")?.contains(modelId) == true }
                .getOrDefault(false)
            if (hasBundled) {
                restageBuiltinModelsLocked(
                    appCtx = ctx,
                    dataDir = dataDir,
                    targetModelIds = setOf(modelId),
                    forceRestage = true,
                )
                if (isModelDirValid(builtinDir, modelId = modelId, verifyManifestSha256 = true, requireManifest = true)) {
                    return builtinDir
                }
            }
        }
        error("基础语音模型尚未下载，请先在「星语输入法 → AI 与语音」中按需下载")
    }

    /**
     * AND07: Loads & caches a cryptographically verified OfflineRecognizer for `modelId` using strict lock ordering
     * (`builtinStageLock` -> `recognizerLock`) so staging swaps can never race with model loading or deadlock.
     */
    private fun ensureRecognizerLoaded(dataDir: File, modelId: String) {
        synchronized(builtinStageLock) {
            val alreadyLoaded = synchronized(recognizerLock) {
                cachedModelId == modelId && cachedRecognizer != null
            }
            if (alreadyLoaded) return

            val modelDir = resolveVerifiedModelDirLocked(dataDir, modelId)
            val threads = Runtime.getRuntime().availableProcessors().coerceIn(2, 4)
            val enc = findFile(modelDir) {
                it.startsWith("encoder") && (it.endsWith(".ort") || it.endsWith(".onnx"))
            } ?: error("离线语音组件不完整，请重新安装应用")
            val dec = findFile(modelDir) {
                it.startsWith("decoder") && (it.endsWith(".ort") || it.endsWith(".onnx"))
            } ?: error("离线语音组件不完整，请重新安装应用")
            val tok = findFile(modelDir) { it == "tokens.txt" }
                ?: error("离线语音组件不完整，请重新安装应用")
            val modelCfg = OfflineModelConfig(
                moonshine = OfflineMoonshineModelConfig(
                    encoder = enc.absolutePath,
                    mergedDecoder = dec.absolutePath,
                ),
                tokens = tok.absolutePath,
                numThreads = threads,
                provider = "cpu",
            )
            val cfg = OfflineRecognizerConfig(
                featConfig = FeatureConfig(sampleRate = SAMPLE_RATE, featureDim = 80),
                modelConfig = modelCfg,
                decodingMethod = "greedy_search",
            )
            synchronized(recognizerLock) {
                if (cachedModelId == modelId && cachedRecognizer != null) return
                runCatching { cachedRecognizer?.release() }
                cachedRecognizer = null
                cachedModelId = ""
                val rec = OfflineRecognizer(assetManager = null, config = cfg)
                cachedRecognizer = rec
                cachedModelId = modelId
            }
        }
    }

    fun transcribe(
        dataDir: File,
        nativeHandle: Long,
        pcm16: ShortArray,
        track: String,
        activeLangHint: String,
        isTraditional: Boolean,
        aiModelId: String,
        expectedCustomApiUrl: String = "",
        isCancelled: () -> Boolean = { false },
    ): VoiceResult {
        val t0 = System.currentTimeMillis()
        if (isCancelled()) {
            return VoiceResult(false, "", error = "录音已取消")
        }
        if (pcm16.size < 1600) {
            return VoiceResult(false, "", error = "录音时间过短，请说完再松开")
        }
        var peak = 0
        for (s in pcm16) {
            val a = abs(s.toInt())
            if (a > peak) peak = a
        }
        if (peak < 65) {
            return VoiceResult(false, "", error = "未检测到清晰人声")
        }

        // Mobile Voice Policy: Track B on Android routes EXCLUSIVELY to remote / LAN Relay (`ai_custom_api`).
        // Local desktop Track B models (`ai_sensevoice` / `ai_qwen3_*`) are strictly refused on mobile!
        if (track == "ai") {
            if (aiModelId != "ai_custom_api") {
                return VoiceResult(
                    ok = false,
                    text = "",
                    modelId = aiModelId,
                    latencyMs = System.currentTimeMillis() - t0,
                    error = "请先在「设置 → AI 与语音」中配置局域网中继或远程语音接口",
                )
            }
            // N04 + R304: Reject immediately if cancelled or if a remote-voice revocation save is pending!
            if (isCancelled()) {
                return VoiceResult(false, "", error = "录音已取消")
            }
            if (XingYuCoreHolder.voiceRemoteRevokedPending) {
                return VoiceResult(false, "", error = "语音配置正在更新，已取消本次识别")
            }
            val expectedOrigin = extractVoiceUrlOrigin(expectedCustomApiUrl)
            // N04: Pass FULL normalized URL (not just origin!) so Rust FFI atomically reads fresh persisted settings
            // under its handle lock and rejects same-origin path changes too!
            val trackSpec = JSONObject().apply {
                put("track", "ai")
                put("expected_model_id", "ai_custom_api")
                put("expected_api_origin", expectedOrigin)
                put("expected_api_url", expectedCustomApiUrl.trim())
            }.toString()
            val rawJson = XingYuNative.voiceTranscribePcm16Json(
                nativeHandle,
                pcm16,
                SAMPLE_RATE,
                trackSpec,
                activeLangHint,
                isTraditional,
            )
            val obj = runCatching { JSONObject(rawJson) }.getOrNull()
                ?: return VoiceResult(false, "", error = "语音转写返回解析失败")
            return VoiceResult(
                ok = obj.optBoolean("ok", false),
                text = obj.optString("text", ""),
                detectedLang = obj.optString("detected_lang", ""),
                detectedVariant = obj.optString("detected_variant", ""),
                dialectLabel = obj.optString("dialect_label", ""),
                modelId = obj.optString("model_id", aiModelId),
                latencyMs = obj.optLong("latency_ms", System.currentTimeMillis() - t0),
                error = obj.optString("error", ""),
            )
        }

        // On-device sherpa-onnx execution strictly for built-in Track A monolingual models (base_zh / base_en / base_ja)
        val modelId = when (activeLangHint.lowercase()) {
            "en" -> "base_en"
            "ja" -> "base_ja"
            else -> "base_zh"
        }

        return runCatching {
            val samples = FloatArray(pcm16.size) { i -> pcm16[i] / 32768.0f }
            // A06 + AND07: Load verified recognizer outside recognizerLock (strict lock order: builtinStageLock -> recognizerLock),
            // then hold recognizerLock across create/decode/getResult/releaseStream so unloadCachedRecognizer() can never
            // free the native JNI object mid-decode!
            var decoded: Pair<String, String>? = null
            for (attempt in 0 until 2) {
                val cachedNow = synchronized(recognizerLock) {
                    if (cachedModelId == modelId) cachedRecognizer else null
                }
                if (cachedNow == null) {
                    ensureRecognizerLoaded(dataDir, modelId)
                }
                decoded = synchronized(recognizerLock) {
                    val recognizer = if (cachedModelId == modelId) cachedRecognizer else null
                    if (recognizer == null) {
                        null
                    } else {
                        val stream = recognizer.createStream()
                        try {
                            stream.acceptWaveform(samples, SAMPLE_RATE)
                            recognizer.decode(stream)
                            val res = recognizer.getResult(stream)
                            res.text to res.lang
                        } finally {
                            stream.release()
                        }
                    }
                }
                if (decoded != null) break
            }
            val (rawText, rawLang) = decoded ?: error("离线语音组件正在重新加载，请重试")
            // Finalize through shared Rust 3-layer Mainland/Taiwan router + CJK/EN/JA formatter
            val finJson = XingYuNative.voiceFinalizeTranscriptJson(
                nativeHandle,
                rawText,
                rawLang,
                pcm16,
                track,
                activeLangHint,
                isTraditional,
            )
            val fin = JSONObject(finJson)
            VoiceResult(
                ok = fin.optBoolean("ok", true),
                text = fin.optString("text", rawText.trim()),
                detectedLang = fin.optString("detected_lang", rawLang),
                detectedVariant = fin.optString("detected_variant", ""),
                dialectLabel = fin.optString("dialect_label", ""),
                modelId = modelId,
                latencyMs = System.currentTimeMillis() - t0,
            )
        }.getOrElse { err ->
            VoiceResult(
                ok = false,
                text = "",
                modelId = modelId,
                latencyMs = System.currentTimeMillis() - t0,
                error = err.message ?: "端侧语音识别失败",
            )
        }
    }

    private fun extractVoiceUrlOrigin(raw: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return ""
        return runCatching {
            val u = java.net.URI(trimmed)
            val scheme = u.scheme?.lowercase() ?: return@runCatching ""
            val host = u.host?.lowercase() ?: return@runCatching ""
            val port = if (u.port > 0) u.port else when (scheme) {
                "https" -> 443
                "http" -> 80
                else -> 0
            }
            "$scheme://$host:$port"
        }.getOrDefault("")
    }
}
