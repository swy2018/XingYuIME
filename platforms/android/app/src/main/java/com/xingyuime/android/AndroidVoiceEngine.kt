package com.xingyuime.android

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import com.k2fsa.sherpa.onnx.FeatureConfig
import com.k2fsa.sherpa.onnx.OfflineModelConfig
import com.k2fsa.sherpa.onnx.OfflineMoonshineModelConfig
import com.k2fsa.sherpa.onnx.OfflineQwen3AsrModelConfig
import com.k2fsa.sherpa.onnx.OfflineRecognizer
import com.k2fsa.sherpa.onnx.OfflineRecognizerConfig
import com.k2fsa.sherpa.onnx.OfflineSenseVoiceModelConfig
import com.k2fsa.sherpa.onnx.OfflineTransducerModelConfig
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.sqrt

/**
 * Android Dual-Track Offline Voice-to-Text Engine:
 * - Captures 16 kHz mono PCM16 via native AudioRecord with live normalized amplitude callback.
 * - Executes Track A (base_zh 63MB / base_en 29MB / base_ja 46MB) and Track B on-device models
 *   (SenseVoice 158MB / Qwen3-ASR 0.6B 838MB) via official 16KB-aligned sherpa-onnx v2.0.4 JNI.
 * - Supports Track B LAN Relay (connects directly to user's PC/Mac Qwen3-ASR 1.7B) & custom API via Rust FFI.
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
    private var cachedHotwordsSig: String = ""
    private var cachedRecognizer: OfflineRecognizer? = null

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

    fun unloadCachedRecognizer() {
        synchronized(recognizerLock) {
            runCatching { cachedRecognizer?.release() }
            cachedRecognizer = null
            cachedModelId = ""
            cachedHotwordsSig = ""
        }
    }

    /** B16: Extract up to 24 enabled local personal phrases strictly for on-device Qwen3-ASR hotword biasing (never external API). */
    private fun collectLocalHotwordsCsv(nativeHandle: Long): String {
        if (nativeHandle == 0L) return ""
        val root = runCatching { JSONObject(XingYuNative.getSettingsJson(nativeHandle)) }.getOrNull()
            ?: return ""
        val arr = root.optJSONObject("dict")?.optJSONArray("custom_phrases") ?: return ""
        val words = ArrayList<String>(24)
        for (i in 0 until arr.length()) {
            val item = arr.optJSONObject(i) ?: continue
            if (!item.optBoolean("enabled", true)) continue
            val t = item.optString("text", "").trim()
            if (t.isNotEmpty() && t.length <= 16) {
                words.add(t)
                if (words.size >= 24) break
            }
        }
        return words.joinToString(",")
    }

    private fun findFile(dir: File, pred: (String) -> Boolean): File? {
        if (!dir.isDirectory) return null
        dir.walkTopDown().maxDepth(4).forEach { f ->
            if (f.isFile && pred(f.name)) return f
        }
        return null
    }

    private fun findDir(dir: File, name: String): File? {
        if (!dir.isDirectory) return null
        dir.walkTopDown().maxDepth(4).forEach { f ->
            if (f.isDirectory && f.name == name) return f
        }
        return null
    }

    /** Must be called while holding `recognizerLock`! */
    private fun getOrCreateRecognizerLocked(dataDir: File, modelId: String, hotwordsCsv: String): OfflineRecognizer {
        val effHwSig = if (modelId == "ai_qwen3_0_6b_onnx") hotwordsCsv else ""
        if (cachedModelId == modelId && cachedHotwordsSig == effHwSig && cachedRecognizer != null) {
            return cachedRecognizer!!
        }
        runCatching { cachedRecognizer?.release() }
        cachedRecognizer = null
        cachedModelId = ""
        cachedHotwordsSig = ""

        val modelDir = File(File(File(dataDir, "voice_asr"), "models"), modelId)
        require(modelDir.isDirectory) { "语音模型「$modelId」尚未下载，请先在星语设置 → AI 与语音中一键安装" }

        val threads = Runtime.getRuntime().availableProcessors().coerceIn(2, 4)
        val modelCfg = when (modelId) {
            "base_zh", "base_en", "base_ja" -> {
                val enc = findFile(modelDir) {
                    it.startsWith("encoder") && (it.endsWith(".ort") || it.endsWith(".onnx"))
                } ?: error("缺少 Moonshine encoder")
                val dec = findFile(modelDir) {
                    it.startsWith("decoder") && (it.endsWith(".ort") || it.endsWith(".onnx"))
                } ?: error("缺少 Moonshine merged decoder")
                val tok = findFile(modelDir) { it == "tokens.txt" }
                    ?: error("缺少 tokens.txt")
                OfflineModelConfig(
                    moonshine = OfflineMoonshineModelConfig(
                        encoder = enc.absolutePath,
                        mergedDecoder = dec.absolutePath,
                    ),
                    tokens = tok.absolutePath,
                    numThreads = threads,
                    provider = "cpu",
                )
            }
            "ai_sensevoice" -> {
                val model = findFile(modelDir) { it.endsWith(".onnx") }
                    ?: error("缺少 SenseVoice model.onnx")
                val tok = findFile(modelDir) { it == "tokens.txt" }
                    ?: error("缺少 tokens.txt")
                OfflineModelConfig(
                    senseVoice = OfflineSenseVoiceModelConfig(
                        model = model.absolutePath,
                        language = "auto",
                        useInverseTextNormalization = true,
                    ),
                    tokens = tok.absolutePath,
                    numThreads = threads,
                    provider = "cpu",
                )
            }
            "ai_qwen3_0_6b_onnx" -> {
                val conv = findFile(modelDir) { it.contains("conv_frontend") && it.endsWith(".onnx") }
                    ?: error("缺少 conv_frontend.onnx")
                val enc = findFile(modelDir) { it.startsWith("encoder") && it.endsWith(".onnx") }
                    ?: error("缺少 encoder.onnx")
                val dec = findFile(modelDir) { it.startsWith("decoder") && it.endsWith(".onnx") }
                    ?: error("缺少 decoder.onnx")
                val tokDir = findDir(modelDir, "tokenizer")
                    ?: error("缺少 tokenizer 目录")
                OfflineModelConfig(
                    qwen3Asr = OfflineQwen3AsrModelConfig(
                        convFrontend = conv.absolutePath,
                        encoder = enc.absolutePath,
                        decoder = dec.absolutePath,
                        tokenizer = tokDir.absolutePath,
                        maxTotalLen = 512,
                        maxNewTokens = 128,
                        hotwords = effHwSig,
                    ),
                    numThreads = threads,
                    provider = "cpu",
                )
            }
            else -> error("移动端本机不支持模型 $modelId，请改选 SenseVoice / Qwen3-ASR 0.6B 或局域网直连 PC/Mac")
        }

        val cfg = OfflineRecognizerConfig(
            featConfig = FeatureConfig(sampleRate = SAMPLE_RATE, featureDim = 80),
            modelConfig = modelCfg,
            decodingMethod = "greedy_search",
        )
        val rec = OfflineRecognizer(assetManager = null, config = cfg)
        cachedRecognizer = rec
        cachedModelId = modelId
        cachedHotwordsSig = effHwSig
        return rec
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

        // Track B custom/LAN relay routes directly through Rust FFI (handles WAV + multipart + Bearer + 3-layer router)
        if (track == "ai" && (aiModelId == "ai_custom_api" || aiModelId.endsWith("_gguf"))) {
            // N04 + R304: Reject immediately if cancelled or if a remote-voice revocation save is pending!
            if (isCancelled()) {
                return VoiceResult(false, "", error = "录音已取消")
            }
            if (aiModelId == "ai_custom_api" && XingYuCoreHolder.voiceRemoteRevokedPending) {
                return VoiceResult(false, "", error = "语音配置已变更或正在保存，已取消上传旧录音")
            }
            val expectedOrigin = if (aiModelId == "ai_custom_api") {
                extractVoiceUrlOrigin(expectedCustomApiUrl)
            } else {
                ""
            }
            // N04: Pass FULL normalized URL (not just origin!) so Rust FFI atomically reads fresh persisted settings
            // under its handle lock and rejects same-origin path changes too!
            val trackSpec = JSONObject().apply {
                put("track", "ai")
                put("expected_model_id", aiModelId)
                if (aiModelId == "ai_custom_api") {
                    put("expected_api_origin", expectedOrigin)
                    put("expected_api_url", expectedCustomApiUrl.trim())
                }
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

        // On-device sherpa-onnx execution for Track A (base_zh/en/ja) & Track B (ai_sensevoice / ai_qwen3_0_6b_onnx)
        val modelId = if (track == "base") {
            when (activeLangHint.lowercase()) {
                "en" -> "base_en"
                "ja" -> "base_ja"
                else -> "base_zh"
            }
        } else {
            aiModelId
        }

        return runCatching {
            val hotwordsCsv = if (modelId == "ai_qwen3_0_6b_onnx") collectLocalHotwordsCsv(nativeHandle) else ""
            val samples = FloatArray(pcm16.size) { i -> pcm16[i] / 32768.0f }
            // A06: Hold recognizerLock across create/decode/getResult/releaseStream so unloadCachedRecognizer()
            // on model deletion or service destruction can NEVER free the native JNI object mid-decode!
            val (rawText, rawLang) = synchronized(recognizerLock) {
                val recognizer = getOrCreateRecognizerLocked(dataDir, modelId, hotwordsCsv)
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
