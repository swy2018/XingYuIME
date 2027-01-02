package com.xingyuime.android

import android.Manifest
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.provider.Settings
import android.text.Editable
import android.text.InputType
import android.text.TextUtils
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.Switch
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.Lifecycle
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.net.URI
import java.net.URL
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.CancellationException
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import javax.net.ssl.HttpsURLConnection

/**
 * Commercial-grade Material Settings & Account Center for 星语输入法 (Android).
 * - One-tap IME enablement & switcher wizard
 * - Quanpin + all 8 Shuangpin schemes + Fuzzy Pinyin + Trilingual JP/TW preferences
 * - 13-skin live visual gallery powered directly by Rust FFI
 * - Opt-in AI mixed-language endpoint & live health test
 * - Multi-device Sync User Center with permanent account deletion (Guideline 5.1.1(v) parity)
 * - Zero telemetry & Apache-2.0 open-source privacy declaration
 */
class MainActivity : AppCompatActivity() {

    private var nativeHandle: Long = 0L
    private var coreInitPending: Boolean = true
    private var settingsJson: JSONObject = JSONObject()
    private var settingsAccountKey: String? = null
    private var settingsOpGen: Long = 0L
    // R6-06 + R7-10: Use process-wide `XingYuCoreHolder.coreIoCommitSeq` so screen rotation during
    // an in-flight E2EE sync or settings save preserves monotonic ordering across Activity recreation!
    private var uiAppliedCoreIoSeq: Long = 0L
    private var lastObservedE2eeEventSeq: Long = 0L
    private var myE2eeListener: ((Boolean, String?, XingYuCoreHolder.E2eeCompletionEvent?) -> Unit)? = null
    private var builtinSkins: List<SkinPresetItem> = emptyList()
    private var extraDictsCache: JSONArray? = null
    private var extraDictsLoading: Boolean = false
    private var extraDictsContainer: LinearLayout? = null
    private var extraDictStatusTv: TextView? = null
    private var lastRenderedDictBatchBusy: Boolean = false
    private val dictBatchStateListener: (JSONArray?) -> Unit = { refreshed ->
        runOnUiThread {
            if (isFinishing || isDestroyed) return@runOnUiThread
            if (refreshed != null) {
                extraDictsCache = refreshed
            }
            if (activeTab == 0) {
                extraDictsContainer?.let { populateExtraDictsCard(it) }
            }
        }
    }
    private val busyExtraDictIds: MutableSet<String> = mutableSetOf()
    private val selectedExtraDictIds: MutableSet<String> = mutableSetOf()
    private var lastExtraDictStatusText: String = ""
    private var activeAutoUpdateDialog: AlertDialog? = null
    private var activeAutoUpdateCancelFlag: AtomicBoolean? = null
    private var dismissedAutoUpdateVersion: String? = null
    private var notifPermRequestedOnce: Boolean = false
    private var lastObservedNotifPermGranted: Boolean = true
    private var legacyMobileAiDirCount: Int = 0
    private var legacyMobileAiBytes: Long = 0L
    private var legacyMobileAiCleaning: Boolean = false
    private var legacyMobileAiScanned: Boolean = false
    private var legacyMobileAiStatusText: String = ""
    private var voiceStatusCardContainer: LinearLayout? = null
    private var legacyMobileAiCacheContainer: LinearLayout? = null
    private var activePrefsCache: JSONArray? = null
    private var activePrefsLoading: Boolean = false
    private var activePrefsContainer: LinearLayout? = null
    private var evoStatsTv: TextView? = null
    private var backupStatusTv: TextView? = null
    private var mainScrollView: ScrollView? = null
    private var sandboxEditText: EditText? = null
    private var sandboxDraftText: String = ""
    private var lastRenderedTab: Int = -1
    private val backupExportLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/json")
    ) { uri ->
        if (uri != null) exportPersonalBackupToUri(uri)
    }
    private val backupImportLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) importPersonalBackupFromUri(uri)
    }
    // AND04: Sticky flag ensuring Tab 0 & extraDictsCache refresh even if a regular settings save preempts reloadDataAsync!
    private var needsExtraDictUiRefresh: Boolean = false
    private var myCustomImportListener: ((CustomImportEvent) -> Unit)? = null
    private val customDictPicker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) {
            synchronized(customImportLock) {
                pendingImportQueue.addLast(PendingImportReq(UUID.randomUUID().toString(), uri))
            }
            if (nativeHandle == 0L) {
                toast("引擎正在初始化，稍后将自动继续导入词库…")
            } else {
                startPendingCustomDictImportIfAny()
            }
        }
    }
    private var activeTab: Int = 0
    // AND01: Use process-wide XingYuCoreHolder.coreIo / scheduledUpdateExecutor / appUpdateExecutor
    // so Activity destruction/recreation NEVER orphans flags or throws RejectedExecutionException!
    private var cachedAppVersion: String = "1.4.9"
    private var cachedOfficialSigned: Boolean = false
    private var imeStatusSubtitle: TextView? = null
    private var enableImeBtn: Button? = null
    private var switchImeBtn: Button? = null
    private var migrateCardView: View? = null
    private var migrateMergeBtn: TextView? = null
    private var migrateDetachBtn: TextView? = null
    private var migrateStatusTv: TextView? = null
    private var myLegacyMigrateListener: ((LegacyMigrateOutcome) -> Unit)? = null
    private var inFlightMigrateReloadSeq: Long = 0L
    private var aiOpInFlight: Boolean = false

    private data class LegacyMigrateOutcome(
        val seq: Long,
        val merge: Boolean,
        val ok: Boolean,
        val errStr: String,
    )

    private data class PendingImportReq(
        val reqId: String,
        val uri: Uri,
    )

    private data class CustomImportEvent(
        val seq: Long,
        val ok: Boolean,
        val statusText: String,
        val toastText: String,
        val refreshed: JSONArray?,
        val needsUiRefresh: Boolean,
    )

    companion object {
        // AND03: Process-wide lock prevents concurrent APK downloads across Activity recreation
        private val updateDownloadLock = Any()
        // AND05: Process-wide deferred manual APK install surviving pause/background & Activity recreation
        @Volatile private var pendingManualApkInstall: Pair<AndroidUpdateInfo, File>? = null
        @Volatile private var activeResumedActivityRef: java.lang.ref.WeakReference<MainActivity>? = null
        // AND06: Allowlist matching Rust `cleanup_legacy_mobile_ai_models` (`voice_asr/models/<id>` + `voice_asr/downloads/*`)
        private val legacyMobileAiModelIds = listOf(
            "ai_sensevoice",
            "ai_qwen3_0_6b_onnx",
            "ai_qwen3_0_6b_gguf",
            "ai_qwen3_1_7b_gguf",
        )
        private val legacyMobileAiDownloadBaseNames = listOf(
            "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2",
            "sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25.tar.bz2",
            "Qwen3-ASR-0.6B-Q8_0.gguf",
            "mmproj-Qwen3-ASR-0.6B-Q8_0.gguf",
            "Qwen3-ASR-1.7B-Q8_0.gguf",
            "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
        )
        // AND02A/B/C/D: Process-wide SAF I/O executor, FIFO request queue with UUIDs,
        // and SharedPreferences-persisted completion set prevent lost picks & cross-process-death replays!
        private val safIoExecutor = Executors.newSingleThreadExecutor()
        private val customImportLock = Any()
        private val pendingImportQueue = ArrayDeque<PendingImportReq>()
        private val submittedOrDoneImportReqIds = HashSet<String>()
        @Volatile private var activeImportReqId: String? = null
        private var customImportSeq: Long = 0L
        @Volatile private var pendingCustomImportEvent: CustomImportEvent? = null
        @Volatile private var activeCustomImportListener: ((CustomImportEvent) -> Unit)? = null
        private const val PREFS_CUSTOM_IMPORT = "xingyu_custom_import_state"
        private const val KEY_DONE_IMPORT_IDS = "done_import_req_ids"
        private const val KEY_PENDING_CUSTOM_IMPORT_REQS = "pending_custom_import_reqs"

        private fun loadPersistedDoneImportIds(ctx: android.content.Context): MutableList<String> {
            val raw = ctx.getSharedPreferences(PREFS_CUSTOM_IMPORT, android.content.Context.MODE_PRIVATE)
                .getString(KEY_DONE_IMPORT_IDS, null) ?: return mutableListOf()
            val arr = runCatching { JSONArray(raw) }.getOrNull() ?: return mutableListOf()
            val out = mutableListOf<String>()
            for (i in 0 until arr.length()) {
                val id = arr.optString(i)
                if (id.isNotBlank()) out.add(id)
            }
            return out
        }

        private fun persistDoneImportId(ctx: android.content.Context, reqId: String): Boolean {
            val list = loadPersistedDoneImportIds(ctx)
            if (reqId !in list) {
                list.add(reqId)
                while (list.size > 64) list.removeAt(0)
                val arr = JSONArray()
                for (id in list) arr.put(id)
                return ctx.getSharedPreferences(PREFS_CUSTOM_IMPORT, android.content.Context.MODE_PRIVATE)
                    .edit()
                    .putString(KEY_DONE_IMPORT_IDS, arr.toString())
                    .commit()
            }
            return true
        }
        // AND14a: Process-wide migration state + sequence-guarded pending result survive tab switches & Activity recreation
        private val legacyMigrationLock = Any()
        @Volatile private var legacyMigrationInFlight: Boolean = false
        private var legacyMigrationSeq: Long = 0L
        @Volatile private var pendingLegacyMigrateResult: LegacyMigrateOutcome? = null
        @Volatile private var activeLegacyMigrateListener: ((LegacyMigrateOutcome) -> Unit)? = null
        // Public SHA-256 fingerprint of the official persistent Android release signing certificate
        private const val OFFICIAL_RELEASE_CERT_SHA256 =
            "6cc1079e4c45ebd68aeca20f211674e59cb802d797a297e3e7ffdfa6e39624bc"
        // R4-03: Process-wide dedicated single-thread executor for slow E2EE network I/O so revoking
        // consent on `coreIo` is NEVER blocked AND no thread leaks across Activity recreation!
        private val e2eeNetExecutor = java.util.concurrent.Executors.newSingleThreadExecutor()
    }

    @Volatile private var cachedUpdate: AndroidUpdateInfo? = null
    private val updateBusy: Boolean get() = XingYuCoreHolder.appUpdateBusy.get()
    @Volatile private var updateProgressPct: Int = -1
    @Volatile private var updateProgressDetail: String = ""
    private var activeE2eeModeButtons: List<Button> = emptyList()
    private var activeE2eeStatusTv: TextView? = null
    private var activeUpdateStatusTv: TextView? = null
    private var activeUpdateProgressBar: ProgressBar? = null
    private var activeUpdateProgressTv: TextView? = null
    private var updateStatusMessage: String = ""
    private var activeVoiceStatusTv: TextView? = null
    private var activeVoiceProgressBar: ProgressBar? = null
    private var activeVoiceCancelBtn: Button? = null
    private var myVoiceUiListener: ((XingYuCoreHolder.VoiceDeployUiEvent) -> Unit)? = null
    private val micPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            toast(if (granted) "已授予麦克风权限，可在键盘中点击麦克风开始听写" else "未授予麦克风权限，语音听写不可用")
            if (activeTab == 2) {
                voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
            }
        }
    private val notificationPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            lastObservedNotifPermGranted = hasPostNotificationsPermission()
            toast(if (granted) "已开启软件更新提醒通知" else "未开启通知权限，发现新版本时仍可在应用内查看")
            if (activeTab == 3) renderActiveTab()
        }

    private lateinit var contentContainer: LinearLayout
    private lateinit var tabRow: LinearLayout

    private val shuangpinSchemes = listOf(
        "xiaohe" to "小鹤双拼",
        "ziranma" to "自然码",
        "sogou" to "搜狗双拼",
        "ms" to "微软双拼",
        "abc" to "智能 ABC",
        "ziguang" to "紫光双拼",
        "pyjj" to "拼音加加",
        "gb" to "国标双拼",
    )

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // AND02A/C/D: Restore ONLY unsubmitted/unfinished pending import requests by persisted UUID
        // so requests that completed before process death NEVER replay from a stale Bundle!
        savedInstanceState?.getString(KEY_PENDING_CUSTOM_IMPORT_REQS)?.takeIf { it.isNotBlank() }?.let { raw ->
            runCatching { JSONArray(raw) }.getOrNull()?.let { arr ->
                val persistedDone = loadPersistedDoneImportIds(applicationContext).toHashSet()
                synchronized(customImportLock) {
                    submittedOrDoneImportReqIds.addAll(persistedDone)
                    for (i in 0 until arr.length()) {
                        val obj = arr.optJSONObject(i) ?: continue
                        val reqId = obj.optString("id").takeIf { it.isNotBlank() } ?: continue
                        val uriStr = obj.optString("uri").takeIf { it.isNotBlank() } ?: continue
                        val alreadyKnown = reqId in submittedOrDoneImportReqIds
                            || reqId == activeImportReqId
                            || pendingImportQueue.any { it.reqId == reqId }
                        if (!alreadyKnown) {
                            pendingImportQueue.addLast(PendingImportReq(reqId, Uri.parse(uriStr)))
                        }
                    }
                }
            }
        }
        cachedAppVersion = computeAppVersion()
        cachedOfficialSigned = computeOfficialReleaseSigned()
        // R7-10 + R8-09: Subscribe recreated Activity to process-wide E2EE sync state & completion events!
        // While `coreInitPending` / `settingsAccountKey == null`, leave `event` unconsumed so `finishInitOnUi`
        // replays it deterministically AFTER binding the initial snapshot's commit sequence and account!
        val e2eeCb: (Boolean, String?, XingYuCoreHolder.E2eeCompletionEvent?) -> Unit = { busy, status, event ->
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                activeE2eeModeButtons.forEach {
                    it.isEnabled = !busy
                    it.alpha = if (busy) 0.5f else 1.0f
                }
                if (status != null) {
                    activeE2eeStatusTv?.text = status
                }
                if (event != null && !coreInitPending && settingsAccountKey != null && event.seq > lastObservedE2eeEventSeq) {
                    applyE2eeCompletionEventOnUi(event)
                }
            }
        }
        myE2eeListener = e2eeCb
        XingYuCoreHolder.setE2eeListener(e2eeCb)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(colorPageBg())
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }

        // Top App Bar
        val header = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor("#1E293B"))
            setPadding(dp(18), dp(20), dp(18), dp(14))
        }
        // AND-P1-05: Respect API 35/36 edge-to-edge status bar inset
        ViewCompat.setOnApplyWindowInsetsListener(header) { v, insets ->
            val top = insets.getInsets(WindowInsetsCompat.Type.statusBars()).top
            v.setPadding(dp(18), dp(20) + top, dp(18), dp(14))
            insets
        }
        header.addView(TextView(this).apply {
            text = "星语输入法"
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            setTextColor(Color.WHITE)
        })
        header.addView(TextView(this).apply {
            text = "中 · 英 · 日三语输入法"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(0, dp(3), 0, 0)
        })
        root.addView(header)

        // Navigation Tabs
        tabRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setBackgroundColor(colorTabBarBg())
            setPadding(dp(6), dp(6), dp(6), dp(6))
            elevation = dp(2).toFloat()
        }
        root.addView(tabRow)

        val scroll = ScrollView(this).apply {
            clipToPadding = false
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }
        mainScrollView = scroll
        contentContainer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(14), dp(14), dp(28))
        }
        ViewCompat.setOnApplyWindowInsetsListener(contentContainer) { v, insets ->
            val bottom = insets.getInsets(WindowInsetsCompat.Type.navigationBars() or WindowInsetsCompat.Type.ime()).bottom
            v.setPadding(dp(14), dp(14), dp(14), dp(28) + bottom)
            insets
        }
        scroll.addView(contentContainer)
        root.addView(scroll)

        setContentView(root)
        renderTabs()
        renderActiveTab()

        // Stage bundled Track A voice models (base_zh / base_en / base_ja) off UI thread on startup.
        val voiceStageCtx = applicationContext
        XingYuCoreHolder.voiceModelExecutor.execute {
            val copied = AndroidVoiceEngine.ensureBuiltinVoiceModelsStaged(
                voiceStageCtx,
                XingYuCoreHolder.dataDir(voiceStageCtx),
            )
            if (copied) {
                runOnUiThread {
                    if (!isFinishing && !isDestroyed && activeTab == 2) {
                        // AND04: Refresh ONLY the dedicated voice controls sub-container so unsaved AI/Relay drafts are never wiped!
                        voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
                    }
                }
            }
        }
        refreshLegacyMobileAiCacheAsync()

        // AND07 + AND44: Load JNI + open core off UI thread; if the shared core handle is already open,
        // read initial settings/skins on an independent thread so Settings never stalls behind a queued dict download!
        val appCtx = applicationContext
        val initTask = Runnable {
            val h = XingYuCoreHolder.ensureOpen(appCtx)
            var sJson = JSONObject()
            var acctKey: String? = null
            var initCommitSeq = XingYuCoreHolder.coreIoCommitSeq.get()
            var consistent = (h == 0L)
            if (h != 0L) {
                // AND13b + R8-09: Verify non-null session identity AND monotonic commit sequence before/after read!
                for (attempt in 0 until 3) {
                    val seqBefore = XingYuCoreHolder.coreIoCommitSeq.get()
                    val acctBefore = XingYuCoreHolder.accountSessionKey(h)
                    val readSettings = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrElse { JSONObject() }
                    val acctAfter = XingYuCoreHolder.accountSessionKey(h)
                    val seqAfter = XingYuCoreHolder.coreIoCommitSeq.get()
                    if (acctBefore != null && acctBefore == acctAfter && seqBefore == seqAfter) {
                        sJson = readSettings
                        acctKey = acctAfter
                        initCommitSeq = seqAfter
                        consistent = true
                        break
                    }
                }
            }
            fun finishInitOnUi(handle: Long, json: JSONObject, acct: String?, initSeq: Long, skins: List<SkinPresetItem>) {
                runOnUiThread {
                    if (isFinishing || isDestroyed) return@runOnUiThread
                    nativeHandle = handle
                    coreInitPending = false
                    if (initSeq >= uiAppliedCoreIoSeq) {
                        uiAppliedCoreIoSeq = initSeq
                        settingsJson = json
                    }
                    settingsAccountKey = acct
                    builtinSkins = skins
                    // R8-09: Deterministically replay any newer process-wide E2EE completion event whose
                    // commitSeq exceeded this init read so old init snapshots NEVER overwrite a newer sync!
                    XingYuCoreHolder.latestE2eeEvent?.let { ev ->
                        if (ev.seq > uiAppliedCoreIoSeq && ev.seq > lastObservedE2eeEventSeq) {
                            applyE2eeCompletionEventOnUi(ev)
                        }
                    }
                    // AND13b-1: Bind migration outcome listener on BOTH init branches independent of activeTab,
                    // and replay any buffered success/account_changed outcome immediately on non-Tab-0 tabs
                    // (while keeping failure outcomes buffered for Tab 0's migration card)!
                    val pendingMigrate = ensureLegacyMigrateListenerRegistered()
                    renderActiveTab()
                    refreshExtraDictsAsync()
                    // AND02: Bind process-wide custom-import listener, replay any completed event, and resume pending URI!
                    bindCustomImportListenerAndReplay()
                    if (handle != 0L) {
                        startPendingCustomDictImportIfAny()
                        window?.decorView?.post { consumePendingInstallOrRunScheduledUpdates() }
                    }
                    if (activeTab != 0 && pendingMigrate != null &&
                        (pendingMigrate.ok || pendingMigrate.errStr == "no_legacy_session" || pendingMigrate.errStr == "account_changed")
                    ) {
                        applyLegacyMigrateOutcomeOnUi(pendingMigrate)
                    }
                }
            }
            if (!consistent && h != 0L) {
                // Fall back to serial coreIo to obtain an atomic post-migration snapshot
                XingYuCoreHolder.coreIo.execute {
                    val safeJson = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrElse { JSONObject() }
                    val safeAcct = XingYuCoreHolder.accountSessionKey(h)
                    val safeSeq = XingYuCoreHolder.coreIoCommitSeq.get()
                    val skins = XingYuCoreHolder.getBuiltinSkinsSafe()
                    finishInitOnUi(h, safeJson, safeAcct, safeSeq, skins)
                }
                return@Runnable
            }
            val skins = XingYuCoreHolder.getBuiltinSkinsSafe()
            finishInitOnUi(h, sJson, acctKey, initCommitSeq, skins)
        }
        if (XingYuCoreHolder.existingHandle() != 0L) {
            Thread(initTask, "XingYuSettingsInit").start()
        } else {
            XingYuCoreHolder.coreIo.execute(initTask)
        }
    }

    private fun applyE2eeCompletionEventOnUi(event: XingYuCoreHolder.E2eeCompletionEvent) {
        if (event.seq <= lastObservedE2eeEventSeq) return
        lastObservedE2eeEventSeq = event.seq
        if (event.refreshedSettings != null &&
            (event.accountKey == null || event.accountKey == settingsAccountKey) &&
            event.seq > uiAppliedCoreIoSeq
        ) {
            uiAppliedCoreIoSeq = maxOf(uiAppliedCoreIoSeq, event.seq)
            settingsJson = event.refreshedSettings
        }
        if (event.isSync) {
            if (event.ok) {
                extraDictsCache = null
                activePrefsCache = null
                renderActiveTab()
                refreshExtraDictsAsync()
                toast("✅ ${event.message}")
            } else if (event.committed) {
                extraDictsCache = null
                activePrefsCache = null
                activeE2eeStatusTv?.text = "⚠️ ${event.message}"
                renderActiveTab()
                refreshExtraDictsAsync()
            } else {
                activeE2eeStatusTv?.text = "❌ ${event.message}"
            }
        } else {
            activeE2eeStatusTv?.text = if (event.ok) "✅ ${event.message}" else "❌ ${event.message}"
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        val arr = JSONArray()
        synchronized(customImportLock) {
            for (req in pendingImportQueue) {
                arr.put(JSONObject().put("id", req.reqId).put("uri", req.uri.toString()))
            }
        }
        if (arr.length() > 0) {
            outState.putString(KEY_PENDING_CUSTOM_IMPORT_REQS, arr.toString())
        }
    }

    override fun onStart() {
        super.onStart()
        // AND03: Subscribe to process-level dict batch completion events (covers IME-triggered & rotated batches).
        XingYuCoreHolder.addDictBatchListener(dictBatchStateListener)
        val busyNow = XingYuCoreHolder.dictBatchBusy.get()
        if (lastRenderedDictBatchBusy && !busyNow) {
            refreshExtraDictsAsync()
        }
        if (activeTab == 0 && extraDictsContainer != null && lastRenderedDictBatchBusy != busyNow) {
            extraDictsContainer?.let { populateExtraDictsCard(it) }
        }
    }

    override fun onStop() {
        XingYuCoreHolder.removeDictBatchListener(dictBatchStateListener)
        super.onStop()
    }

    override fun onResume() {
        super.onResume()
        activeResumedActivityRef = java.lang.ref.WeakReference(this)
        // AND-P1-06: Only refresh IME enabled status banner on resume so user EditText inputs are never wiped!
        updateImeStatusBanner()
        val notifNow = hasPostNotificationsPermission()
        if (notifNow != lastObservedNotifPermGranted) {
            lastObservedNotifPermGranted = notifNow
            if (activeTab == 3) renderActiveTab()
        }
        // AND05: Inside onResume(), lifecycle.currentState may still be STARTED until ReportFragment/onPostResume finishes.
        // Post consumption to decorView so RESUMED state is verified cleanly and pendingManualApkInstall ALWAYS resumes
        // even when auto_update_app is turned OFF!
        window?.decorView?.post {
            consumePendingInstallOrRunScheduledUpdates()
        }
    }

    private fun consumePendingInstallOrRunScheduledUpdates() {
        if (isFinishing || isDestroyed || !lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) return
        val deferredManual = pendingManualApkInstall
        if (deferredManual != null) {
            pendingManualApkInstall = null
            val (info, apkFile) = deferredManual
            if (apkFile.isFile) {
                dismissedAutoUpdateVersion = info.latestVersion
                XingYuCoreHolder.clearPendingAppUpdate(applicationContext)
                updateStatusMessage = "安装包校验通过，正在打开系统安装程序…"
                if (activeTab == 3) renderActiveTab()
                launchVerifiedApkInstall(apkFile)
                return
            }
        }
        if (nativeHandle != 0L) {
            runScheduledAutoUpdatesIfDue()
        }
    }

    override fun onPause() {
        if (activeResumedActivityRef?.get() === this) {
            activeResumedActivityRef = null
        }
        super.onPause()
    }

    override fun onDestroy() {
        activeAutoUpdateCancelFlag?.set(true)
        activeAutoUpdateCancelFlag = null
        runCatching { activeAutoUpdateDialog?.dismiss() }
        activeAutoUpdateDialog = null
        extraDictsContainer = null
        voiceStatusCardContainer = null
        legacyMobileAiCacheContainer = null
        migrateCardView = null
        migrateMergeBtn = null
        migrateDetachBtn = null
        migrateStatusTv = null
        synchronized(legacyMigrationLock) {
            // AND14a: Match listener identity before unregistering so an older dying Activity never clears a newer instance!
            if (myLegacyMigrateListener != null && activeLegacyMigrateListener === myLegacyMigrateListener) {
                activeLegacyMigrateListener = null
            }
        }
        myLegacyMigrateListener = null
        synchronized(customImportLock) {
            if (myCustomImportListener != null && activeCustomImportListener === myCustomImportListener) {
                activeCustomImportListener = null
            }
        }
        myCustomImportListener = null
        XingYuCoreHolder.clearE2eeListener(myE2eeListener)
        myE2eeListener = null
        // B03: Detach ONLY this Activity's voice UI listener; process-wide XingYuCoreHolder continues
        // handling any queued cancel / non-zero task_id abort cleanly even after MainActivity finishes!
        XingYuCoreHolder.clearVoiceUiListener(myVoiceUiListener)
        myVoiceUiListener = null
        activeVoiceStatusTv = null
        activeVoiceProgressBar = null
        activeVoiceCancelBtn = null
        super.onDestroy()
    }

    private fun reloadDataAsync(onDone: ((Boolean) -> Unit)? = null) {
        val h = nativeHandle
        if (h == 0L) {
            onDone?.invoke(false)
            return
        }
        val reqGen = ++settingsOpGen
        XingYuCoreHolder.coreIo.execute {
            val sJson = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrNull()
            val acctKey = XingYuCoreHolder.accountSessionKey(h)
            // AND14a: Capture legacyMigrationSeq on serial coreIo AFTER reading snapshot so a pre-migration
            // reload callback can NEVER mistakenly consume a later migration outcome!
            val observedMigrateSeq = synchronized(legacyMigrationLock) { legacyMigrationSeq }
            val reloadSeq = XingYuCoreHolder.coreIoCommitSeq.incrementAndGet()
            val skins = XingYuCoreHolder.getBuiltinSkinsSafe()
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                val applied = (reqGen == settingsOpGen && sJson != null && acctKey != null)
                if (applied) {
                    uiAppliedCoreIoSeq = maxOf(uiAppliedCoreIoSeq, reloadSeq)
                    settingsJson = sJson!!
                    settingsAccountKey = acctKey
                    if (needsExtraDictUiRefresh) {
                        needsExtraDictUiRefresh = false
                        extraDictsCache = null
                        refreshExtraDictsAsync()
                        if (activeTab == 0) {
                            renderActiveTab()
                        }
                    }
                }
                builtinSkins = skins
                onDone?.invoke(applied)
                // AND14a: Only finalize a buffered successful migration outcome when this snapshot was read
                // strictly AFTER that migration completed on coreIo!
                if (applied) {
                    val pending = synchronized(legacyMigrationLock) { pendingLegacyMigrateResult }
                    if (pending != null &&
                        observedMigrateSeq >= pending.seq &&
                        (pending.ok || pending.errStr == "no_legacy_session" || pending.errStr == "account_changed")
                    ) {
                        finalizeAppliedLegacyMigrateSuccess(pending)
                    }
                }
            }
        }
    }

    private fun refreshExtraDictsAsync() {
        val h = nativeHandle
        if (h == 0L || extraDictsLoading) return
        extraDictsLoading = true
        XingYuCoreHolder.coreIo.execute {
            val arr = runCatching { JSONArray(XingYuNative.listExtraDictsJson(h)) }.getOrElse { JSONArray() }
            runOnUiThread {
                extraDictsLoading = false
                if (isFinishing || isDestroyed) return@runOnUiThread
                extraDictsCache = arr
                // AND15: Update ONLY the extra-dicts card container instead of rebuilding Tab 0 (keeps EditText & focus intact!)
                if (activeTab == 0) {
                    extraDictsContainer?.let { populateExtraDictsCard(it) }
                }
            }
        }
    }

    /**
     * AND01 + AND05 + AND06 + AND17 + AND19: Merges ONLY the requested delta onto the latest settings JSON inside
     * process-wide serial `XingYuCoreHolder.coreIo`, validates account session scope before writing,
     * tracks per-field consent save failures, rolls back local UI state authoritatively on failure,
     * and broadcasts IME reload unconditionally on success even if MainActivity has already closed.
     */
    private fun saveSettingsPatch(
        toastMsg: String? = null,
        consentField: String? = null,
        aiRevokeGenAtEnqueue: Long? = null,
        voiceRemoteRevokeGenAtEnqueue: Long? = null,
        onDone: ((Boolean) -> Unit)? = null,
        patch: (JSONObject) -> Unit,
    ) {
        val h = nativeHandle
        if (h == 0L) {
            toast("核心引擎未加载")
            onDone?.invoke(false)
            return
        }
        val expectedAcct = settingsAccountKey
        if (expectedAcct == null) {
            toast("账号状态未就绪，正在刷新配置")
            reloadDataAsync { applied -> if (applied) renderActiveTab() }
            onDone?.invoke(false)
            return
        }
        val opGen = ++settingsOpGen
        val appCtx = applicationContext
        // Optimistically update local mirror for immediate UI feedback
        runCatching { patch(settingsJson) }
        XingYuCoreHolder.coreIo.execute {
            val liveAcct = XingYuCoreHolder.accountSessionKey(h)
            if (liveAcct == null || liveAcct != expectedAcct) {
                // AND13b-1: ONLY release aiRevokedPending when liveAcct is CONFIRMED switched to another real account!
                // When liveAcct == null (transient read error / unknown account state), keep fail-closed revocation active!
                if (consentField == "ai.enabled" && liveAcct != null) {
                    aiRevokeGenAtEnqueue?.let { XingYuCoreHolder.clearAiRevokedIfGenMatches(it) }
                }
                runOnUiThread {
                    if (isFinishing || isDestroyed) return@runOnUiThread
                    reloadDataAsync { applied -> if (applied) renderActiveTab() }
                    onDone?.invoke(false)
                }
                return@execute
            }
            val latest = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrNull()
            if (latest == null) {
                if (consentField != null) XingYuCoreHolder.failedConsentFields.add(consentField)
                val observedMigrateSeq = synchronized(legacyMigrationLock) { legacyMigrationSeq }
                runOnUiThread {
                    if (!isFinishing && !isDestroyed) {
                        toast("读取最新配置失败")
                        if (opGen == settingsOpGen) {
                            if (needsExtraDictUiRefresh) {
                                reloadDataAsync { applied -> if (applied && activeTab == 0) renderActiveTab() }
                            } else {
                                renderActiveTab()
                            }
                            dispatchPendingMigrateReloadIfObserved(observedMigrateSeq)
                        }
                    }
                    onDone?.invoke(false)
                }
                return@execute
            }
            val patchOk = runCatching {
                patch(latest)
                // Keep fixed core engine capabilities silently enabled in saved settings JSON without clearing.
                val inp = latest.optJSONObject("input") ?: JSONObject().also { latest.put("input", it) }
                inp.put("super_jianpin", true)
                inp.put("last_initial_enabled", true)
                inp.put("learn_freq", true)
                inp.put("learn_new_word", true)
                inp.put("brand_case_autocorrect", true)
            }.isSuccess
            val ok = patchOk && runCatching { XingYuNative.updateSettingsJson(h, latest.toString()) == 1 }.getOrDefault(false)
            val authoritativeAfter = if (ok) {
                if (consentField != null) XingYuCoreHolder.failedConsentFields.remove(consentField)
                if (consentField == "ai.enabled") {
                    val enabledNow = latest.optJSONObject("ai")?.optBoolean("enabled", false) == true
                    if (enabledNow) {
                        // AND13b: Only clear aiRevokedPending if no newer revocation occurred since this enable toggle!
                        aiRevokeGenAtEnqueue?.let { XingYuCoreHolder.clearAiRevokedIfGenMatches(it) }
                    } else {
                        XingYuCoreHolder.aiRevokedPending = true
                    }
                }
                // AND05: Always notify IME from process-wide coreIo regardless of Activity lifecycle!
                XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                // R304: Release remote-voice revocation gate ONLY AFTER settings committed on disk & broadcast to IME!
                voiceRemoteRevokeGenAtEnqueue?.let { XingYuCoreHolder.clearVoiceRemoteRevokedIfGenMatches(it) }
                latest
            } else {
                if (consentField != null) XingYuCoreHolder.failedConsentFields.add(consentField)
                runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrNull()
            }
            val observedMigrateSeq = synchronized(legacyMigrationLock) { legacyMigrationSeq }
            val commitSeq = XingYuCoreHolder.coreIoCommitSeq.incrementAndGet()
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                if (ok) {
                    if (authoritativeAfter != null && (opGen == settingsOpGen || commitSeq > uiAppliedCoreIoSeq)) {
                        uiAppliedCoreIoSeq = maxOf(uiAppliedCoreIoSeq, commitSeq)
                        settingsJson = authoritativeAfter
                        flushPendingExtraDictUiRefresh()
                    }
                    toastMsg?.let { toast(it) }
                } else {
                    if (opGen == settingsOpGen) {
                        if (authoritativeAfter != null) {
                            uiAppliedCoreIoSeq = maxOf(uiAppliedCoreIoSeq, commitSeq)
                            settingsJson = authoritativeAfter
                            val refreshedTab0 = flushPendingExtraDictUiRefresh()
                            if (!refreshedTab0) {
                                renderActiveTab()
                            }
                        } else if (needsExtraDictUiRefresh) {
                            reloadDataAsync { applied -> if (applied && activeTab == 0) renderActiveTab() }
                        }
                    }
                    toast("保存配置失败")
                }
                if (opGen == settingsOpGen) {
                    dispatchPendingMigrateReloadIfObserved(observedMigrateSeq)
                }
                onDone?.invoke(ok)
            }
        }
    }

    /// AND04: Shared extra-dict & Tab 0 refresh helper used on BOTH success and failure paths of
    /// `saveSettingsPatch` (as well as `reloadDataAsync`) when a regular save preempts post-import reload.
    private fun flushPendingExtraDictUiRefresh(): Boolean {
        if (!needsExtraDictUiRefresh) return false
        needsExtraDictUiRefresh = false
        extraDictsCache = null
        refreshExtraDictsAsync()
        if (activeTab == 0) {
            renderActiveTab()
            return true
        }
        return false
    }

    private fun dispatchPendingMigrateReloadIfObserved(observedMigrateSeq: Long) {
        val pending = synchronized(legacyMigrationLock) { pendingLegacyMigrateResult }
        if (pending != null &&
            observedMigrateSeq >= pending.seq &&
            (pending.ok || pending.errStr == "no_legacy_session" || pending.errStr == "account_changed")
        ) {
            applyLegacyMigrateOutcomeOnUi(pending)
        }
    }

    private fun updateImeStatusBanner() {
        val imm = getSystemService(INPUT_METHOD_SERVICE) as? InputMethodManager ?: return
        val enabled = runCatching { imm.enabledInputMethodList.any { it.packageName == packageName } }.getOrDefault(false)
        imeStatusSubtitle?.text = if (enabled) {
            "已在系统设置中启用星语输入法，点击下方即可切换为默认键盘。"
        } else {
            "在系统设置中启用并切换至星语输入法即可开始使用。"
        }
        enableImeBtn?.let { styleActionButton(it, primary = !enabled, danger = false) }
        switchImeBtn?.let { styleActionButton(it, primary = enabled, danger = false) }
    }

    private fun extractEndpointOrigin(rawUrl: String): String {
        val trimmed = rawUrl.trim()
        if (trimmed.isEmpty()) return ""
        return runCatching {
            val u = java.net.URI(trimmed)
            val scheme = (u.scheme ?: "").lowercase()
            val host = (u.host ?: "").lowercase()
            val port = if (u.port != -1) u.port else when (scheme) {
                "https" -> 443
                "http" -> 80
                else -> -1
            }
            if (scheme.isEmpty() || host.isEmpty()) trimmed.lowercase() else "$scheme://$host:$port"
        }.getOrElse { trimmed.lowercase() }
    }

    private fun extractBindableOrigin(rawUrl: String): String {
        val trimmed = rawUrl.trim()
        if (trimmed.isEmpty()) return ""
        return runCatching {
            val u = java.net.URI(trimmed)
            val scheme = (u.scheme ?: "").lowercase()
            val host = (u.host ?: "").lowercase()
            if ((scheme != "http" && scheme != "https") || host.isEmpty()) return@runCatching ""
            val port = if (u.port != -1) u.port else if (scheme == "https") 443 else 80
            "$scheme://$host:$port"
        }.getOrDefault("")
    }

    private fun extractEndpointSchemeHost(rawUrl: String): String {
        val trimmed = rawUrl.trim()
        if (trimmed.isEmpty()) return ""
        return runCatching {
            val u = java.net.URI(trimmed)
            val scheme = (u.scheme ?: "").lowercase()
            val host = (u.host ?: "").lowercase()
            if ((scheme != "http" && scheme != "https") || host.isEmpty()) "" else "$scheme://$host"
        }.getOrDefault("")
    }

    private fun renderTabs() {
        tabRow.removeAllViews()
        val titles = listOf("输入方案", "主题皮肤", "AI 与语音", "更新与关于")
        titles.forEachIndexed { idx, title ->
            val selected = idx == activeTab
            val tv = TextView(this).apply {
                text = title
                typeface = if (selected) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                setTextColor(if (selected) Color.WHITE else colorTextSecondary())
                gravity = Gravity.CENTER
                setPadding(dp(4), dp(8), dp(4), dp(8))
                background = roundedBox(
                    if (selected) Color.parseColor("#2563EB") else Color.TRANSPARENT,
                    Color.TRANSPARENT,
                    8f
                )
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f).apply {
                    setMargins(dp(2), 0, dp(2), 0)
                }
                setOnClickListener {
                    activeTab = idx
                    renderTabs()
                    renderActiveTab()
                }
            }
            tabRow.addView(tv)
        }
    }

    private fun renderActiveTab() {
        if (!::contentContainer.isInitialized) return
        val preserveScrollY = if (lastRenderedTab == activeTab) (mainScrollView?.scrollY ?: 0) else 0
        sandboxEditText?.text?.toString()?.let { sandboxDraftText = it }
        lastRenderedTab = activeTab
        imeStatusSubtitle = null
        enableImeBtn = null
        switchImeBtn = null
        extraDictsContainer = null
        voiceStatusCardContainer = null
        legacyMobileAiCacheContainer = null
        activePrefsContainer = null
        evoStatsTv = null
        backupStatusTv = null
        sandboxEditText = null
        activeE2eeModeButtons = emptyList()
        activeE2eeStatusTv = null
        activeUpdateStatusTv = null
        activeUpdateProgressBar = null
        activeUpdateProgressTv = null
        contentContainer.removeAllViews()
        if (coreInitPending && activeTab != 3) {
            val loadingCard = makeCard("星语输入法")
            loadingCard.addView(makeSubtitle("正在初始化本地核心引擎与词库配置…"))
            contentContainer.addView(loadingCard)
            return
        }
        if (nativeHandle == 0L && activeTab != 3) {
            val errCard = makeCard("核心引擎未就绪")
            errCard.addView(makeSubtitle(
                "输入引擎初始化失败，请重新安装官方版本。当前键盘仍可提供基础英文输入。"
            ))
            contentContainer.addView(errCard)
            return
        }
        when (activeTab) {
            0 -> renderInputTab()
            1 -> renderSkinsTab()
            2 -> renderAiTab()
            else -> renderPrivacyTab()
        }
        if (preserveScrollY > 0) {
            mainScrollView?.post { mainScrollView?.scrollTo(0, preserveScrollY) }
        } else {
            mainScrollView?.scrollTo(0, 0)
        }
    }

    // AND13a/b: Strict literal IP / localhost / .local transport validation (zero DNS on UI thread, zero prefix spoofing,
    // and disallow storing an API token without an explicit endpoint origin!).
    private fun validateAiEndpointTransport(rawUrl: String, rawToken: String): String? {
        val url = rawUrl.trim()
        val token = rawToken.trim()
        if (url.isEmpty()) {
            return if (token.isNotEmpty()) "请先填写接口地址，再保存 API 密钥" else null
        }
        val uri = runCatching { URI(url) }.getOrNull() ?: return "接口地址格式无效"
        val scheme = uri.scheme?.lowercase() ?: ""
        if (scheme != "http" && scheme != "https") return "接口地址仅支持 http:// 或 https:// 协议"
        val hostRaw = uri.host?.trim()?.trimStart('[')?.trimEnd(']') ?: ""
        if (hostRaw.isEmpty()) return "接口地址缺少主机名"
        if (scheme == "http" && token.isNotEmpty()) {
            val isLocalOrPrivate = isStrictPrivateOrLoopbackHost(hostRaw)
            if (!isLocalOrPrivate) {
                return "公网地址不支持通过明文 HTTP 发送 API 密钥，请改用 HTTPS 或清空密钥"
            }
        }
        return null
    }

    private fun isStrictPrivateOrLoopbackHost(hostRaw: String): Boolean {
        val h = hostRaw.trimEnd('.').lowercase()
        if (h == "localhost" || (h.length > 6 && h.endsWith(".local"))) return true
        // AND13a: Strict canonical ASCII decimal IPv4 octets 0..255 (reject multi-digit leading zeros to match WHATWG URL spec!)
        val v4Parts = h.split('.')
        if (v4Parts.size == 4 && v4Parts.all { part ->
                part.isNotEmpty() && part.length <= 3 &&
                    part.all { it in '0'..'9' } &&
                    (part.length == 1 || part[0] != '0')
            }
        ) {
            val octets = v4Parts.map { it.toIntOrNull() ?: return false }
            if (octets.any { it !in 0..255 }) return false
            val a = octets[0]
            val b = octets[1]
            return a == 127 || a == 10 || (a == 192 && b == 168) || (a == 172 && b in 16..31) || (a == 169 && b == 254)
        }
        // Strict literal IPv6 parsing (only when colon-separated hex/dot literal — zero DNS resolution!)
        if (h.contains(':') && h.all { it in '0'..'9' || it in 'a'..'f' || it == ':' || it == '.' }) {
            val addr = runCatching { java.net.InetAddress.getByName(h) }.getOrNull() ?: return false
            val bytes = addr.address
            if (addr.isLoopbackAddress || addr.isLinkLocalAddress || addr.isSiteLocalAddress) return true
            if (bytes.size == 16) {
                val first = bytes[0].toInt() and 0xFF
                if ((first and 0xFE) == 0xFC) return true // IPv6 ULA fc00::/7
            }
            if (bytes.size == 4) {
                val a = bytes[0].toInt() and 0xFF
                val b = bytes[1].toInt() and 0xFF
                return a == 127 || a == 10 || (a == 192 && b == 168) || (a == 172 && b in 16..31) || (a == 169 && b == 254)
            }
        }
        return false
    }

    private fun updateMigrateCardUi(enabled: Boolean, statusText: String? = null) {
        migrateMergeBtn?.let {
            it.isEnabled = enabled
            it.alpha = if (enabled) 1f else 0.5f
        }
        migrateDetachBtn?.let {
            it.isEnabled = enabled
            it.alpha = if (enabled) 1f else 0.5f
        }
        if (statusText != null) {
            migrateStatusTv?.text = statusText
        }
    }

    private fun finalizeAppliedLegacyMigrateSuccess(outcome: LegacyMigrateOutcome) {
        if (isFinishing || isDestroyed) return
        val claimed = synchronized(legacyMigrationLock) {
            if (pendingLegacyMigrateResult?.seq == outcome.seq) {
                pendingLegacyMigrateResult = null
                true
            } else {
                false
            }
        }
        if (!claimed) return
        toast(
            when {
                outcome.errStr == "account_changed" -> "账号状态已变更，已取消旧会话操作并刷新配置"
                outcome.errStr == "no_legacy_session" -> "旧会话已处理，无需重复操作"
                outcome.merge -> "已合并旧账号词库至本机并解绑"
                else -> "已解绑旧账号并切回原本地词库"
            }
        )
        migrateCardView?.let { cardView ->
            (cardView.parent as? ViewGroup)?.removeView(cardView)
        }
        migrateCardView = null
        migrateMergeBtn = null
        migrateDetachBtn = null
        migrateStatusTv = null
        // AND13b: Rebuild active tab cleanly on account_changed (re-renders migration card if another legacy
        // session exists, or refreshes AI tab if user switched to Tab 2 during migration!)
        if (outcome.errStr == "account_changed" || activeTab == 2) {
            renderActiveTab()
        }
    }

    private fun applyLegacyMigrateOutcomeOnUi(outcome: LegacyMigrateOutcome) {
        runOnUiThread {
            if (isFinishing || isDestroyed) return@runOnUiThread
            val stillPending = synchronized(legacyMigrationLock) {
                pendingLegacyMigrateResult?.seq == outcome.seq
            }
            if (!stillPending) return@runOnUiThread
            if (outcome.ok || outcome.errStr == "no_legacy_session" || outcome.errStr == "account_changed") {
                if (inFlightMigrateReloadSeq == outcome.seq) return@runOnUiThread
                inFlightMigrateReloadSeq = outcome.seq
                reloadDataAsync { applied ->
                    if (inFlightMigrateReloadSeq == outcome.seq) {
                        inFlightMigrateReloadSeq = 0L
                    }
                    if (isFinishing || isDestroyed || !applied) return@reloadDataAsync
                    // AND14a: Clear pending result ONLY AFTER reloadDataAsync actually applied authoritative state!
                    finalizeAppliedLegacyMigrateSuccess(outcome)
                }
            } else {
                // AND14a + AND13b-1: Consume failure ONLY when the migration card is actively visible on Tab 0;
                // otherwise keep pendingLegacyMigrateResult buffered for Tab 0, AND re-render AI tab if active
                // so Tab 2 immediately exits the disabled "迁移中" state!
                val cardVisible = activeTab == 0 && migrateCardView != null && migrateCardView?.isAttachedToWindow == true
                if (!cardVisible) {
                    if (activeTab == 2) {
                        renderActiveTab()
                    }
                    return@runOnUiThread
                }
                val claimed = synchronized(legacyMigrationLock) {
                    if (pendingLegacyMigrateResult?.seq == outcome.seq) {
                        pendingLegacyMigrateResult = null
                        true
                    } else {
                        false
                    }
                }
                if (!claimed) return@runOnUiThread
                updateMigrateCardUi(true, "❌ 处理旧会话失败：${outcome.errStr.ifBlank { "请重试" }}")
            }
        }
    }

    private fun ensureLegacyMigrateListenerRegistered(): LegacyMigrateOutcome? {
        val listener = myLegacyMigrateListener ?: { outcome: LegacyMigrateOutcome ->
            applyLegacyMigrateOutcomeOnUi(outcome)
        }.also { myLegacyMigrateListener = it }
        return synchronized(legacyMigrationLock) {
            activeLegacyMigrateListener = listener
            pendingLegacyMigrateResult
        }
    }

    private fun renderLegacySessionMigrationCardIfNeeded() {
        val h = nativeHandle
        if (h == 0L) return
        // AND14a + AND13b-1: Always ensure listener is bound & replay any buffered migration result BEFORE
        // checking logged_in, because a completed migration during Activity recreation already cleared logged_in!
        val replayResult = ensureLegacyMigrateListenerRegistered()
        val cardAcctKey = XingYuCoreHolder.accountSessionKey(h)
        val sess = runCatching { JSONObject(XingYuNative.getSessionJson(h)) }.getOrNull()
        if (cardAcctKey == null || cardAcctKey == "local" || sess == null || sess.opt("logged_in") != true) {
            replayResult?.let { applyLegacyMigrateOutcomeOnUi(it) }
            return
        }
        val username = (sess.optJSONObject("user")?.opt("username") as? String)?.ifBlank { "旧账号" } ?: "旧账号"
        val card = makeCard("旧版账号数据迁移（$username）")
        card.addView(makeSubtitle(
            "检测到旧版账号本地词库。您可将旧词库合并至本机，或仅解除绑定并切回本地词库。"
        ))
        val statusTv = makeSubtitle("")
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, 0)
        }

        fun runMigrate(merge: Boolean) {
            val bufferedPending: LegacyMigrateOutcome?
            synchronized(legacyMigrationLock) {
                if (legacyMigrationInFlight) return
                bufferedPending = pendingLegacyMigrateResult
                if (bufferedPending == null) {
                    if (settingsAccountKey == null || settingsAccountKey != cardAcctKey) {
                        // Do not mark in-flight when account key is unknown or already changed
                    } else {
                        legacyMigrationInFlight = true
                    }
                }
            }
            if (bufferedPending != null) {
                applyLegacyMigrateOutcomeOnUi(bufferedPending)
                return
            }
            if (settingsAccountKey == null || settingsAccountKey != cardAcctKey) {
                toast("账号状态未就绪或已变更，正在刷新配置")
                reloadDataAsync { applied -> if (applied) renderActiveTab() }
                return
            }
            updateMigrateCardUi(false, "正在处理旧会话...")
            val appCtx = applicationContext
            XingYuCoreHolder.coreIo.execute {
                // AND13b: Re-verify non-null live account key matches the bound migration card BEFORE executing candidateAction!
                // Route account-change cancellation through pendingLegacyMigrateResult + activeLegacyMigrateListener
                // so even if Activity recreated mid-flight, the new Activity cleanly unlocks & refreshes!
                val liveAcct = XingYuCoreHolder.accountSessionKey(h)
                if (liveAcct == null || liveAcct != cardAcctKey) {
                    val cancelOutcome: LegacyMigrateOutcome
                    val liveListener: ((LegacyMigrateOutcome) -> Unit)?
                    synchronized(legacyMigrationLock) {
                        legacyMigrationInFlight = false
                        legacyMigrationSeq += 1L
                        cancelOutcome = LegacyMigrateOutcome(legacyMigrationSeq, merge, false, "account_changed")
                        pendingLegacyMigrateResult = cancelOutcome
                        liveListener = activeLegacyMigrateListener
                    }
                    liveListener?.invoke(cancelOutcome)
                    return@execute
                }
                val action = if (merge) "migrate_legacy_merge" else "migrate_legacy_detach"
                val reply = runCatching {
                    JSONObject(XingYuNative.candidateAction(h, action, "", "", "", 1, ""))
                }.getOrNull()
                val ok = reply?.optBoolean("ok", false) == true
                val errStr = reply?.optString("error", "") ?: ""
                if (ok) {
                    XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                }
                val outcome: LegacyMigrateOutcome
                val liveListener: ((LegacyMigrateOutcome) -> Unit)?
                synchronized(legacyMigrationLock) {
                    legacyMigrationInFlight = false
                    legacyMigrationSeq += 1L
                    outcome = LegacyMigrateOutcome(legacyMigrationSeq, merge, ok, errStr)
                    // AND14a: ALWAYS buffer outcome until a live Activity claims it on UI thread!
                    pendingLegacyMigrateResult = outcome
                    liveListener = activeLegacyMigrateListener
                }
                liveListener?.invoke(outcome)
            }
        }

        val btnMerge = makeActionButton("合并词库并解绑", primary = true) { runMigrate(true) }
        val btnDetach = makeActionButton("仅解绑", primary = false) { runMigrate(false) }
        migrateCardView = card
        migrateMergeBtn = btnMerge
        migrateDetachBtn = btnDetach
        migrateStatusTv = statusTv
        if (legacyMigrationInFlight) {
            updateMigrateCardUi(false, "正在处理旧会话...")
        }
        row.addView(btnMerge)
        row.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        row.addView(btnDetach)
        card.addView(row)
        card.addView(statusTv)
        contentContainer.addView(card)
        // AND13b-1: Exactly-once replay — if already attached, replay now; otherwise replay once on attach!
        if (card.isAttachedToWindow) {
            replayResult?.let { applyLegacyMigrateOutcomeOnUi(it) }
        } else {
            card.addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
                override fun onViewAttachedToWindow(v: View) {
                    v.removeOnAttachStateChangeListener(this)
                    val pending = synchronized(legacyMigrationLock) { pendingLegacyMigrateResult }
                    if (pending != null) {
                        applyLegacyMigrateOutcomeOnUi(pending)
                    }
                }
                override fun onViewDetachedFromWindow(v: View) {}
            })
        }
    }

    private fun renderInputTab() {
        // AND14: One-time migration or detachment card for upgraded v1.0.x users with legacy auth_session.json
        renderLegacySessionMigrationCardIfNeeded()

        // 1. Setup Wizard Card
        val imm = getSystemService(INPUT_METHOD_SERVICE) as InputMethodManager
        val enabled = runCatching { imm.enabledInputMethodList.any { it.packageName == packageName } }.getOrDefault(false)
        val setupCard = makeCard("启用星语输入法")
        val statusTv = makeSubtitle(
            if (enabled) "已在系统设置中启用星语输入法，点击下方即可切换为默认键盘。"
            else "在系统设置中启用并切换至星语输入法即可开始使用。"
        )
        imeStatusSubtitle = statusTv
        setupCard.addView(statusTv)
        val btnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(10), 0, 0)
        }
        val bEnable = makeActionButton("1. 启用输入法", primary = !enabled) {
            runCatching { startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS)) }
                .onFailure { toast("无法打开系统输入法设置") }
        }
        enableImeBtn = bEnable
        btnRow.addView(bEnable)
        btnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        val bSwitch = makeActionButton("2. 切换键盘", primary = enabled) {
            runCatching { imm.showInputMethodPicker() }
        }
        switchImeBtn = bSwitch
        btnRow.addView(bSwitch)
        setupCard.addView(btnRow)

        // Quick live test input field right inside settings (DayNight adaptive + draft preserved across re-renders!)
        val tryEdit = EditText(this).apply {
            hint = "点此试打体验…"
            if (sandboxDraftText.isNotEmpty()) setText(sandboxDraftText)
            setTextColor(colorTextPrimary())
            setHintTextColor(colorTextSecondary())
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setPadding(dp(12), dp(10), dp(12), dp(10))
            background = roundedBox(colorInputBg(), colorInputBorder(), 8f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = dp(12) }
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
                override fun afterTextChanged(s: Editable?) {
                    sandboxDraftText = s?.toString() ?: ""
                }
            })
        }
        sandboxEditText = tryEdit
        setupCard.addView(tryEdit)
        contentContainer.addView(setupCard)

        // 1.5 Mobile Layout & Touch Feel Card (system-grade mobile keyboard essentials)
        val inputObj = settingsJson.optJSONObject("input") ?: JSONObject().also { settingsJson.put("input", it) }
        val mobileLayout = inputObj.optString("mobile_layout", "qwerty")
        val kbHeight = inputObj.optString("keyboard_height", "normal")
        val oneHanded = inputObj.optString("one_handed_mode", "off")

        val layoutCard = makeCard("键盘布局与手感")
        layoutCard.addView(makeSubtitle("中文输入布局（英语、日语及密码栏自动保持 26 键）："))
        val layoutRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(6), 0, dp(8))
        }
        layoutRow.addView(makeActionButton("26 键全键盘", primary = mobileLayout != "t9") {
            saveSettingsPatch("已切换为 26 键全键盘") { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("mobile_layout", "qwerty")
            }
            renderActiveTab()
        })
        layoutRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        layoutRow.addView(makeActionButton("九宫格 (T9)", primary = mobileLayout == "t9") {
            saveSettingsPatch("已切换为九宫格 T9 键盘") { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("mobile_layout", "t9")
            }
            renderActiveTab()
        })
        layoutCard.addView(layoutRow)

        layoutCard.addView(makeSubtitle("键盘高度："))
        val heightRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(4), 0, dp(8))
        }
        listOf("compact" to "紧凑", "normal" to "标准", "tall" to "舒适").forEachIndexed { i, (id, lbl) ->
            if (i > 0) heightRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
            heightRow.addView(makeActionButton(lbl, primary = kbHeight == id) {
                saveSettingsPatch("键盘高度已设为$lbl") { root ->
                    (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                        .put("keyboard_height", id)
                }
                renderActiveTab()
            })
        }
        layoutCard.addView(heightRow)

        layoutCard.addView(makeSubtitle("竖屏单手模式："))
        val handRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(4), 0, dp(8))
        }
        listOf("off" to "关闭", "left" to "左手", "right" to "右手").forEachIndexed { i, (id, lbl) ->
            if (i > 0) handRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
            handRow.addView(makeActionButton(lbl, primary = oneHanded == id) {
                saveSettingsPatch("单手模式：$lbl") { root ->
                    (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                        .put("one_handed_mode", id)
                }
                renderActiveTab()
            })
        }
        layoutCard.addView(handRow)

        layoutCard.addView(makeSwitchRow("智能联想预测（按前文预测下一字/词）", inputObj.optBoolean("next_word_prediction", true)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("next_word_prediction", v)
            }
        })
        layoutCard.addView(makeSwitchRow("英文句首自动大写", inputObj.optBoolean("auto_capitalize", true)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("auto_capitalize", v)
            }
        })
        layoutCard.addView(makeSwitchRow("英文连按两次空格输入句号", inputObj.optBoolean("double_space_period", true)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("double_space_period", v)
            }
        })
        layoutCard.addView(makeSwitchRow("按键震动反馈", inputObj.optBoolean("haptic_feedback", false)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("haptic_feedback", v)
            }
        })
        layoutCard.addView(makeSwitchRow("智能防误触", inputObj.optBoolean("adaptive_touch_hitbox", true)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("adaptive_touch_hitbox", v)
            }
        })
        layoutCard.addView(makeSwitchRow("按键放大预览", inputObj.optBoolean("key_popup_preview", true)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("key_popup_preview", v)
            }
        })
        layoutCard.addView(makeSubtitle("左右滑动空格键可移动光标；长按顶行字母 Q–P 可快速输入数字 1–0。"))
        contentContainer.addView(layoutCard)

        // 2. Quanpin vs Shuangpin Card
        val mode = inputObj.optString("input_mode", "quanpin")
        val scheme = inputObj.optString("shuangpin_scheme", "xiaohe")

        val modeCard = makeCard("拼音方案与输入习惯")
        val segRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(8))
        }
        segRow.addView(makeActionButton("全拼", primary = mode == "quanpin") {
            saveSettingsPatch("已切换为全拼") { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("input_mode", "quanpin")
            }
            renderActiveTab()
        })
        segRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        segRow.addView(makeActionButton("双拼", primary = mode == "shuangpin") {
            saveSettingsPatch("已切换为双拼") { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("input_mode", "shuangpin")
            }
            renderActiveTab()
        })
        modeCard.addView(segRow)

        if (mode == "shuangpin") {
            modeCard.addView(makeSubtitle("选择双拼方案："))
            shuangpinSchemes.chunked(2).forEach { pair ->
                val row = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    setPadding(0, dp(6), 0, 0)
                }
                pair.forEachIndexed { idx, (id, label) ->
                    if (idx > 0) row.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
                    row.addView(makeActionButton(label, primary = scheme == id) {
                        saveSettingsPatch("已切换为$label") { root ->
                            (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                                .put("shuangpin_scheme", id)
                        }
                        renderActiveTab()
                    })
                }
                modeCard.addView(row)
            }
            modeCard.addView(makeSwitchRow("双拼展开全拼提示", inputObj.optBoolean("full_pinyin_preedit", false)) { v ->
                saveSettingsPatch { root ->
                    (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                        .put("full_pinyin_preedit", v)
                }
            })
            if (scheme == "xiaohe") {
                modeCard.addView(makeSwitchRow("小鹤双拼辅码筛选（/ 触发）", inputObj.optBoolean("xiaohe_aux_enabled", true)) { v ->
                    saveSettingsPatch { root ->
                        (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                            .put("xiaohe_aux_enabled", v)
                    }
                })
            }
        }

        val pageSize = inputObj.optInt("page_size", 9)
        modeCard.addView(makeSubtitle("每页候选词数量："))
        val pageRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(4), 0, dp(6))
        }
        listOf(5, 7, 9).forEachIndexed { i, n ->
            if (i > 0) pageRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
            pageRow.addView(makeActionButton("$n 个", primary = pageSize == n) {
                saveSettingsPatch("每页候选词已设为 $n 个") { root ->
                    (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                        .put("page_size", n)
                }
                renderActiveTab()
            })
        }
        modeCard.addView(pageRow)

        val apObjInInput = settingsJson.optJSONObject("appearance") ?: JSONObject().also { settingsJson.put("appearance", it) }
        modeCard.addView(makeSwitchRow("默认展开拆字提示", inputObj.optBoolean("chaifen_default_on", false)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("chaifen_default_on", v)
            }
        })
        modeCard.addView(makeSwitchRow("候选栏显示注释徽章", apObjInInput.optBoolean("show_comment_badges", false)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("appearance") ?: JSONObject().also { root.put("appearance", it) })
                    .put("show_comment_badges", v)
            }
        })
        modeCard.addView(makeSwitchRow("显示 Emoji 候选", inputObj.optBoolean("emoji_enabled", true)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("emoji_enabled", v)
            }
        })
        modeCard.addView(makeSwitchRow("数字后使用英文标点（如 3.14、12:30）", inputObj.optBoolean("smart_punct_after_number", true)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("smart_punct_after_number", v)
            }
        })
        modeCard.addView(makeSwitchRow("中文括号与引号成对补全", inputObj.optBoolean("symbol_pair_completion", false)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("symbol_pair_completion", v)
            }
        })
        modeCard.addView(makeSwitchRow("网址与邮箱自动识别", inputObj.optBoolean("url_email_completion", true)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) })
                    .put("url_email_completion", v)
            }
        })
        contentContainer.addView(modeCard)

        // 3. Fuzzy Pinyin Card
        val fuzzyObj = inputObj.optJSONObject("fuzzy") ?: JSONObject().also { inputObj.put("fuzzy", it) }
        val fuzzyKeys = listOf(
            "z_zh" to "z = zh", "c_ch" to "c = ch", "s_sh" to "s = sh",
            "l_n" to "l = n", "f_h" to "f = h", "r_l" to "r = l",
            "an_ang" to "an = ang", "en_eng" to "en = eng", "in_ing" to "in = ing",
            "ian_iang" to "ian = iang", "uan_uang" to "uan = uang",
        )
        val fuzzyCard = makeCard("模糊音")
        fuzzyCard.addView(makeSwitchRow("启用模糊音", fuzzyObj.optBoolean("enabled", false)) { v ->
            saveSettingsPatch { root ->
                val inp = root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) }
                val fz = inp.optJSONObject("fuzzy") ?: JSONObject().also { inp.put("fuzzy", it) }
                fz.put("enabled", v)
                if (v && fuzzyKeys.none { (k, _) -> fz.optBoolean(k, false) }) {
                    fuzzyKeys.forEach { (k, _) -> fz.put(k, true) }
                }
            }
            renderActiveTab()
        })
        if (fuzzyObj.optBoolean("enabled", false)) {
            fuzzyKeys.forEach { (k, label) ->
                fuzzyCard.addView(makeSwitchRow(label, fuzzyObj.optBoolean(k, false)) { v ->
                    saveSettingsPatch { root ->
                        val inp = root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) }
                        val fz = inp.optJSONObject("fuzzy") ?: JSONObject().also { inp.put("fuzzy", it) }
                        fz.put(k, v)
                    }
                })
            }
        }
        contentContainer.addView(fuzzyCard)

        // 4. Curated Open-Source Specialty Dictionaries + Local Custom Import
        val dictObj = settingsJson.optJSONObject("dict") ?: JSONObject().also { settingsJson.put("dict", it) }
        val extraCard = makeCard("扩展词库")
        extraCard.addView(makeSubtitle("按需下载专业领域与百科词库，或导入本地词库文件（.dict.yaml / .txt / .tsv）。"))
        extraCard.addView(makeSwitchRow("启用扩展词库", dictObj.optBoolean("use_extended_dicts", true)) { v ->
            saveSettingsPatch(if (v) "已启用扩展词库" else "已停用扩展词库", onDone = { ok ->
                if (ok) {
                    extraDictsCache = null
                    refreshExtraDictsAsync()
                }
            }) { root ->
                (root.optJSONObject("dict") ?: JSONObject().also { root.put("dict", it) })
                    .put("use_extended_dicts", v)
            }
        })
        extraCard.addView(makeActionButton("导入本地词库 (.dict.yaml / .txt / .tsv)", primary = true) {
            if (nativeHandle == 0L) {
                toast("引擎正在初始化，请稍候重试")
            } else {
                runCatching {
                    customDictPicker.launch(arrayOf("*/*"))
                }.onFailure {
                    toast("无法打开系统文件选择器：${it.message}")
                }
            }
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(40),
            ).apply {
                topMargin = dp(8)
                bottomMargin = dp(4)
            }
        })
        val listBox = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        extraDictsContainer = listBox
        extraCard.addView(listBox)
        populateExtraDictsCard(listBox)
        contentContainer.addView(extraCard)

        // 4b. Zero-Account Cross-Platform E2EE Manual Sync (Folder / WebDAV / LAN)
        val syncObj = settingsJson.optJSONObject("sync") ?: JSONObject()
        val curE2eeMode = syncObj.optString("e2ee_mode", "off")
        val e2eeCard = makeCard("端到端加密同步")
        e2eeCard.addView(makeSubtitle("本地加密、无需账号，按需手动双向同步。API 密钥与同步凭据仅存于本机。"))
        val modeRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(6))
        }
        val modes = listOf("off" to "关闭", "folder" to "文件夹", "webdav" to "WebDAV", "lan" to "局域网")
        val modeButtons = mutableListOf<Button>()
        modes.forEachIndexed { idx, (mid, mlabel) ->
            if (idx > 0) modeRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(5), 1) })
            val isBusyNow = XingYuCoreHolder.e2eeBusy.get()
            val mb = makeActionButton(mlabel, primary = curE2eeMode == mid) {
                if (XingYuCoreHolder.e2eeBusy.get()) {
                    toast("正在同步中，请稍候再切换方式")
                    return@makeActionButton
                }
                runCatching { XingYuNative.bumpE2eeAuthRev() }
                saveSettingsPatch("已切换同步方式：$mlabel", onDone = { ok -> if (ok) renderActiveTab() }) { root ->
                    (root.optJSONObject("sync") ?: JSONObject().also { root.put("sync", it) }).put("e2ee_mode", mid)
                }
            }.apply {
                textSize = 13f
                setPadding(dp(4), 0, dp(4), 0)
                isEnabled = !isBusyNow
                alpha = if (isBusyNow) 0.5f else 1.0f
            }
            modeButtons.add(mb)
            modeRow.addView(mb)
        }
        activeE2eeModeButtons = modeButtons
        e2eeCard.addView(modeRow)
        if (curE2eeMode != "off") {
            val passIn = makeFieldInput("加密口令（各设备填写相同口令，至少 4 位）", syncObj.optString("e2ee_passphrase", ""), password = true)
            e2eeCard.addView(passIn)
            var folderIn: EditText? = null
            var davUrlIn: EditText? = null
            var davUserIn: EditText? = null
            var davPassIn: EditText? = null
            var lanUrlIn: EditText? = null
            var allowLanHttpVal = syncObj.optBoolean("allow_lan_http", false)
            var allowWebdavLanHttpVal = syncObj.optBoolean("allow_webdav_lan_http", false)
            var syncSettingsVal = syncObj.optBoolean("e2ee_sync_settings", true)
            var syncPrefsVal = syncObj.optBoolean("e2ee_sync_prefs", true)
            var syncUserdbVal = syncObj.optBoolean("e2ee_sync_userdb", true)
            val e2eeStatusTv = makeSubtitle(XingYuCoreHolder.e2eeLiveStatusText ?: syncObj.optString("e2ee_last_status", ""))
            activeE2eeStatusTv = e2eeStatusTv
            when (curE2eeMode) {
                "folder" -> {
                    val defPath = syncObj.optString("e2ee_folder_path", "").ifBlank {
                        File(getExternalFilesDir(null) ?: filesDir, "XingYuSync").absolutePath
                    }
                    folderIn = makeFieldInput("本地同步文件夹路径", defPath)
                    e2eeCard.addView(folderIn)
                }
                "webdav" -> {
                    val initDavUrl = syncObj.optString("e2ee_webdav_url", "")
                    var lastDavOrigin = webdavUrlOrigin(initDavUrl)
                    davUrlIn = makeFieldInput("WebDAV 地址（如 https://dav.example.com/dav/XingYu）", initDavUrl)
                    davUserIn = makeFieldInput("用户名", syncObj.optString("e2ee_webdav_username", ""))
                    davPassIn = makeFieldInput("密码（含凭据时需使用 HTTPS）", syncObj.optString("e2ee_webdav_password", ""), password = true)
                    davUrlIn.addTextChangedListener(object : TextWatcher {
                        override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                        override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
                        override fun afterTextChanged(s: Editable?) {
                            val nextOrigin = webdavUrlOrigin(s?.toString().orEmpty())
                            // R3-01: Clear WebDAV credentials when URL is cleared/invalid OR origin changes!
                            if ((nextOrigin.isEmpty() || (lastDavOrigin.isNotEmpty() && nextOrigin != lastDavOrigin)) &&
                                (davPassIn.text.isNotEmpty() || davUserIn.text.isNotEmpty())
                            ) {
                                davPassIn.setText("")
                                davUserIn.setText("")
                                val warnMsg = if (nextOrigin.isEmpty()) {
                                    "WebDAV 地址已清空，已清除旧凭据。"
                                } else {
                                    "WebDAV 站点已变更，已清除旧凭据，请重新填写。"
                                }
                                XingYuCoreHolder.e2eeLiveStatusText = warnMsg
                                activeE2eeStatusTv?.text = warnMsg
                            }
                            lastDavOrigin = nextOrigin
                        }
                    })
                    e2eeCard.addView(davUrlIn)
                    e2eeCard.addView(davUserIn)
                    e2eeCard.addView(davPassIn)
                    e2eeCard.addView(makeSwitchRow("允许局域网匿名 HTTP（填写凭据时仍要求 HTTPS）", allowWebdavLanHttpVal) { v ->
                        allowWebdavLanHttpVal = v
                        runCatching { XingYuNative.bumpE2eeAuthRev() }
                        saveSettingsPatch { root ->
                            (root.optJSONObject("sync") ?: JSONObject().also { root.put("sync", it) }).put("allow_webdav_lan_http", v)
                        }
                    })
                }
                "lan" -> {
                    lanUrlIn = makeFieldInput("局域网节点地址（如 http://192.168.1.10:37890）", syncObj.optString("e2ee_lan_peer_url", ""))
                    e2eeCard.addView(lanUrlIn)
                    e2eeCard.addView(makeSwitchRow("允许局域网 HTTP 传输", allowLanHttpVal) { v ->
                        allowLanHttpVal = v
                        runCatching { XingYuNative.bumpE2eeAuthRev() }
                        saveSettingsPatch { root ->
                            (root.optJSONObject("sync") ?: JSONObject().also { root.put("sync", it) }).put("allow_lan_http", v)
                        }
                    })
                }
            }
            e2eeCard.addView(makeSwitchRow("同步输入方案与外观设置", syncSettingsVal) { v ->
                syncSettingsVal = v
                runCatching { XingYuNative.bumpE2eeAuthRev() }
                saveSettingsPatch { root ->
                    (root.optJSONObject("sync") ?: JSONObject().also { root.put("sync", it) }).put("e2ee_sync_settings", v)
                }
            })
            e2eeCard.addView(makeSwitchRow("同步置顶、删词偏好与自定义短语", syncPrefsVal) { v ->
                syncPrefsVal = v
                runCatching { XingYuNative.bumpE2eeAuthRev() }
                saveSettingsPatch { root ->
                    (root.optJSONObject("sync") ?: JSONObject().also { root.put("sync", it) }).put("e2ee_sync_prefs", v)
                }
            })
            e2eeCard.addView(makeSwitchRow("同步个人词频与学习记录", syncUserdbVal) { v ->
                syncUserdbVal = v
                runCatching { XingYuNative.bumpE2eeAuthRev() }
                saveSettingsPatch { root ->
                    (root.optJSONObject("sync") ?: JSONObject().also { root.put("sync", it) }).put("e2ee_sync_userdb", v)
                }
            })
            val btnRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(8), 0, dp(4))
            }
            fun setE2eeControlsLocked(locked: Boolean, statusMsg: String? = null) {
                XingYuCoreHolder.updateE2eeProgress(locked, statusMsg)
            }
            btnRow.addView(makeActionButton("保存并立即同步", primary = true) {
                val h = nativeHandle
                if (h == 0L) {
                    toast("引擎尚未就绪")
                    return@makeActionButton
                }
                val expectedAcct = settingsAccountKey
                if (expectedAcct == null) {
                    toast("账号状态未就绪，请稍候重试")
                    return@makeActionButton
                }
                if (!XingYuCoreHolder.e2eeBusy.compareAndSet(false, true)) {
                    toast("正在同步中，请稍候")
                    return@makeActionButton
                }
                setE2eeControlsLocked(true, "正在保存配置并执行同步…")
                // R2-40 (UI04): Capture immutable form snapshot + expected mode & account on main thread,
                // then execute save + mode/account verification + e2eeSyncNow inside ONE serialized coreIo task!
                val expectedMode = curE2eeMode
                val snapPass = passIn.text.toString()
                val snapFolder = folderIn?.text?.toString()?.trim()
                val snapDavUrl = davUrlIn?.text?.toString()?.trim()
                val snapDavUser = davUserIn?.text?.toString()?.trim()
                val snapDavPass = davPassIn?.text?.toString()
                val snapLanUrl = lanUrlIn?.text?.toString()?.trim()
                val snapAllowLanHttp = allowLanHttpVal
                val snapAllowWebdavLanHttp = allowWebdavLanHttpVal
                val snapSyncSettings = syncSettingsVal
                val snapSyncPrefs = syncPrefsVal
                val snapSyncUserdb = syncUserdbVal
                val enqueueAuthRev = XingYuNative.currentE2eeAuthRev()
                val appCtx = applicationContext
                XingYuCoreHolder.coreIo.execute {
                    // R6-02: Abort BEFORE saving snapped fields if auth/consent was revoked while queued!
                    if (XingYuNative.currentE2eeAuthRev() != enqueueAuthRev) {
                        XingYuCoreHolder.updateE2eeProgress(false, "❌ 同步授权已变更，已中止旧同步请求")
                        return@execute
                    }
                    val liveAcct = XingYuCoreHolder.accountSessionKey(h)
                    if (liveAcct == null || liveAcct != expectedAcct) {
                        XingYuCoreHolder.updateE2eeProgress(false, "❌ 账号状态已变更，已取消同步")
                        runOnUiThread {
                            if (!isFinishing && !isDestroyed) {
                                reloadDataAsync { applied -> if (applied) renderActiveTab() }
                            }
                        }
                        return@execute
                    }
                    val latest = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrNull()
                    if (latest == null) {
                        XingYuCoreHolder.updateE2eeProgress(false, "❌ 读取最新配置失败，已取消同步")
                        return@execute
                    }
                    val sy = latest.optJSONObject("sync") ?: JSONObject().also { latest.put("sync", it) }
                    if (sy.optString("e2ee_mode", "off") != expectedMode) {
                        XingYuCoreHolder.updateE2eeProgress(false, "❌ 同步模式已变更，已中止旧同步请求")
                        runOnUiThread {
                            if (!isFinishing && !isDestroyed) {
                                reloadDataAsync { applied -> if (applied) renderActiveTab() }
                            }
                        }
                        return@execute
                    }
                    sy.put("e2ee_passphrase", snapPass)
                    sy.put("e2ee_sync_settings", snapSyncSettings)
                    sy.put("e2ee_sync_prefs", snapSyncPrefs)
                    sy.put("e2ee_sync_userdb", snapSyncUserdb)
                    snapFolder?.let { sy.put("e2ee_folder_path", it) }
                    snapDavUrl?.let { sy.put("e2ee_webdav_url", it) }
                    snapDavUser?.let { sy.put("e2ee_webdav_username", it) }
                    snapDavPass?.let { sy.put("e2ee_webdav_password", it) }
                    snapLanUrl?.let { sy.put("e2ee_lan_peer_url", it) }
                    sy.put("allow_lan_http", snapAllowLanHttp)
                    sy.put("allow_webdav_lan_http", snapAllowWebdavLanHttp)
                    val savedOk = runCatching { XingYuNative.updateSettingsJson(h, latest.toString()) == 1 }.getOrDefault(false)
                    if (!savedOk) {
                        XingYuCoreHolder.updateE2eeProgress(false, "❌ 保存同步配置失败，已取消同步")
                        return@execute
                    }
                    // R5-05 + R6-02: Strict 3-phase E2EE split binding `enqueueAuthRev` captured at tap time!
                    val prepRaw = runCatching { XingYuNative.e2eeSyncPrepareChecked(h, enqueueAuthRev) }.getOrNull() ?: ""
                    val prepObj = runCatching { JSONObject(prepRaw) }.getOrNull()
                    val prepOk = prepObj?.optBoolean("ok", false) == true
                    val stageToken = prepObj?.optLong("token", 0L) ?: 0L
                    if (!prepOk || stageToken == 0L) {
                        val prepErr = prepObj?.optString("error", "准备同步失败").orEmpty().ifBlank { "准备同步失败" }
                        XingYuCoreHolder.updateE2eeProgress(false, "同步失败：$prepErr")
                        return@execute
                    }
                    e2eeNetExecutor.execute {
                        val execRaw = runCatching { XingYuNative.e2eeSyncExecute(stageToken) }.getOrNull() ?: ""
                        val execObj = runCatching { JSONObject(execRaw) }.getOrNull()
                        if (execObj?.optBoolean("ok", false) != true) {
                            runCatching { XingYuNative.e2eeSyncAbort(stageToken) }
                            val execErr = execObj?.optString("error", "同步传输失败").orEmpty().ifBlank { "同步传输失败" }
                            XingYuCoreHolder.updateE2eeProgress(false, "❌ $execErr")
                            return@execute
                        }
                        XingYuCoreHolder.coreIo.execute {
                            val raw = runCatching { XingYuNative.e2eeSyncCommit(h, stageToken) }.getOrNull() ?: ""
                            val obj = runCatching { JSONObject(raw) }.getOrNull()
                            val ok = obj?.optBoolean("ok", false) == true
                            val committed = obj?.optBoolean("committed", ok) == true
                            val msg = obj?.optString("message", "").orEmpty().ifBlank { obj?.optString("error", "同步失败").orEmpty() }
                            val errMsg = obj?.optString("error", msg).orEmpty().ifBlank { msg }
                            val liveAcctAfter = XingYuCoreHolder.accountSessionKey(h)
                            val refreshed = runCatching { XingYuNative.getSettingsJson(h) }.getOrNull()
                                ?.let { runCatching { JSONObject(it) }.getOrNull() }
                            val commitSeq = XingYuCoreHolder.coreIoCommitSeq.incrementAndGet()
                            if (committed) {
                                XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                            }
                            val finalMsg = if (ok) msg else errMsg
                            val finalStatus = if (ok) null else if (committed) "⚠️ $errMsg" else "❌ $errMsg"
                            XingYuCoreHolder.updateE2eeProgress(
                                busy = false,
                                status = finalStatus,
                                event = XingYuCoreHolder.E2eeCompletionEvent(
                                    seq = commitSeq,
                                    isSync = true,
                                    ok = ok,
                                    committed = committed,
                                    message = finalMsg,
                                    accountKey = liveAcctAfter,
                                    refreshedSettings = refreshed,
                                ),
                            )
                        }
                    }
                }
            })
            if (curE2eeMode == "webdav") {
                btnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
                btnRow.addView(makeActionButton("测试连接", primary = false) {
                    val h = nativeHandle
                    val expectedAcct = settingsAccountKey
                    if (h == 0L || expectedAcct == null) return@makeActionButton
                    if (!XingYuCoreHolder.e2eeBusy.compareAndSet(false, true)) return@makeActionButton
                    setE2eeControlsLocked(true, "正在测试 WebDAV 连接…")
                    val expectedMode = curE2eeMode
                    val snapDavUrl = davUrlIn?.text?.toString()?.trim()
                    val snapDavUser = davUserIn?.text?.toString()?.trim()
                    val snapDavPass = davPassIn?.text?.toString()
                    val snapAllowWebdavLanHttp = allowWebdavLanHttpVal
                    val enqueueAuthRev = XingYuNative.currentE2eeAuthRev()
                    XingYuCoreHolder.coreIo.execute {
                        // R6-05: Abort before saving or sending OPTIONS if auth/account/mode changed while queued!
                        if (XingYuNative.currentE2eeAuthRev() != enqueueAuthRev) {
                            XingYuCoreHolder.updateE2eeProgress(false, "❌ 同步授权已变更，已取消检测")
                            return@execute
                        }
                        val liveAcct = XingYuCoreHolder.accountSessionKey(h)
                        if (liveAcct == null || liveAcct != expectedAcct) {
                            XingYuCoreHolder.updateE2eeProgress(false, "❌ 账号状态已变更，已取消检测")
                            return@execute
                        }
                        val latest = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrNull()
                        val sy = latest?.optJSONObject("sync") ?: JSONObject().also { latest?.put("sync", it) }
                        if (latest == null || sy.optString("e2ee_mode", "off") != expectedMode) {
                            XingYuCoreHolder.updateE2eeProgress(false, "❌ 同步模式已变更，已取消检测")
                            return@execute
                        }
                        snapDavUrl?.let { sy.put("e2ee_webdav_url", it) }
                        snapDavUser?.let { sy.put("e2ee_webdav_username", it) }
                        snapDavPass?.let { sy.put("e2ee_webdav_password", it) }
                        sy.put("allow_webdav_lan_http", snapAllowWebdavLanHttp)
                        val savedOk = runCatching { XingYuNative.updateSettingsJson(h, latest.toString()) == 1 }.getOrDefault(false)
                        if (!savedOk) {
                            XingYuCoreHolder.updateE2eeProgress(false, "❌ 保存 WebDAV 配置失败")
                            return@execute
                        }
                        val saveSeq = XingYuCoreHolder.coreIoCommitSeq.incrementAndGet()
                        e2eeNetExecutor.execute {
                            val raw = runCatching { XingYuNative.testE2eeWebdavChecked(h, enqueueAuthRev) }.getOrNull() ?: ""
                            val obj = runCatching { JSONObject(raw) }.getOrNull()
                            val ok = obj?.optBoolean("ok", false) == true
                            val msg = obj?.optString("message", "").orEmpty().ifBlank { obj?.optString("error", "连接失败").orEmpty() }
                            val refreshed = runCatching { XingYuNative.getSettingsJson(h) }.getOrNull()
                                ?.let { runCatching { JSONObject(it) }.getOrNull() }
                            XingYuCoreHolder.updateE2eeProgress(
                                busy = false,
                                status = if (ok) "✅ $msg" else "❌ $msg",
                                event = XingYuCoreHolder.E2eeCompletionEvent(
                                    seq = saveSeq,
                                    isSync = false,
                                    ok = ok,
                                    committed = false,
                                    message = msg,
                                    accountKey = expectedAcct,
                                    refreshedSettings = refreshed,
                                ),
                            )
                        }
                    }
                })
            }
            e2eeCard.addView(btnRow)
            e2eeCard.addView(e2eeStatusTv)
        }
        contentContainer.addView(e2eeCard)

        // 5. Cross-Device Personal Data Manual Export / Import (.json)
        val backupCard = makeCard("数据备份与恢复")
        backupCard.addView(makeSubtitle("导出本机输入设置、自定义短语、候选偏好与个人词频（自动排除 API 密钥），可在其他设备导入恢复。"))
        val backupRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(4))
        }
        backupRow.addView(makeActionButton("导出个人备份", primary = true) {
            if (nativeHandle == 0L) {
                toast("引擎尚未就绪")
            } else {
                runCatching { backupExportLauncher.launch("xingyu-personal-backup.json") }
                    .onFailure { toast("无法打开保存对话框：${it.message}") }
            }
        })
        backupRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        backupRow.addView(makeActionButton("导入个人备份", primary = false) {
            if (nativeHandle == 0L) {
                toast("引擎尚未就绪")
            } else {
                runCatching { backupImportLauncher.launch(arrayOf("application/json", "*/*")) }
                    .onFailure { toast("无法打开文件选择器：${it.message}") }
            }
        })
        backupCard.addView(backupRow)
        val bStatus = makeSubtitle("")
        backupStatusTv = bStatus
        backupCard.addView(bStatus)
        contentContainer.addView(backupCard)

        // 6. Custom Phrases CRUD Card
        val phrasesCard = makeCard("自定义短语")
        phrasesCard.addView(makeSubtitle("输入自定义编码快速输出常用文本，支持 \$year、\$month、\$day 等时间变量。"))
        val abbrIn = makeFieldInput("编码（如 mymail）", "")
        val textIn = makeFieldInput("输出短语文本", "")
        phrasesCard.addView(abbrIn)
        phrasesCard.addView(textIn)
        phrasesCard.addView(makeActionButton("添加自定义短语", primary = true) {
            val abbr = abbrIn.text.toString().trim().lowercase()
            val textVal = textIn.text.toString().trim()
            if (abbr.isEmpty() || textVal.isEmpty()) {
                toast("请填写编码与短语内容")
                return@makeActionButton
            }
            saveSettingsPatch("已添加短语「$abbr → $textVal」", onDone = { ok ->
                if (ok) renderActiveTab()
            }) { root ->
                val d = root.optJSONObject("dict") ?: JSONObject().also { root.put("dict", it) }
                val arr = d.optJSONArray("custom_phrases") ?: JSONArray()
                val next = JSONArray()
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    if (o.optString("abbr") == abbr && o.optString("text") == textVal) continue
                    next.put(o)
                }
                next.put(JSONObject().put("abbr", abbr).put("rank", 1).put("text", textVal).put("enabled", true))
                d.put("custom_phrases", next)
            }
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(40)
            ).apply { topMargin = dp(8) }
        })
        val existingPhrases = dictObj.optJSONArray("custom_phrases") ?: JSONArray()
        if (existingPhrases.length() == 0) {
            phrasesCard.addView(makeSubtitle("暂无自定义短语。"))
        } else {
            for (i in 0 until existingPhrases.length()) {
                val p = existingPhrases.optJSONObject(i) ?: continue
                val abbr = p.optString("abbr")
                val txt = p.optString("text")
                val pRow = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                    setPadding(0, dp(6), 0, dp(4))
                }
                pRow.addView(TextView(this).apply {
                    text = "$abbr  →  $txt"
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
                    setTextColor(colorTextPrimary())
                    layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
                })
                pRow.addView(makeActionButton("删除", primary = false, danger = true) {
                    saveSettingsPatch("已删除短语 $abbr", onDone = { ok ->
                        if (ok) renderActiveTab()
                    }) { root ->
                        val d = root.optJSONObject("dict") ?: JSONObject().also { root.put("dict", it) }
                        val arr = d.optJSONArray("custom_phrases") ?: JSONArray()
                        val next = JSONArray()
                        for (j in 0 until arr.length()) {
                            val o = arr.optJSONObject(j) ?: continue
                            if (o.optString("abbr") == abbr && o.optString("text") == txt) continue
                            next.put(o)
                        }
                        d.put("custom_phrases", next)
                    }
                }.apply {
                    setPadding(dp(8), 0, dp(8), 0)
                    layoutParams = LinearLayout.LayoutParams(dp(60), dp(36))
                })
                phrasesCard.addView(pRow)
            }
        }
        contentContainer.addView(phrasesCard)

        // 7.5 Local Self-Evolution Management Card (100% offline, privacy-safe)
        val evoCard = makeCard("个人学习记录")
        val evoTv = makeSubtitle("正在读取学习统计…")
        evoStatsTv = evoTv
        evoCard.addView(evoTv)
        evoCard.addView(makeSubtitle("输入法自动在本地记忆常用词频与搭配，自动过滤密码、数字及敏感字段。"))
        val forgetInput = makeFieldInput("输入要遗忘的词条", "")
        evoCard.addView(forgetInput)
        val evoBtnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(2))
        }
        evoBtnRow.addView(makeActionButton("遗忘该词", primary = false) {
            val h = nativeHandle
            val w = forgetInput.text.toString().trim()
            if (h == 0L || w.isEmpty()) {
                toast("请输入要遗忘的词条")
                return@makeActionButton
            }
            val appCtx = applicationContext
            XingYuCoreHolder.coreIo.execute {
                val ok = runCatching {
                    JSONObject(XingYuNative.forgetLearnedWord(h, w)).optBoolean("ok", false)
                }.getOrDefault(false)
                if (ok) XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                runOnUiThread {
                    if (!isFinishing && !isDestroyed) {
                        forgetInput.setText("")
                        toast(if (ok) "已遗忘「$w」" else "遗忘失败")
                        refreshEvolutionStatsAsync()
                    }
                }
            }
        })
        evoBtnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        evoBtnRow.addView(makeActionButton("清空学习记录", primary = false, danger = true) {
            val h = nativeHandle
            if (h == 0L) return@makeActionButton
            AlertDialog.Builder(this)
                .setTitle("清空本地学习记录？")
                .setMessage("将清空本机词频记忆、联想搭配与纠错记录，不影响自定义短语与扩展词库。")
                .setPositiveButton("清空") { _, _ ->
                    val appCtx = applicationContext
                    XingYuCoreHolder.coreIo.execute {
                        val ok = runCatching {
                            JSONObject(XingYuNative.clearLearnedData(h)).optBoolean("ok", false)
                        }.getOrDefault(false)
                        if (ok) XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                        runOnUiThread {
                            if (!isFinishing && !isDestroyed) {
                                toast(if (ok) "已清空本地学习记录" else "清空失败")
                                refreshEvolutionStatsAsync()
                            }
                        }
                    }
                }
                .setNegativeButton("取消", null)
                .show()
        })
        evoCard.addView(evoBtnRow)
        contentContainer.addView(evoCard)
        refreshEvolutionStatsAsync()

        // 7. Active Candidate Prefs Manager Card (pinned / reordered / deleted entries)
        val prefsCard = makeCard("候选词偏好管理")
        prefsCard.addView(makeSubtitle("长按候选词进行置顶、调序或隐藏后，可在此查看或恢复默认顺序。"))
        val prefsBox = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        activePrefsContainer = prefsBox
        prefsCard.addView(prefsBox)
        populateActivePrefsCard(prefsBox)
        contentContainer.addView(prefsCard)
    }

    private fun resolvePickedDisplayName(uri: Uri): String {
        runCatching {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    val idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0) {
                        val name = c.getString(idx)
                        if (!name.isNullOrBlank()) return name
                    }
                }
            }
        }
        return uri.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() } ?: "自定义词库.dict.yaml"
    }

    private fun bindCustomImportListenerAndReplay() {
        val listener: (CustomImportEvent) -> Unit = { ev ->
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                applyCustomImportEventOnUi(ev)
            }
        }
        val buffered: CustomImportEvent?
        synchronized(customImportLock) {
            myCustomImportListener = listener
            activeCustomImportListener = listener
            buffered = pendingCustomImportEvent
        }
        if (buffered != null) {
            applyCustomImportEventOnUi(buffered)
        }
    }

    private fun applyCustomImportEventOnUi(ev: CustomImportEvent) {
        synchronized(customImportLock) {
            if (pendingCustomImportEvent?.seq == ev.seq) {
                pendingCustomImportEvent = null
            }
        }
        if (ev.statusText.isNotEmpty()) {
            extraDictStatusTv?.text = ev.statusText
        }
        if (ev.toastText.isNotEmpty()) {
            toast(ev.toastText)
        }
        if (ev.needsUiRefresh) {
            needsExtraDictUiRefresh = true
            reloadDataAsync { applied ->
                if (applied) {
                    needsExtraDictUiRefresh = false
                    if (ev.refreshed != null) {
                        extraDictsCache = ev.refreshed
                    } else {
                        extraDictsCache = null
                        refreshExtraDictsAsync()
                    }
                    if (activeTab == 0) {
                        renderActiveTab()
                    }
                }
            }
        }
        // Check if another URI was queued while previous import was running
        if (nativeHandle != 0L) {
            startPendingCustomDictImportIfAny()
        }
    }

    private fun dispatchCustomImportEvent(
        ok: Boolean,
        statusText: String,
        toastText: String,
        refreshed: JSONArray?,
        needsUiRefresh: Boolean,
    ) {
        val listener: ((CustomImportEvent) -> Unit)?
        val ev: CustomImportEvent
        synchronized(customImportLock) {
            customImportSeq += 1
            ev = CustomImportEvent(
                seq = customImportSeq,
                ok = ok,
                statusText = statusText,
                toastText = toastText,
                refreshed = refreshed,
                needsUiRefresh = needsUiRefresh,
            )
            pendingCustomImportEvent = ev
            listener = activeCustomImportListener
        }
        listener?.invoke(ev)
    }

    private fun startPendingCustomDictImportIfAny() {
        val h = nativeHandle
        if (h == 0L) return
        val req: PendingImportReq
        synchronized(customImportLock) {
            if (activeImportReqId != null) return
            val next = pendingImportQueue.firstOrNull() ?: return
            activeImportReqId = next.reqId
            req = next
        }
        val appCtx = applicationContext
        extraDictStatusTv?.text = "正在读取所选词库文件..."
        toast("正在读取所选词库文件...")
        // AND01 + AND02A/B/C/D: Run SAF stream copy on process-wide safIoExecutor, persist done UUIDs to
        // SharedPreferences upon handoff/completion, and release `activeImportReqId` once in finally before dispatch!
        safIoExecutor.execute {
            val maxBytes = 80L * 1024L * 1024L
            val tmpFile = File(appCtx.cacheDir, "xy_custom_import_${System.nanoTime()}.tmp")
            val displayName = resolvePickedDisplayName(req.uri)
            try {
                var total = 0L
                val input = appCtx.contentResolver.openInputStream(req.uri)
                    ?: throw IllegalStateException("无法打开所选文件")
                input.use { ins ->
                    FileOutputStream(tmpFile).use { outs ->
                        val buf = ByteArray(64 * 1024)
                        while (true) {
                            val n = ins.read(buf)
                            if (n <= 0) break
                            total += n
                            if (total > maxBytes) {
                                throw IllegalStateException("词库文件超过 80 MiB 限制")
                            }
                            outs.write(buf, 0, n)
                        }
                    }
                }
            } catch (e: Exception) {
                tmpFile.delete()
                synchronized(customImportLock) {
                    pendingImportQueue.removeAll { it.reqId == req.reqId }
                    submittedOrDoneImportReqIds.add(req.reqId)
                    persistDoneImportId(appCtx, req.reqId)
                    if (activeImportReqId == req.reqId) activeImportReqId = null
                }
                val msg = e.message ?: "读取文件失败"
                dispatchCustomImportEvent(
                    ok = false,
                    statusText = "❌ 导入失败：$msg",
                    toastText = "导入失败：$msg",
                    refreshed = null,
                    needsUiRefresh = false,
                )
                return@execute
            }

            val liveListener = synchronized(customImportLock) { activeCustomImportListener }
            if (liveListener != null) {
                runOnUiThread {
                    if (!isFinishing && !isDestroyed) {
                        extraDictStatusTv?.text = "正在解析并导入「$displayName」..."
                    }
                }
            }
            val coreTask = Runnable {
                var evOk = false
                var evStatus = ""
                var evToast = ""
                var evRefreshed: JSONArray? = null
                var evNeedsRefresh = false
                try {
                    // AND02D-1: Durably persist & verify reqId BEFORE invoking native import so process death
                    // right after native import can NEVER replay the completed import from a stale Bundle!
                    val persistedOk = synchronized(customImportLock) {
                        submittedOrDoneImportReqIds.add(req.reqId)
                        persistDoneImportId(appCtx, req.reqId)
                    }
                    if (!persistedOk) {
                        evOk = false
                        evStatus = "❌ 记录导入状态失败，已中止重复导入保护"
                        evToast = "记录导入状态失败，请重试"
                    } else {
                        val res = runCatching {
                            JSONObject(XingYuNative.importCustomDict(h, displayName, tmpFile.absolutePath))
                        }.getOrNull()
                        val ok = res?.optBoolean("ok", false) == true
                        val dictRes = res?.optJSONObject("dict")
                        val dictId = dictRes?.optString("id").orEmpty()
                        val importedTitle = dictRes?.optString("name").takeUnless { it.isNullOrBlank() } ?: displayName
                        val entryCnt = dictRes?.optInt("entry_count", 0) ?: 0
                        val loadedCnt = dictRes?.optInt("loaded_entries", 0) ?: 0
                        val isEnabled = dictRes?.optBoolean("enabled", false) == true
                        if (ok) {
                            XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                            val refreshed = runCatching { JSONArray(XingYuNative.listExtraDictsJson(h)) }.getOrNull()
                            val verifiedLoaded = isEnabled && loadedCnt > 0
                            evOk = true
                            evRefreshed = refreshed
                            evNeedsRefresh = true
                            if (verifiedLoaded) {
                                evStatus = "✅ 已导入并启用「$importedTitle」（$loadedCnt / $entryCnt 词）"
                                evToast = "已导入并启用「$importedTitle」（$loadedCnt / $entryCnt 词）"
                            } else {
                                val msg = "已导入「$importedTitle」（$entryCnt 词），但当前未加载到活动词库（ID=$dictId），请检查总开关或重试"
                                evStatus = "⚠️ $msg"
                                evToast = msg
                            }
                        } else {
                            val errMsg = res?.optString("error").takeUnless { it.isNullOrBlank() } ?: "导入失败"
                            evOk = false
                            evStatus = "❌ 导入失败：$errMsg"
                            evToast = "导入失败：$errMsg"
                        }
                    }
                } finally {
                    tmpFile.delete()
                    // AND02B + AND02D: Persist completion & release slot strictly ONCE by matching reqId BEFORE dispatch!
                    synchronized(customImportLock) {
                        pendingImportQueue.removeAll { it.reqId == req.reqId }
                        submittedOrDoneImportReqIds.add(req.reqId)
                        persistDoneImportId(appCtx, req.reqId)
                        if (activeImportReqId == req.reqId) activeImportReqId = null
                    }
                }
                dispatchCustomImportEvent(
                    ok = evOk,
                    statusText = evStatus,
                    toastText = evToast,
                    refreshed = evRefreshed,
                    needsUiRefresh = evNeedsRefresh,
                )
            }
            // AND02A + AND02D: Submit to coreIo FIRST, and persist/remove from pending queue ONLY once accepted!
            try {
                XingYuCoreHolder.coreIo.execute(coreTask)
                synchronized(customImportLock) {
                    pendingImportQueue.removeAll { it.reqId == req.reqId }
                    submittedOrDoneImportReqIds.add(req.reqId)
                    persistDoneImportId(appCtx, req.reqId)
                }
            } catch (e: Exception) {
                tmpFile.delete()
                synchronized(customImportLock) {
                    pendingImportQueue.removeAll { it.reqId == req.reqId }
                    submittedOrDoneImportReqIds.add(req.reqId)
                    persistDoneImportId(appCtx, req.reqId)
                    if (activeImportReqId == req.reqId) activeImportReqId = null
                }
                val msg = e.message ?: "提交导入任务失败"
                dispatchCustomImportEvent(
                    ok = false,
                    statusText = "❌ 导入失败：$msg",
                    toastText = "导入失败：$msg",
                    refreshed = null,
                    needsUiRefresh = false,
                )
            }
        }
    }

    private fun populateExtraDictsCard(container: LinearLayout) {
        container.removeAllViews()
        val extraStatusTv = makeSubtitle(lastExtraDictStatusText)
        extraDictStatusTv = extraStatusTv
        val dictArr = extraDictsCache
        if (dictArr == null) {
            container.addView(makeSubtitle("正在读取扩展词库…"))
            refreshExtraDictsAsync()
        } else {
            val appCtx = applicationContext
            val batchBusyNow = XingYuCoreHolder.dictBatchBusy.get()
            lastRenderedDictBatchBusy = batchBusyNow
            val anyBusy = batchBusyNow || busyExtraDictIds.isNotEmpty()
            var clearSelBtnRef: Button? = null
            var batchDlBtnRef: Button? = null
            var batchUpdBtnRef: Button? = null
            var batchDelBtnRef: Button? = null
            fun syncBatchButtonStates() {
                val hasSel = selectedExtraDictIds.isNotEmpty()
                val busyNow = XingYuCoreHolder.dictBatchBusy.get() || busyExtraDictIds.isNotEmpty()
                val enabledState = !busyNow && hasSel
                for (b in listOf(clearSelBtnRef, batchDlBtnRef, batchUpdBtnRef, batchDelBtnRef)) {
                    b?.isEnabled = enabledState
                    b?.alpha = if (enabledState) 1f else 0.55f
                }
            }

            val toolbarRow1 = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(6), 0, dp(4))
            }
            toolbarRow1.addView(makeActionButton("全选", primary = false) {
                selectedExtraDictIds.clear()
                for (i in 0 until dictArr.length()) {
                    val id = dictArr.optJSONObject(i)?.optString("id").orEmpty()
                    if (id.isNotEmpty()) selectedExtraDictIds.add(id)
                }
                extraDictsContainer?.let { populateExtraDictsCard(it) }
            }.apply {
                isEnabled = !anyBusy && dictArr.length() > 0
                alpha = if (isEnabled) 1f else 0.55f
                layoutParams = LinearLayout.LayoutParams(0, dp(36), 0.7f)
            })
            toolbarRow1.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
            val clearSelBtn = makeActionButton("取消全选", primary = false) {
                selectedExtraDictIds.clear()
                extraDictsContainer?.let { populateExtraDictsCard(it) }
            }.apply {
                isEnabled = !anyBusy && selectedExtraDictIds.isNotEmpty()
                alpha = if (isEnabled) 1f else 0.55f
                layoutParams = LinearLayout.LayoutParams(0, dp(36), 0.85f)
            }
            clearSelBtnRef = clearSelBtn
            toolbarRow1.addView(clearSelBtn)
            toolbarRow1.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
            toolbarRow1.addView(makeActionButton(if (batchBusyNow) "更新中…" else "更新已装词库", primary = true) {
                runManualUpdateInstalledDicts(emptyList())
            }.apply {
                isEnabled = !anyBusy
                alpha = if (isEnabled) 1f else 0.55f
                layoutParams = LinearLayout.LayoutParams(0, dp(36), 1.45f)
            })
            container.addView(toolbarRow1)

            val toolbarRow2 = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(2), 0, dp(6))
            }
            val batchDlBtn = makeActionButton("批量下载", primary = false) {
                runBatchDownloadExtraDicts()
            }.apply {
                isEnabled = !anyBusy && selectedExtraDictIds.isNotEmpty()
                alpha = if (isEnabled) 1f else 0.55f
                layoutParams = LinearLayout.LayoutParams(0, dp(36), 1f)
            }
            batchDlBtnRef = batchDlBtn
            toolbarRow2.addView(batchDlBtn)
            toolbarRow2.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
            val batchUpdBtn = makeActionButton("批量更新", primary = false) {
                val targets = ArrayList<String>()
                for (i in 0 until dictArr.length()) {
                    val d = dictArr.optJSONObject(i) ?: continue
                    val id = d.optString("id")
                    if (selectedExtraDictIds.contains(id) && d.optBoolean("installed", false) && !d.optBoolean("is_custom", false)) {
                        targets.add(id)
                    }
                }
                if (targets.isEmpty()) {
                    toast("请先勾选已安装的官方扩展词库")
                } else {
                    runManualUpdateInstalledDicts(targets)
                }
            }.apply {
                isEnabled = !anyBusy && selectedExtraDictIds.isNotEmpty()
                alpha = if (isEnabled) 1f else 0.55f
                layoutParams = LinearLayout.LayoutParams(0, dp(36), 1f)
            }
            batchUpdBtnRef = batchUpdBtn
            toolbarRow2.addView(batchUpdBtn)
            toolbarRow2.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
            val batchDelBtn = makeActionButton("批量卸载", primary = false, danger = true) {
                runBatchRemoveExtraDicts()
            }.apply {
                isEnabled = !anyBusy && selectedExtraDictIds.isNotEmpty()
                alpha = if (isEnabled) 1f else 0.55f
                layoutParams = LinearLayout.LayoutParams(0, dp(36), 1f)
            }
            batchDelBtnRef = batchDelBtn
            toolbarRow2.addView(batchDelBtn)
            container.addView(toolbarRow2)

            for (i in 0 until dictArr.length()) {
                val d = dictArr.optJSONObject(i) ?: continue
                val id = d.optString("id")
                val name = d.optString("name")
                val desc = d.optString("description")
                val sizeLabel = d.optString("approx_size")
                val license = d.optString("license").takeIf { it.isNotEmpty() } ?: "CC-BY-4.0"
                val isCustom = d.optBoolean("is_custom", false)
                val installed = d.optBoolean("installed", false)
                val enabled = d.optBoolean("enabled", false)
                val entries = d.optInt("entry_count", 0)
                val loadedEntries = d.optInt("loaded_entries", entries)
                val truncated = d.optBoolean("truncated", false)

                val row = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                    setPadding(0, dp(8), 0, dp(8))
                }
                val isBusy = busyExtraDictIds.contains(id) || XingYuCoreHolder.dictBatchBusy.get()
                val cb = CheckBox(this).apply {
                    isChecked = selectedExtraDictIds.contains(id)
                    isEnabled = !isBusy
                    setOnCheckedChangeListener { _, checked ->
                        if (checked) selectedExtraDictIds.add(id) else selectedExtraDictIds.remove(id)
                        syncBatchButtonStates()
                    }
                }
                row.addView(cb)
                val meta = LinearLayout(this).apply {
                    orientation = LinearLayout.VERTICAL
                    layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
                }
                val badge = if (installed) {
                    if (enabled) {
                        if (truncated) "$license · 已启用 $loadedEntries/$entries 词" else "$license · 已启用 $loadedEntries 词"
                    } else {
                        "$license · 已下载(未启用)"
                    }
                } else {
                    "$license · $sizeLabel"
                }
                meta.addView(TextView(this).apply {
                    text = "$name（$badge）"
                    typeface = Typeface.DEFAULT_BOLD
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                    setTextColor(colorTextPrimary())
                })
                meta.addView(TextView(this).apply {
                    text = desc
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                    setTextColor(colorTextSecondary())
                })
                row.addView(meta)
                row.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
                if (!installed) {
                    row.addView(makeActionButton(if (busyExtraDictIds.contains(id)) "下载中" else "下载", primary = true) {
                        if (XingYuCoreHolder.dictBatchBusy.get() || !busyExtraDictIds.add(id)) return@makeActionButton
                        lastExtraDictStatusText = "正在下载「$name」($sizeLabel)…"
                        extraDictStatusTv?.text = lastExtraDictStatusText
                        extraDictsContainer?.let { populateExtraDictsCard(it) }
                        val h = nativeHandle
                        XingYuCoreHolder.coreIo.execute {
                            val res = runCatching { JSONObject(XingYuNative.installExtraDict(h, id)) }.getOrNull()
                            val ok = res?.optBoolean("ok", false) == true
                            val refreshed = if (ok) {
                                XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                                runCatching { JSONArray(XingYuNative.listExtraDictsJson(h)) }.getOrNull()
                            } else null
                            runOnUiThread {
                                busyExtraDictIds.remove(id)
                                if (isFinishing || isDestroyed) return@runOnUiThread
                                if (ok) {
                                    reloadDataAsync {
                                        if (refreshed != null) extraDictsCache = refreshed
                                        val isNowEnabled = refreshed?.let { arr ->
                                            (0 until arr.length()).any { idx ->
                                                val item = arr.optJSONObject(idx)
                                                item?.optString("id") == id && item.optBoolean("enabled", false)
                                            }
                                        } ?: false
                                        lastExtraDictStatusText = if (isNowEnabled) "已安装并启用「$name」" else "已安装「$name」（总开关未开启）"
                                        toast(lastExtraDictStatusText)
                                        extraDictsContainer?.let { populateExtraDictsCard(it) }
                                    }
                                } else {
                                    lastExtraDictStatusText = "下载失败：${res?.optString("error")}"
                                    extraDictsContainer?.let { populateExtraDictsCard(it) }
                                    extraDictStatusTv?.text = lastExtraDictStatusText
                                }
                            }
                        }
                    }.apply {
                        isEnabled = !isBusy
                        alpha = if (isBusy) 0.6f else 1f
                        setPadding(dp(6), 0, dp(6), 0)
                        layoutParams = LinearLayout.LayoutParams(dp(74), dp(38))
                    })
                } else {
                    row.addView(makeActionButton(if (enabled) "停用" else "启用", primary = !enabled) {
                        if (isBusy) return@makeActionButton
                        val wasMasterOff = !(settingsJson.optJSONObject("dict")?.optBoolean("use_extended_dicts", true) ?: true)
                        saveSettingsPatch(if (enabled) "已停用「$name」" else "已启用「$name」", onDone = { ok ->
                            if (ok) {
                                extraDictsCache = null
                                if (!enabled && wasMasterOff && activeTab == 0) {
                                    renderActiveTab()
                                }
                                refreshExtraDictsAsync()
                            }
                        }) { root ->
                            val dictObj = root.optJSONObject("dict") ?: JSONObject().also { root.put("dict", it) }
                            val curArr = dictObj.optJSONArray("enabled_extra_dicts") ?: JSONArray()
                            val nextList = ArrayList<String>()
                            for (j in 0 until curArr.length()) {
                                val v = curArr.optString(j)
                                if (v.isNotEmpty() && v != id) nextList.add(v)
                            }
                            if (!enabled) {
                                nextList.add(id)
                                // AND28: Enabling an individual extra dict also turns on dict.use_extended_dicts!
                                dictObj.put("use_extended_dicts", true)
                            }
                            dictObj.put("enabled_extra_dicts", JSONArray(nextList))
                        }
                    }.apply {
                        isEnabled = !isBusy
                        alpha = if (isBusy) 0.6f else 1f
                        setPadding(dp(6), 0, dp(6), 0)
                        layoutParams = LinearLayout.LayoutParams(dp(64), dp(38))
                    })
                    row.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
                    row.addView(makeActionButton(
                        if (busyExtraDictIds.contains(id)) "处理中" else if (isCustom) "删除" else "卸载",
                        primary = false,
                        danger = true
                    ) {
                        if (XingYuCoreHolder.dictBatchBusy.get() || !busyExtraDictIds.add(id)) return@makeActionButton
                        extraDictsContainer?.let { populateExtraDictsCard(it) }
                        val h = nativeHandle
                        XingYuCoreHolder.coreIo.execute {
                            val res = runCatching { JSONObject(XingYuNative.removeExtraDict(h, id)) }.getOrNull()
                            val ok = res?.optBoolean("ok", false) == true
                            val refreshed = if (ok) {
                                XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                                runCatching { JSONArray(XingYuNative.listExtraDictsJson(h)) }.getOrNull()
                            } else null
                            runOnUiThread {
                                busyExtraDictIds.remove(id)
                                if (isFinishing || isDestroyed) return@runOnUiThread
                                if (ok) {
                                    selectedExtraDictIds.remove(id)
                                    reloadDataAsync {
                                        if (refreshed != null) extraDictsCache = refreshed
                                        lastExtraDictStatusText = if (isCustom) "已删除「$name」" else "已卸载「$name」"
                                        toast(lastExtraDictStatusText)
                                        extraDictsContainer?.let { populateExtraDictsCard(it) }
                                    }
                                } else {
                                    lastExtraDictStatusText = "卸载失败：${res?.optString("error")}"
                                    extraDictsContainer?.let { populateExtraDictsCard(it) }
                                    extraDictStatusTv?.text = lastExtraDictStatusText
                                }
                            }
                        }
                    }.apply {
                        isEnabled = !isBusy
                        alpha = if (isBusy) 0.6f else 1f
                        setPadding(dp(6), 0, dp(6), 0)
                        layoutParams = LinearLayout.LayoutParams(dp(64), dp(38))
                    })
                }
                container.addView(row)
            }
        }
        container.addView(extraStatusTv)
    }

    private fun runManualUpdateInstalledDicts(onlyIds: List<String>) {
        val h = nativeHandle
        if (h == 0L || busyExtraDictIds.isNotEmpty()) return
        if (!XingYuCoreHolder.dictBatchBusy.compareAndSet(false, true)) return
        lastExtraDictStatusText = if (onlyIds.isEmpty()) {
            "正在检查并更新已安装官方词库…"
        } else {
            "正在检查并更新所选 ${onlyIds.size} 套官方词库…"
        }
        extraDictsContainer?.let { populateExtraDictsCard(it) }
        val csv = onlyIds.joinToString(",")
        val appCtx = applicationContext
        try {
            XingYuCoreHolder.scheduledUpdateExecutor.execute {
                var refreshed: JSONArray? = null
                try {
                    val res = runCatching { JSONObject(XingYuNative.updateInstalledExtraDictsJson(h, csv)) }.getOrNull()
                    // AND06: Parse ok, checked, updated, up_to_date, failed, summary accurately (never claim green success on failure!)
                    val ok = res?.optBoolean("ok", false) == true
                    val report = res?.optJSONObject("report")
                    val checked = report?.optInt("checked", 0) ?: 0
                    val updated = report?.optInt("updated", 0) ?: 0
                    val upToDate = report?.optInt("up_to_date", 0) ?: 0
                    val failed = report?.optInt("failed", 0) ?: 0
                    val rawSummary = report?.optString("summary")?.takeIf { it.isNotBlank() }
                        ?: res?.optString("error")?.takeIf { it.isNotBlank() }
                        ?: ""
                    val summary = when {
                        rawSummary.isNotEmpty() -> rawSummary
                        checked == 0 -> "当前未安装可更新的官方扩展词库"
                        failed > 0 && updated == 0 && upToDate == 0 -> "检查 $checked 套词库均失败，请检查网络连接"
                        failed > 0 -> "已更新 $updated 套，最新 $upToDate 套，失败 $failed 套"
                        updated > 0 -> "已更新 $updated 套词库，$upToDate 套已是最新"
                        else -> "全部 $upToDate 套已安装词库均为最新"
                    }
                    val allFailed = !ok || (checked > 0 && failed == checked && updated == 0)
                    val statusLine = when {
                        allFailed -> "更新失败：$summary"
                        failed > 0 -> "部分更新失败：$summary"
                        else -> summary
                    }
                    if (updated > 0) {
                        XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                    }
                    refreshed = runCatching { JSONArray(XingYuNative.listExtraDictsJson(h)) }.getOrNull()
                    val capturedRefreshed = refreshed
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        if (capturedRefreshed != null) extraDictsCache = capturedRefreshed
                        lastExtraDictStatusText = statusLine
                        toast(statusLine)
                        extraDictsContainer?.let { populateExtraDictsCard(it) }
                    }
                } finally {
                    XingYuCoreHolder.dictBatchBusy.set(false)
                    XingYuCoreHolder.notifyDictBatchStateChanged(refreshed)
                }
            }
        } catch (_: Throwable) {
            XingYuCoreHolder.dictBatchBusy.set(false)
            XingYuCoreHolder.notifyDictBatchStateChanged(null)
            lastExtraDictStatusText = "更新失败：任务调度异常"
            extraDictsContainer?.let { populateExtraDictsCard(it) }
        }
    }

    private fun runBatchDownloadExtraDicts() {
        val h = nativeHandle
        val dictArr = extraDictsCache ?: return
        if (h == 0L || busyExtraDictIds.isNotEmpty()) return
        val targets = ArrayList<Pair<String, String>>()
        for (i in 0 until dictArr.length()) {
            val d = dictArr.optJSONObject(i) ?: continue
            val id = d.optString("id")
            if (selectedExtraDictIds.contains(id) && !d.optBoolean("installed", false) && !d.optBoolean("is_custom", false)) {
                targets.add(id to d.optString("name", id))
            }
        }
        if (targets.isEmpty()) {
            toast("请先勾选尚未安装的官方扩展词库")
            return
        }
        if (!XingYuCoreHolder.dictBatchBusy.compareAndSet(false, true)) return
        lastExtraDictStatusText = "正在批量下载 ${targets.size} 套词库…"
        extraDictsContainer?.let { populateExtraDictsCard(it) }
        val appCtx = applicationContext
        try {
            XingYuCoreHolder.coreIo.execute {
                var refreshed: JSONArray? = null
                try {
                    var okCnt = 0
                    var failCnt = 0
                    targets.forEachIndexed { idx, (id, name) ->
                        runOnUiThread {
                            if (!isFinishing && !isDestroyed) {
                                lastExtraDictStatusText = "正在下载「$name」(${idx + 1}/${targets.size})…"
                                extraDictStatusTv?.text = lastExtraDictStatusText
                            }
                        }
                        val res = runCatching { JSONObject(XingYuNative.installExtraDict(h, id)) }.getOrNull()
                        if (res?.optBoolean("ok", false) == true) okCnt += 1 else failCnt += 1
                    }
                    if (okCnt > 0) {
                        XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                    }
                    refreshed = runCatching { JSONArray(XingYuNative.listExtraDictsJson(h)) }.getOrNull()
                    val capturedRefreshed = refreshed
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        reloadDataAsync {
                            if (capturedRefreshed != null) extraDictsCache = capturedRefreshed
                            lastExtraDictStatusText = if (failCnt == 0) {
                                "已批量安装 $okCnt 套词库"
                            } else {
                                "批量下载完成：成功 $okCnt 套，失败 $failCnt 套"
                            }
                            toast(lastExtraDictStatusText)
                            extraDictsContainer?.let { populateExtraDictsCard(it) }
                        }
                    }
                } finally {
                    XingYuCoreHolder.dictBatchBusy.set(false)
                    XingYuCoreHolder.notifyDictBatchStateChanged(refreshed)
                }
            }
        } catch (_: Throwable) {
            XingYuCoreHolder.dictBatchBusy.set(false)
            XingYuCoreHolder.notifyDictBatchStateChanged(null)
            extraDictsContainer?.let { populateExtraDictsCard(it) }
        }
    }

    private fun runBatchRemoveExtraDicts() {
        val h = nativeHandle
        val dictArr = extraDictsCache ?: return
        if (h == 0L || XingYuCoreHolder.dictBatchBusy.get() || busyExtraDictIds.isNotEmpty()) return
        val officialTargets = ArrayList<Pair<String, String>>()
        val customTargets = ArrayList<Pair<String, String>>()
        for (i in 0 until dictArr.length()) {
            val d = dictArr.optJSONObject(i) ?: continue
            val id = d.optString("id")
            if (selectedExtraDictIds.contains(id) && d.optBoolean("installed", false)) {
                val pair = id to d.optString("name", id)
                val isCustom = d.optBoolean("is_custom", false) || d.optString("source") == "custom"
                if (isCustom) customTargets.add(pair) else officialTargets.add(pair)
            }
        }
        if (officialTargets.isEmpty() && customTargets.isEmpty()) {
            toast("请先勾选已安装的词库")
            return
        }
        // AND05: Never silently delete custom user-imported dicts on bulk uninstall / "全选"!
        if (customTargets.isNotEmpty()) {
            val preview = customTargets.take(8).joinToString("\n") { "• ${it.second}" }
            val listText = if (customTargets.size > 8) "$preview\n…等共 ${customTargets.size} 套" else preview
            if (officialTargets.isNotEmpty()) {
                AlertDialog.Builder(this)
                    .setTitle("批量卸载确认")
                    .setMessage(
                        "所选词库包含 ${customTargets.size} 套本地导入的自定义词库：\n$listText\n\n" +
                            "自定义词库删除后无法重新下载。建议保留自定义词库仅卸载官方词库。"
                    )
                    .setPositiveButton("仅卸载官方词库（${officialTargets.size} 套）") { _, _ ->
                        executeBatchRemoveExtraDicts(officialTargets)
                    }
                    .setNeutralButton("全部删除（含自定义）") { _, _ ->
                        executeBatchRemoveExtraDicts(officialTargets + customTargets)
                    }
                    .setNegativeButton("取消", null)
                    .show()
            } else {
                AlertDialog.Builder(this)
                    .setTitle("永久删除自定义词库？")
                    .setMessage("将永久删除以下 ${customTargets.size} 套本地导入的自定义词库，删除后无法恢复：\n$listText")
                    .setPositiveButton("永久删除") { _, _ ->
                        executeBatchRemoveExtraDicts(customTargets)
                    }
                    .setNegativeButton("取消", null)
                    .show()
            }
            return
        }
        executeBatchRemoveExtraDicts(officialTargets)
    }

    private fun executeBatchRemoveExtraDicts(targets: List<Pair<String, String>>) {
        val h = nativeHandle
        if (h == 0L || targets.isEmpty() || busyExtraDictIds.isNotEmpty()) return
        if (!XingYuCoreHolder.dictBatchBusy.compareAndSet(false, true)) return
        lastExtraDictStatusText = "正在批量卸载 ${targets.size} 套词库…"
        extraDictsContainer?.let { populateExtraDictsCard(it) }
        val appCtx = applicationContext
        try {
            XingYuCoreHolder.coreIo.execute {
                var refreshed: JSONArray? = null
                try {
                    var okCnt = 0
                    var failCnt = 0
                    val removedIds = HashSet<String>()
                    targets.forEachIndexed { idx, (id, name) ->
                        runOnUiThread {
                            if (!isFinishing && !isDestroyed) {
                                lastExtraDictStatusText = "正在卸载「$name」(${idx + 1}/${targets.size})…"
                                extraDictStatusTv?.text = lastExtraDictStatusText
                            }
                        }
                        val res = runCatching { JSONObject(XingYuNative.removeExtraDict(h, id)) }.getOrNull()
                        if (res?.optBoolean("ok", false) == true) {
                            okCnt += 1
                            removedIds.add(id)
                        } else {
                            failCnt += 1
                        }
                    }
                    if (okCnt > 0) {
                        XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                    }
                    refreshed = runCatching { JSONArray(XingYuNative.listExtraDictsJson(h)) }.getOrNull()
                    val capturedRefreshed = refreshed
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        selectedExtraDictIds.removeAll(removedIds)
                        reloadDataAsync {
                            if (capturedRefreshed != null) extraDictsCache = capturedRefreshed
                            lastExtraDictStatusText = if (failCnt == 0) {
                                "已卸载 $okCnt 套词库"
                            } else {
                                "批量卸载完成：成功 $okCnt 套，失败 $failCnt 套"
                            }
                            toast(lastExtraDictStatusText)
                            extraDictsContainer?.let { populateExtraDictsCard(it) }
                        }
                    }
                } finally {
                    XingYuCoreHolder.dictBatchBusy.set(false)
                    XingYuCoreHolder.notifyDictBatchStateChanged(refreshed)
                }
            }
        } catch (_: Throwable) {
            XingYuCoreHolder.dictBatchBusy.set(false)
            XingYuCoreHolder.notifyDictBatchStateChanged(null)
            extraDictsContainer?.let { populateExtraDictsCard(it) }
        }
    }

    private fun renderSkinsTab() {
        val apObj = settingsJson.optJSONObject("appearance") ?: JSONObject().also { settingsJson.put("appearance", it) }
        val currentTheme = apObj.optString("theme", "porcelain_slate_light")
        val darkTheme = apObj.optString("dark_theme", "porcelain_slate_dark")
        val followSystem = apObj.optBoolean("follow_system_theme", true)
        val nightNow = isNightMode()
        val effectiveTheme = if (followSystem && nightNow) darkTheme else currentTheme

        val card = makeCard("主题皮肤")
        card.addView(makeSubtitle("点击任意皮肤即可实时生效。"))
        card.addView(makeSwitchRow("跟随系统深浅色外观", followSystem) { v ->
            saveSettingsPatch(if (v) "已开启跟随系统外观" else "已切换为固定皮肤") { root ->
                val ap = root.optJSONObject("appearance") ?: JSONObject().also { root.put("appearance", it) }
                ap.put("follow_system_theme", v)
            }
            renderActiveTab()
        })
        if (followSystem && nightNow) {
            card.addView(makeSubtitle("当前处于深色外观：选择浅色皮肤将切换为固定主题；选择深色皮肤将更新深色模式主题。"))
        }

        builtinSkins.forEach { preset ->
            val selected = preset.id == effectiveTheme
            val row = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(12), dp(10), dp(12), dp(10))
                background = roundedBox(
                    preset.panelBg,
                    if (selected) preset.accentColor else preset.panelBorder,
                    10f,
                    strokeWidthDp = if (selected) 2 else 1
                )
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT
                ).apply { topMargin = dp(8) }
                setOnClickListener {
                    val isDarkPreset = preset.category == "dark" || XingYuCoreHolder.isDarkColor(preset.panelBg)
                    val autoDisableFollow = followSystem && nightNow && !isDarkPreset
                    val msg = if (autoDisableFollow) {
                        "已切换皮肤「${preset.name}」（已关闭系统深色覆盖）"
                    } else {
                        "已切换皮肤「${preset.name}」"
                    }
                    saveSettingsPatch(msg) { root ->
                        val ap = root.optJSONObject("appearance") ?: JSONObject().also { root.put("appearance", it) }
                        if (followSystem && nightNow && isDarkPreset) {
                            ap.put("dark_theme", preset.id)
                        } else {
                            ap.put("theme", preset.id)
                            if (autoDisableFollow) {
                                ap.put("follow_system_theme", false)
                            }
                        }
                        ap.put("corner_radius", preset.cornerRadius)
                        ap.put("font_family", "system")
                    }
                    renderActiveTab()
                }
            }
            val meta = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            }
            meta.addView(TextView(this).apply {
                text = if (selected) "✓ ${preset.name}" else preset.name
                typeface = Typeface.DEFAULT_BOLD
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
                setTextColor(preset.textColor)
            })
            meta.addView(TextView(this).apply {
                text = preset.tagline
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setTextColor(preset.textColor)
                alpha = 0.72f
            })
            val previewChip = TextView(this).apply {
                text = "1.星语"
                typeface = Typeface.DEFAULT_BOLD
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                setTextColor(preset.hiliteText)
                setPadding(dp(10), dp(5), dp(10), dp(5))
                background = roundedBox(preset.hiliteBg, preset.accentColor, 7f)
            }
            row.addView(meta)
            row.addView(previewChip)
            card.addView(row)
        }
        contentContainer.addView(card)
    }

    private fun renderAiTab() {
        val aiObj = settingsJson.optJSONObject("ai") ?: JSONObject().also { settingsJson.put("ai", it) }
        val card = makeCard("AI 混输接口")
        card.addView(makeSubtitle("按需触发。仅在主动点击键盘 AI 按钮时发送当前编码，兼容 OpenAI、Ollama 及星语网关接口。"))

        // AND13b-1: Gate BOTH the ai.enabled consent toggle AND the endpoint/token form behind a valid
        // non-null settingsAccountKey AND idle migration state so toggling during migration or unknown state
        // can never set global aiRevokedPending while the underlying settings write is rejected!
        val formAccountKey = settingsAccountKey
        val migrationBusy = synchronized(legacyMigrationLock) { legacyMigrationInFlight }
        if (formAccountKey == null || migrationBusy) {
            card.addView(makeSubtitle(
                if (migrationBusy) "旧账号数据正在迁移中，完成后将自动刷新。"
                else "正在加载配置状态，请稍候或点击刷新。"
            ))
            card.addView(makeActionButton("刷新", primary = false) {
                reloadDataAsync { applied -> if (applied) renderActiveTab() }
            }.apply {
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(38)).apply {
                    topMargin = dp(8)
                }
            })
            contentContainer.addView(card)
            return
        }

        card.addView(makeSwitchRow("启用键盘 AI 混输按钮", aiObj.optBoolean("enabled", false)) { v ->
            val revokeGen = if (!v) {
                XingYuCoreHolder.markAiRevoked()
            } else {
                XingYuCoreHolder.currentAiRevokeGen()
            }
            saveSettingsPatch(consentField = "ai.enabled", aiRevokeGenAtEnqueue = revokeGen) { root ->
                (root.optJSONObject("ai") ?: JSONObject().also { root.put("ai", it) }).put("enabled", v)
            }
        })

        var savedOrigin = extractEndpointOrigin(aiObj.optString("endpoint_url"))
        var savedToken = aiObj.optString("api_token")
        // AND13C + AND13C-1: Bind unsaved draft token strictly to a valid http(s) origin when normalized token changes!
        var draftTokenBoundOrigin = extractBindableOrigin(aiObj.optString("endpoint_url"))
        var lastNormalizedDraftToken = savedToken.trim()
        val urlInput = makeFieldInput("接口地址（兼容 OpenAI / Ollama / 星语网关）", aiObj.optString("endpoint_url"))
        val modelInput = makeFieldInput("模型名称（如 qwen2.5:7b）", aiObj.optString("model_name"))
        val tokenInput = makeFieldInput("API 密钥（可选，仅存于本机）", savedToken, password = true)
        val timeoutInput = makeFieldInput("超时上限（毫秒，默认 2500，范围 500–15000）", aiObj.optInt("timeout_ms", 2500).toString()).apply {
            inputType = InputType.TYPE_CLASS_NUMBER
        }
        tokenInput.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                val norm = s?.toString()?.trim().orEmpty()
                if (norm.isNotEmpty() && norm != lastNormalizedDraftToken) {
                    lastNormalizedDraftToken = norm
                    draftTokenBoundOrigin = extractBindableOrigin(urlInput.text.toString().trim())
                } else if (norm.isEmpty()) {
                    lastNormalizedDraftToken = ""
                }
            }
        })
        val statusTv = makeSubtitle("")

        card.addView(makeSwitchRow("附带最近上文以提升语义准确度", aiObj.optBoolean("send_context", false)) { v ->
            saveSettingsPatch { root ->
                (root.optJSONObject("ai") ?: JSONObject().also { root.put("ai", it) }).put("send_context", v)
            }
        })
        card.addView(urlInput)
        card.addView(modelInput)
        card.addView(tokenInput)
        card.addView(timeoutInput)

        // AND13b + AND13C: Serialize AI credential save & health test strictly via `aiOpInFlight`, lock input fields
        // during save/test, and re-verify BOTH draft-token origin binding AND live disk origin inside `coreIo`!
        var saveBtnRef: TextView? = null
        var testBtnRef: TextView? = null
        fun setAiButtonsEnabled(enabled: Boolean) {
            aiOpInFlight = !enabled
            urlInput.isEnabled = enabled
            modelInput.isEnabled = enabled
            tokenInput.isEnabled = enabled
            timeoutInput.isEnabled = enabled
            saveBtnRef?.isEnabled = enabled
            saveBtnRef?.alpha = if (enabled) 1f else 0.5f
            testBtnRef?.isEnabled = enabled
            testBtnRef?.alpha = if (enabled) 1f else 0.5f
        }

        fun runSerializedAiSaveAndOptionalTest(runTest: Boolean) {
            if (aiOpInFlight) return
            val h = nativeHandle
            if (h == 0L) {
                statusTv.text = "❌ 核心引擎未加载"
                return
            }
            if (settingsAccountKey == null || settingsAccountKey != formAccountKey) {
                statusTv.text = "⚠️ 账号状态未就绪或已变更，正在刷新配置表单"
                reloadDataAsync { applied -> if (applied) renderActiveTab() }
                return
            }
            val expectedAcct: String = formAccountKey
            val startRevokeGen = XingYuCoreHolder.currentAiRevokeGen()
            val newUrl = urlInput.text.toString().trim()
            val newModelName = modelInput.text.toString().trim()
            val newOrigin = extractEndpointOrigin(newUrl)
            val rawToken = tokenInput.text.toString().trim()
            val parsedTimeoutMs = (timeoutInput.text.toString().trim().toIntOrNull() ?: 2500).coerceIn(500, 15000)

            val normalizeTok: (String) -> String = { raw ->
                val t = raw.trim()
                if (t.length > 7 && t.startsWith("bearer ", ignoreCase = true)) t.substring(7).trim() else t
            }
            val normRawToken = normalizeTok(rawToken)
            val normSavedToken = normalizeTok(savedToken)
            // AND13b + AND13C + X01: Enforce strict full-origin (scheme://host:port) binding whenever
            // draftTokenBoundOrigin is non-empty, AND never reuse ANY saved token (even sourceless savedOrigin=="")
            // onto a different origin (comparing normalized tokens so "Bearer " prefix cannot bypass!).
            val localOriginChanged = newOrigin != savedOrigin
            val draftBoundMismatch = normRawToken.isNotEmpty() &&
                draftTokenBoundOrigin.isNotEmpty() &&
                newOrigin != draftTokenBoundOrigin
            val localMustClear = draftBoundMismatch || (localOriginChanged && normSavedToken.isNotEmpty() && normRawToken == normSavedToken)
            val candidateToken = if (localMustClear) "" else rawToken
            validateAiEndpointTransport(newUrl, candidateToken)?.let { err ->
                statusTv.text = err
                return
            }
            if (runTest && !localMustClear) {
                val currentAiEnabled = settingsJson.optJSONObject("ai")?.optBoolean("enabled", false) == true
                if (!currentAiEnabled || XingYuCoreHolder.aiRevokedPending) {
                    statusTv.text = "⚠️ 请先开启上方「启用 AI 混输按钮」后再手动检测连通性"
                    return
                }
                if (newUrl.isEmpty()) {
                    statusTv.text = "⚠️ 请先填写 AI 推理接口地址"
                    return
                }
            }

            setAiButtonsEnabled(false)
            val scheme = runCatching { URI(newUrl).scheme?.lowercase() }.getOrNull() ?: ""
            statusTv.text = when {
                localMustClear -> "正在清除旧 API 密钥…"
                runTest && scheme == "http" -> "正在保存并测试局域网接口连接…"
                runTest -> "正在保存并测试接口连接…"
                else -> "正在保存配置…"
            }
            val appCtx = applicationContext
            XingYuCoreHolder.coreIo.execute {
                // AND13b: Verify non-null bound account session BEFORE writing so a queued legacy-session migration never gets clobbered!
                val liveAcct = XingYuCoreHolder.accountSessionKey(h)
                if (liveAcct == null || liveAcct != expectedAcct) {
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        setAiButtonsEnabled(true)
                        statusTv.text = "⚠️ 账号状态已变更，已取消旧表单保存"
                        reloadDataAsync { applied -> if (applied) renderActiveTab() }
                    }
                    return@execute
                }
                val liveSettings = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrNull()
                if (liveSettings == null) {
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        setAiButtonsEnabled(true)
                        statusTv.text = "❌ 读取最新配置失败，已中止操作"
                    }
                    return@execute
                }
                val liveAi = liveSettings.optJSONObject("ai") ?: JSONObject().also { liveSettings.put("ai", it) }
                val diskOrigin = extractEndpointOrigin(liveAi.optString("endpoint_url", ""))
                val normDiskToken = normalizeTok(liveAi.optString("api_token", ""))
                val liveOriginChanged = newOrigin != diskOrigin
                val mustClearOldToken = localMustClear || (liveOriginChanged && normDiskToken.isNotEmpty() && normRawToken == normDiskToken)
                val effectiveToken = if (mustClearOldToken) "" else rawToken

                validateAiEndpointTransport(newUrl, effectiveToken)?.let { err ->
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        setAiButtonsEnabled(true)
                        statusTv.text = err
                    }
                    return@execute
                }

                liveAi.put("endpoint_url", newUrl)
                liveAi.put("model_name", newModelName)
                liveAi.put("api_token", effectiveToken)
                liveAi.put("timeout_ms", parsedTimeoutMs)
                val savedOk = runCatching { XingYuNative.updateSettingsJson(h, liveSettings.toString()) == 1 }.getOrDefault(false)
                if (!savedOk) {
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        setAiButtonsEnabled(true)
                        statusTv.text = "❌ 保存配置失败，请重试"
                    }
                    return@execute
                }
                XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)

                if (mustClearOldToken) {
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        settingsJson = liveSettings
                        savedOrigin = newOrigin
                        savedToken = ""
                        draftTokenBoundOrigin = newOrigin
                        lastNormalizedDraftToken = ""
                        tokenInput.setText("")
                        setAiButtonsEnabled(true)
                        statusTv.text = "接口地址已变更，已清除旧 API 密钥。如需鉴权请重新填写。"
                    }
                    return@execute
                }

                if (!runTest) {
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        settingsJson = liveSettings
                        savedOrigin = newOrigin
                        savedToken = effectiveToken
                        draftTokenBoundOrigin = newOrigin
                        lastNormalizedDraftToken = effectiveToken
                        setAiButtonsEnabled(true)
                        statusTv.text = "配置已保存"
                        toast("AI 配置已保存")
                    }
                    return@execute
                }

                // AND13b: Re-verify account session, revoke generation, and live enabled flag BEFORE probing!
                val stillValid = XingYuCoreHolder.accountSessionKey(h) == expectedAcct &&
                    !XingYuCoreHolder.aiRevokedPending &&
                    XingYuCoreHolder.currentAiRevokeGen() == startRevokeGen &&
                    liveAi.optBoolean("enabled", false) &&
                    newUrl.isNotEmpty() &&
                    validateAiEndpointTransport(newUrl, effectiveToken) == null
                if (!stillValid) {
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        settingsJson = liveSettings
                        savedOrigin = newOrigin
                        savedToken = effectiveToken
                        draftTokenBoundOrigin = newOrigin
                        lastNormalizedDraftToken = effectiveToken
                        setAiButtonsEnabled(true)
                        statusTv.text = "AI 配置已变更或开关已关闭，已取消测试"
                    }
                    return@execute
                }
                val res = runCatching { JSONObject(XingYuNative.aiHealth(h)) }.getOrNull()
                runOnUiThread {
                    if (isFinishing || isDestroyed) return@runOnUiThread
                    settingsJson = liveSettings
                    savedOrigin = newOrigin
                    savedToken = effectiveToken
                    draftTokenBoundOrigin = extractBindableOrigin(newUrl)
                    lastNormalizedDraftToken = effectiveToken
                    setAiButtonsEnabled(true)
                    val ok = res?.optBoolean("reachable", false) == true
                    val ms = res?.optLong("latency_ms", 0) ?: 0
                    val detail = res?.optString("detail", "") ?: ""
                    statusTv.text = if (ok) "连接正常 · ${ms}ms" else "连接失败：$detail"
                }
            }
        }

        val btnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(10), 0, dp(4))
        }
        val saveBtn = makeActionButton("保存配置", primary = true) { runSerializedAiSaveAndOptionalTest(runTest = false) }
        val testBtn = makeActionButton("测试连接", primary = false) { runSerializedAiSaveAndOptionalTest(runTest = true) }
        saveBtnRef = saveBtn
        testBtnRef = testBtn
        btnRow.addView(saveBtn)
        btnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        btnRow.addView(testBtn)
        card.addView(btnRow)
        card.addView(statusTv)
        contentContainer.addView(card)

        renderVoiceSettingsCard()
    }

    private fun refreshLegacyMobileAiCacheAsync() {
        val appCtx = applicationContext
        XingYuCoreHolder.voiceModelExecutor.execute {
            val voiceRoot = File(XingYuCoreHolder.dataDir(appCtx), "voice_asr")
            val modelsDir = File(voiceRoot, "models")
            val downloadsDir = File(voiceRoot, "downloads")
            var cnt = 0
            var bytes = 0L
            // AND06: Match Rust `cleanup_legacy_mobile_ai_models` allowlist across BOTH `voice_asr/models/<ai_*>`
            // AND residual Track B archives / GGUFs / `.part` files in `voice_asr/downloads/`.
            for (modelId in legacyMobileAiModelIds) {
                val child = File(modelsDir, modelId)
                if (child.exists()) {
                    cnt += 1
                    child.walkTopDown().forEach { f ->
                        if (f.isFile) bytes += f.length()
                    }
                }
            }
            val downloadCandidates = LinkedHashSet<String>()
            for (baseName in legacyMobileAiDownloadBaseNames) {
                downloadCandidates.add(baseName)
                val dot = baseName.lastIndexOf('.')
                val extPart = if (dot > 0) baseName.substring(0, dot) + ".part" else "$baseName.part"
                downloadCandidates.add(extPart)
                downloadCandidates.add("$baseName.part")
            }
            for (name in downloadCandidates) {
                val cand = File(downloadsDir, name)
                if (cand.exists()) {
                    cnt += 1
                    if (cand.isFile) {
                        bytes += cand.length()
                    } else if (cand.isDirectory) {
                        cand.walkTopDown().forEach { f ->
                            if (f.isFile) bytes += f.length()
                        }
                    }
                }
            }
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                val changed = (!legacyMobileAiScanned || legacyMobileAiDirCount != cnt || legacyMobileAiBytes != bytes)
                legacyMobileAiScanned = true
                legacyMobileAiDirCount = cnt
                legacyMobileAiBytes = bytes
                if (changed && activeTab == 2) {
                    // AND04: Update ONLY the dedicated legacy-cache sub-container so unsaved AI/Voice inputs are never wiped!
                    legacyMobileAiCacheContainer?.let { populateLegacyMobileAiCacheSection(it) }
                }
            }
        }
    }

    private fun populateVoiceControlsSection(container: LinearLayout) {
        container.removeAllViews()
        val h = nativeHandle
        val voiceObj = settingsJson.optJSONObject("voice") ?: JSONObject().also { settingsJson.put("voice", it) }
        val statusObj = if (h != 0L) {
            runCatching { JSONObject(XingYuNative.voiceStatusJson(h)) }.getOrNull()
        } else null
        val modelsArr = statusObj?.optJSONArray("models") ?: org.json.JSONArray()
        val hasMicPerm = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED

        val permRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(6), 0, dp(6))
        }
        permRow.addView(makeActionButton(
            if (hasMicPerm) "麦克风已授权" else "授权麦克风权限",
            primary = !hasMicPerm,
        ) {
            if (!hasMicPerm) {
                micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
            } else {
                toast("麦克风权限已就绪，可在键盘中点击麦克风开始听写")
            }
        })
        container.addView(permRow)

        // Track A: On-demand lightweight Monolingual Base Dictation (keeps APK ~50 MB for OTA upgrades)
        container.addView(makeSwitchRow("启用基础离线听写（中 / 英 / 日）", voiceObj.optBoolean("base_enabled", true)) { v ->
            XingYuCoreHolder.voiceSettingsEditGen.incrementAndGet()
            saveSettingsPatch { root ->
                (root.optJSONObject("voice") ?: JSONObject().also { root.put("voice", it) }).put("base_enabled", v)
            }
        })

        // Mobile Voice Policy: ONLY lightweight Track A monolingual models (`base_zh` / `base_en` / `base_ja`)
        // are downloadable on Android; desktop-only local Track B models (`ai_sensevoice` / `ai_qwen3_*`) remain remote-only!
        val allowedBaseIds = setOf("base_zh", "base_en", "base_ja")
        fun addTrackABaseRow(m: JSONObject) {
            val mid = m.optString("id")
            if (mid !in allowedBaseIds) return
            val name = m.optString("name", mid)
            val installed = m.optBoolean("installed", false)
            val diskBytes = m.optLong("disk_bytes", 0L)
            val damaged = !installed && diskBytes > 0L
            val totalBytes = m.optLong("total_size_bytes", 0L)
            val sizeText = if (totalBytes > 0L) "（${formatUpdateMb(totalBytes)}）" else ""

            val row = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, dp(6), 0, dp(4))
            }
            val statusLabel = when {
                installed -> "$name$sizeText · 已就绪"
                damaged -> "$name · 已损坏（占 ${formatUpdateMb(diskBytes)}）"
                else -> "$name$sizeText · 未下载"
            }
            val infoTv = TextView(this).apply {
                text = statusLabel
                setTextColor(colorTextPrimary())
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            }
            row.addView(infoTv)

            if (installed) {
                val delBtn = makeActionButton(if (XingYuCoreHolder.voiceModelBusy) "处理中…" else "删除", primary = false, danger = true) {
                    if (XingYuCoreHolder.voiceModelBusy || h == 0L) return@makeActionButton
                    if (XingYuCoreHolder.startVoiceModelDelete(h, mid, name)) {
                        voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
                    }
                }.apply { layoutParams = LinearLayout.LayoutParams(dp(72), dp(34)) }
                row.addView(delBtn)
            } else if (damaged) {
                val repairBtn = makeActionButton(if (XingYuCoreHolder.voiceModelBusy) "处理中…" else "修复", primary = true) {
                    if (XingYuCoreHolder.voiceModelBusy || h == 0L) return@makeActionButton
                    val preEditGen = XingYuCoreHolder.voiceSettingsEditGen.get()
                    if (XingYuCoreHolder.startVoiceModelDeploy(h, mid, name, false, preEditGen)) {
                        voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
                    }
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(dp(64), dp(34)).apply { marginEnd = dp(6) }
                }
                val delBtn = makeActionButton(if (XingYuCoreHolder.voiceModelBusy) "…" else "删除", primary = false, danger = true) {
                    if (XingYuCoreHolder.voiceModelBusy || h == 0L) return@makeActionButton
                    if (XingYuCoreHolder.startVoiceModelDelete(h, mid, name)) {
                        voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
                    }
                }.apply { layoutParams = LinearLayout.LayoutParams(dp(64), dp(34)) }
                row.addView(repairBtn)
                row.addView(delBtn)
            } else {
                val dlBtn = makeActionButton(if (XingYuCoreHolder.voiceModelBusy) "下载中…" else "下载", primary = true) {
                    if (XingYuCoreHolder.voiceModelBusy || h == 0L) return@makeActionButton
                    val preEditGen = XingYuCoreHolder.voiceSettingsEditGen.get()
                    if (XingYuCoreHolder.startVoiceModelDeploy(h, mid, name, false, preEditGen)) {
                        voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
                    }
                }.apply { layoutParams = LinearLayout.LayoutParams(dp(72), dp(34)) }
                row.addView(dlBtn)
            }
            container.addView(row)
        }

        for (i in 0 until modelsArr.length()) {
            val m = modelsArr.optJSONObject(i) ?: continue
            if (m.optString("track") == "base") addTrackABaseRow(m)
        }

        // Track B: Remote / LAN Relay ONLY on Android (never render desktop local AI voice models!)
        container.addView(makeSwitchRow("启用 AI 语音听写（局域网中继 / 远程接口）", voiceObj.optBoolean("ai_mixed_enabled", false)) { v ->
            XingYuCoreHolder.voiceSettingsEditGen.incrementAndGet()
            // R304: Immediately block remote voice uploads when disabling Track B until disk commit + IME reload confirm!
            val vRevokeGen = if (!v) XingYuCoreHolder.markVoiceRemoteRevoked() else XingYuCoreHolder.currentVoiceRemoteRevokeGen()
            saveSettingsPatch(voiceRemoteRevokeGenAtEnqueue = vRevokeGen) { root ->
                (root.optJSONObject("voice") ?: JSONObject().also { root.put("voice", it) }).put("ai_mixed_enabled", v)
            }
        })

        val curVar = voiceObj.optString("mandarin_variant", "auto")
        val varRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(4), 0, dp(6))
        }
        listOf("auto" to "自动简繁", "zh_cn" to "大陆简体", "zh_tw" to "台湾正体").forEachIndexed { idx, (code, label) ->
            if (idx > 0) varRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
            varRow.addView(makeActionButton(label, primary = curVar == code) {
                XingYuCoreHolder.voiceSettingsEditGen.incrementAndGet()
                // R306: Never mutate process-level variant override before disk save succeeds!
                saveSettingsPatch(onDone = { ok ->
                    if (ok && activeTab == 2) {
                        voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
                    }
                }) { root ->
                    (root.optJSONObject("voice") ?: JSONObject().also { root.put("voice", it) }).put("mandarin_variant", code)
                }
            })
        }
        container.addView(varRow)
    }

    private fun populateLegacyMobileAiCacheSection(container: LinearLayout) {
        container.removeAllViews()
        val h = nativeHandle
        if (legacyMobileAiDirCount <= 0 && legacyMobileAiStatusText.isEmpty()) return
        if (legacyMobileAiStatusText.isNotEmpty()) {
            container.addView(makeSubtitle(legacyMobileAiStatusText))
        }
        if (legacyMobileAiDirCount <= 0) return
        val sizeLabel = if (legacyMobileAiBytes > 0L) "（约 ${formatUpdateMb(legacyMobileAiBytes)}）" else ""
        container.addView(makeSubtitle("检测到旧版本残留的本地语音模型缓存$sizeLabel，可一键清理以释放存储空间。"))
        container.addView(makeActionButton(
            if (legacyMobileAiCleaning) "正在清理…" else "清理旧版模型缓存$sizeLabel",
            primary = false,
            danger = true,
        ) {
            if (legacyMobileAiCleaning || h == 0L) return@makeActionButton
            legacyMobileAiCleaning = true
            legacyMobileAiCacheContainer?.let { populateLegacyMobileAiCacheSection(it) }
            XingYuCoreHolder.voiceModelExecutor.execute {
                val res = runCatching { JSONObject(XingYuNative.cleanupLegacyMobileAiModelsJson(h)) }.getOrNull()
                val ok = res?.optBoolean("ok", false) == true
                val freed = res?.optLong("freed_bytes", 0L) ?: 0L
                val errsArr = res?.optJSONArray("errors")
                val errList = ArrayList<String>()
                if (errsArr != null) {
                    for (i in 0 until errsArr.length()) {
                        val s = errsArr.optString(i).trim()
                        if (s.isNotEmpty()) errList.add(s)
                    }
                }
                runOnUiThread {
                    legacyMobileAiCleaning = false
                    if (isFinishing || isDestroyed) return@runOnUiThread
                    if (ok && errList.isEmpty()) {
                        legacyMobileAiDirCount = 0
                        legacyMobileAiBytes = 0L
                        legacyMobileAiStatusText = ""
                        toast("已清理旧版模型缓存，释放 ${formatUpdateMb(freed)}")
                    } else {
                        val errDetail = if (errList.isNotEmpty()) {
                            val more = if (errList.size > 1) " 等 ${errList.size} 项" else ""
                            "（${errList.first()}$more）"
                        } else {
                            ""
                        }
                        val msg = if (freed > 0L) {
                            "已释放 ${formatUpdateMb(freed)}，但部分旧版模型缓存清理失败$errDetail，请重试"
                        } else {
                            "清理旧版模型缓存失败$errDetail，请重试"
                        }
                        legacyMobileAiStatusText = msg
                        toast(msg)
                    }
                    legacyMobileAiCacheContainer?.let { populateLegacyMobileAiCacheSection(it) }
                    refreshLegacyMobileAiCacheAsync()
                }
            }
        }.apply {
            isEnabled = !legacyMobileAiCleaning
            alpha = if (legacyMobileAiCleaning) 0.55f else 1f
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(38),
            ).apply { topMargin = dp(6) }
        })
    }

    private fun renderVoiceSettingsCard() {
        val voiceObj = settingsJson.optJSONObject("voice") ?: JSONObject().also { settingsJson.put("voice", it) }

        val vCard = makeCard("语音听写")
        vCard.addView(makeSubtitle("支持按需下载轻量级中 / 英 / 日基础离线语音（保持安装包精简）；如需多语混输或方言识别，请配置局域网中继或远程语音接口。"))

        val vStatusTv = makeSubtitle(XingYuCoreHolder.voiceOpMessage)
        vStatusTv.visibility = if (XingYuCoreHolder.voiceOpMessage.isNotEmpty() || XingYuCoreHolder.voiceModelBusy) View.VISIBLE else View.GONE
        activeVoiceStatusTv = vStatusTv
        vCard.addView(vStatusTv)

        val vProgBar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 100
            isIndeterminate = XingYuCoreHolder.voiceLastIndeterminate
            if (!isIndeterminate) progress = XingYuCoreHolder.voiceLastPct
            visibility = if (XingYuCoreHolder.voiceModelBusy) View.VISIBLE else View.GONE
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(6)).apply {
                topMargin = dp(4)
                bottomMargin = dp(6)
            }
        }
        activeVoiceProgressBar = vProgBar
        vCard.addView(vProgBar)

        // B03 + AND04: Register process-wide voice deploy listener updating ONLY the voice controls sub-container
        // so unsaved edits in the AI card or LAN Relay fields above/below are never wiped!
        val vListener: (XingYuCoreHolder.VoiceDeployUiEvent) -> Unit = { ev ->
            if (!isFinishing && !isDestroyed) {
                activeVoiceStatusTv?.let { tv ->
                    tv.text = ev.message
                    tv.visibility = if (ev.message.isNotEmpty() || ev.busy) View.VISIBLE else View.GONE
                }
                activeVoiceProgressBar?.let { pb ->
                    pb.visibility = if (ev.busy) View.VISIBLE else View.GONE
                    pb.isIndeterminate = ev.indeterminate
                    if (!ev.indeterminate) pb.progress = ev.pct
                }
                activeVoiceCancelBtn?.visibility = if (ev.downloading) View.VISIBLE else View.GONE
                if (ev.finishedOk != null) {
                    val mid = ev.finishedModelId
                    // N15: Compare against process-wide XingYuCoreHolder.voiceSettingsEditGen (survives Activity recreation!)
                    if (ev.finishedOk && mid != null && XingYuCoreHolder.voiceSettingsEditGen.get() == ev.preEditGen) {
                        saveSettingsPatch(onDone = { savedOk ->
                            if (savedOk && activeTab == 2) {
                                voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
                            }
                        }) { root ->
                            val vo = root.optJSONObject("voice") ?: JSONObject().also { root.put("voice", it) }
                            if (ev.finishedIsAiTrack) {
                                if (!vo.optBoolean("ai_mixed_enabled", false)) {
                                    vo.put("ai_model_id", mid)
                                    vo.put("ai_mixed_enabled", true)
                                }
                            } else if (!vo.optBoolean("base_enabled", false)) {
                                vo.put("base_enabled", true)
                            }
                        }
                    } else if (activeTab == 2) {
                        voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
                    }
                }
            }
        }
        myVoiceUiListener = vListener
        XingYuCoreHolder.setVoiceUiListener(vListener)

        // B03: Explicit cancel button delegating to process-wide XingYuCoreHolder (survives Activity destroy & pre-taskId cancel!)
        val vCancelBtn = makeActionButton("取消当前语音模型下载", primary = false, danger = true) {
            if (!XingYuCoreHolder.voiceDownloading) return@makeActionButton
            val msg = XingYuCoreHolder.cancelVoiceModelDeploy()
            activeVoiceStatusTv?.text = msg
        }.apply {
            visibility = if (XingYuCoreHolder.voiceDownloading) View.VISIBLE else View.GONE
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(34)).apply {
                bottomMargin = dp(6)
            }
        }
        activeVoiceCancelBtn = vCancelBtn
        vCard.addView(vCancelBtn)

        val voiceControlsBox = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        voiceStatusCardContainer = voiceControlsBox
        populateVoiceControlsSection(voiceControlsBox)
        vCard.addView(voiceControlsBox)

        // LAN Relay / Custom API (exclusive Track B backend on mobile)
        val isCustom = voiceObj.optString("ai_model_id", "ai_custom_api") == "ai_custom_api"
        vCard.addView(makeSubtitle("局域网电脑中继或远程语音接口："))
        var savedVoiceOrigin = extractEndpointOrigin(voiceObj.optString("custom_api_url", ""))
        var savedVoiceToken = voiceObj.optString("custom_api_token", "")
        var draftVoiceTokenBoundOrigin = extractBindableOrigin(voiceObj.optString("custom_api_url", ""))
        var lastNormVoiceToken = savedVoiceToken.trim()
        val lanUrlInput = makeFieldInput(
            "接口地址（如 http://192.168.1.50:18793/v1/audio/transcriptions）",
            voiceObj.optString("custom_api_url", ""),
        )
        val lanTokInput = makeFieldInput(
            "访问令牌 / API 密钥",
            savedVoiceToken,
            password = true,
        )
        lanTokInput.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                val norm = s?.toString()?.trim().orEmpty()
                if (norm.isNotEmpty() && norm != lastNormVoiceToken) {
                    lastNormVoiceToken = norm
                    draftVoiceTokenBoundOrigin = extractBindableOrigin(lanUrlInput.text.toString().trim())
                } else if (norm.isEmpty()) {
                    lastNormVoiceToken = ""
                }
            }
        })
        vCard.addView(lanUrlInput)
        vCard.addView(lanTokInput)
        val lanBtnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(2))
        }
        lateinit var lanSaveBtn: Button
        lanSaveBtn = makeActionButton(if (isCustom) "保存语音接口配置" else "启用远程语音接口", primary = true) {
            val u = lanUrlInput.text.toString().trim()
            val rawTok = lanTokInput.text.toString().trim()
            if (u.isEmpty()) {
                toast("请先填写局域网中继或远程语音接口地址")
                return@makeActionButton
            }
            val normalizeTok: (String) -> String = { raw ->
                val t = raw.trim()
                if (t.length > 7 && t.startsWith("bearer ", ignoreCase = true)) t.substring(7).trim() else t
            }
            val newOrigin = extractEndpointOrigin(u)
            val normRaw = normalizeTok(rawTok)
            val normSaved = normalizeTok(savedVoiceToken)
            // A16 + N18: Clear cross-origin stale token AND persist normalized token without duplicate "Bearer "!
            val originChanged = newOrigin != savedVoiceOrigin
            val draftMismatch = normRaw.isNotEmpty() &&
                draftVoiceTokenBoundOrigin.isNotEmpty() &&
                newOrigin != draftVoiceTokenBoundOrigin
            val mustClear = draftMismatch || (originChanged && normSaved.isNotEmpty() && normRaw == normSaved)
            val effectiveTok = if (mustClear) "" else normRaw
            if (mustClear) {
                lanTokInput.setText("")
                savedVoiceToken = ""
                lastNormVoiceToken = ""
                draftVoiceTokenBoundOrigin = newOrigin
            } else {
                savedVoiceToken = effectiveTok
                lastNormVoiceToken = effectiveTok
                draftVoiceTokenBoundOrigin = extractBindableOrigin(u)
            }
            savedVoiceOrigin = newOrigin
            XingYuCoreHolder.voiceSettingsEditGen.incrementAndGet()
            // R304 + N04: Pause remote uploads while ANY custom API URL change (origin or path!) is committing!
            val vRevokeGen = XingYuCoreHolder.markVoiceRemoteRevoked()
            // N05 + AND04: Refresh ONLY voice controls sub-container from saved settings (preserving AI card unsaved edits!)
            saveSettingsPatch(
                toastMsg = if (mustClear) {
                    "接口地址已变更，已清除旧密钥，请重新填写并保存"
                } else {
                    "语音接口配置已保存"
                },
                voiceRemoteRevokeGenAtEnqueue = vRevokeGen,
                onDone = { ok ->
                    if (ok && activeTab == 2) {
                        lanSaveBtn.text = "保存语音接口配置"
                        voiceStatusCardContainer?.let { populateVoiceControlsSection(it) }
                    }
                },
            ) { root ->
                val vo = root.optJSONObject("voice") ?: JSONObject().also { root.put("voice", it) }
                vo.put("ai_model_id", "ai_custom_api")
                vo.put("ai_mixed_enabled", true)
                vo.put("custom_api_url", u)
                vo.put("custom_api_token", effectiveTok)
            }
        }
        lanBtnRow.addView(lanSaveBtn)
        vCard.addView(lanBtnRow)

        // AND07 / B10 / AND04: Dedicated sub-container for stranded legacy local AI voice model cache cleanup
        val legacyBox = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        legacyMobileAiCacheContainer = legacyBox
        populateLegacyMobileAiCacheSection(legacyBox)
        vCard.addView(legacyBox)

        contentContainer.addView(vCard)
    }

    private fun currentAppVersion(): String = cachedAppVersion

    private fun computeAppVersion(): String = XingYuCoreHolder.computeAppVersion(this)

    private fun isOfficialReleaseSigned(): Boolean = cachedOfficialSigned

    @Suppress("DEPRECATION")
    private fun computeOfficialReleaseSigned(): Boolean {
        return runCatching {
            val certs = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                val info = packageManager.getPackageInfo(
                    packageName,
                    android.content.pm.PackageManager.GET_SIGNING_CERTIFICATES
                )
                val si = info.signingInfo ?: return@runCatching false
                // AND04: Require exact single current APK signer match (never accept rotated historical or multi-signer partial match)
                if (si.hasMultipleSigners()) return@runCatching false
                si.apkContentsSigners
            } else {
                packageManager.getPackageInfo(
                    packageName,
                    android.content.pm.PackageManager.GET_SIGNATURES
                ).signatures
            } ?: return@runCatching false
            if (certs.size != 1) return@runCatching false
            val md = MessageDigest.getInstance("SHA-256")
            val hex = md.digest(certs[0].toByteArray()).joinToString("") { "%02x".format(it) }
            hex == OFFICIAL_RELEASE_CERT_SHA256
        }.getOrDefault(false)
    }

    private fun sha256File(file: File, maxBytes: Long): String {
        require(file.isFile && file.length() <= maxBytes) { "安装包体积异常" }
        val md = MessageDigest.getInstance("SHA-256")
        val buf = ByteArray(64 * 1024)
        var total = 0L
        FileInputStream(file).use { ins ->
            while (true) {
                val n = ins.read(buf)
                if (n <= 0) break
                total += n
                require(total <= maxBytes) { "安装包体积超出安全限制" }
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    private fun fetchAndroidUpdate(): AndroidUpdateInfo = XingYuCoreHolder.fetchAndroidUpdate(this)

    private fun formatUpdateMb(bytes: Long): String =
        String.format("%.1f MB", bytes / (1024.0 * 1024.0))

    private fun formatUpdateSpeed(bps: Long): String = when {
        bps >= 1024L * 1024L -> String.format("%.1f MB/s", bps / (1024.0 * 1024.0))
        bps >= 1024L -> String.format("%.0f KB/s", bps / 1024.0)
        else -> "$bps B/s"
    }

    private fun downloadVerifiedApk(
        info: AndroidUpdateInfo,
        isCancelled: () -> Boolean = { false },
        onProgress: (downloadedBytes: Long, totalBytes: Long, speedBps: Long, stage: String) -> Unit = { _, _, _, _ -> },
    ): File = synchronized(updateDownloadLock) {
        if (isCancelled()) throw CancellationException("已取消更新")
        val maxApkBytes = 512L * 1024L * 1024L
        XingYuCoreHolder.validateReleaseDownloadUrl(info.apkUrl)
        require(info.apkName == "XingYuIME-${info.latestVersion}-Android-arm64.apk") { "安装包校验失败" }
        require(info.expectedSha256.length == 64) { "安装包完整性校验信息无效" }

        val updatesDir = File(cacheDir, "updates").apply { mkdirs() }
        val finalFile = File(updatesDir, info.apkName)
        if (finalFile.isFile) {
            val existingHash = runCatching { sha256File(finalFile, maxApkBytes) }.getOrNull()
            if (existingHash == info.expectedSha256) {
                val sz = finalFile.length()
                onProgress(sz, sz, 0L, "cached")
                return@synchronized finalFile
            }
            finalFile.delete()
        }

        val partFile = File(updatesDir, "${info.apkName}.${UUID.randomUUID()}.part")
        val conn = XingYuCoreHolder.openVerifiedHttps(this, info.apkUrl, allowReleaseRedirects = true, readTimeoutMs = 120_000)
        try {
            if (isCancelled()) throw CancellationException("已取消更新")
            val code = conn.responseCode
            require(code in 200..299) { "下载安装包返回 HTTP $code" }
            val cl = conn.contentLengthLong
            if (cl > maxApkBytes) throw IllegalStateException("安装包体积超出安全限制")
            val totalBytes = when {
                cl > 0L -> cl
                info.apkSize > 0L -> info.apkSize
                else -> 0L
            }
            val md = MessageDigest.getInstance("SHA-256")
            var written = 0L
            val startNs = System.nanoTime()
            var winNs = startNs
            var winBytes = 0L
            var speedBps = 0L
            var lastEmitNs = 0L
            onProgress(0L, totalBytes, 0L, "downloading")
            conn.inputStream.use { ins ->
                FileOutputStream(partFile).use { fos ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        if (isCancelled()) throw CancellationException("已取消更新")
                        val n = ins.read(buf)
                        if (n <= 0) break
                        written += n
                        if (written > maxApkBytes) throw IllegalStateException("安装包体积超出安全限制")
                        md.update(buf, 0, n)
                        fos.write(buf, 0, n)

                        val nowNs = System.nanoTime()
                        val winSec = (nowNs - winNs) / 1_000_000_000.0
                        if (winSec >= 0.25) {
                            val inst = ((written - winBytes).coerceAtLeast(0L) / winSec).toLong()
                            speedBps = if (speedBps > 0L) (speedBps * 0.6 + inst * 0.4).toLong() else inst
                            winNs = nowNs
                            winBytes = written
                        } else if (speedBps == 0L) {
                            val totSec = (nowNs - startNs) / 1_000_000_000.0
                            if (totSec >= 0.05) {
                                speedBps = (written / totSec).toLong()
                            }
                        }
                        if (lastEmitNs == 0L || nowNs - lastEmitNs >= 120_000_000L) {
                            lastEmitNs = nowNs
                            val effTotal = if (totalBytes >= written) totalBytes else 0L
                            onProgress(written, effTotal, speedBps, "downloading")
                        }
                    }
                    fos.fd.sync()
                }
            }
            if (isCancelled()) throw CancellationException("已取消更新")
            val finalTotal = if (totalBytes > 0L) totalBytes else written
            onProgress(written, finalTotal, 0L, "verifying")
            val actual = md.digest().joinToString("") { "%02x".format(it) }
            if (actual != info.expectedSha256) {
                partFile.delete()
                throw SecurityException("安装包完整性校验未通过，已删除异常文件")
            }
            if (isCancelled()) throw CancellationException("已取消更新")
            if (finalFile.exists()) finalFile.delete()
            if (!partFile.renameTo(finalFile)) {
                partFile.delete()
                throw IllegalStateException("保存安装包失败")
            }
            // Under process-wide updateDownloadLock, safe to remove obsolete cached APKs & orphaned temp parts
            updatesDir.listFiles()?.forEach { f ->
                if (f.name != finalFile.name && (f.name.endsWith(".part") || f.name.endsWith(".apk"))) {
                    f.delete()
                }
            }
            return@synchronized finalFile
        } catch (t: Throwable) {
            partFile.delete()
            throw t
        } finally {
            conn.disconnect()
        }
    }

    private fun isAutoUpdateAppEnabled(): Boolean {
        return settingsJson.optJSONObject("advanced")?.optBoolean("auto_update_app", true) ?: true
    }

    private fun hasPostNotificationsPermission(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
    }

    private fun requestPostNotificationsPermission(allowOpenSettingsFallback: Boolean) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || hasPostNotificationsPermission()) return
        val canAskInApp = !notifPermRequestedOnce ||
            shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)
        if (canAskInApp) {
            notifPermRequestedOnce = true
            notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        } else if (allowOpenSettingsFallback) {
            runCatching {
                val intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
                    putExtra(Settings.EXTRA_APP_PACKAGE, packageName)
                }
                startActivity(intent)
            }.onFailure {
                runCatching {
                    startActivity(
                        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName"))
                    )
                }
            }
        }
    }

    private fun runScheduledAutoUpdatesIfDue() {
        val h = nativeHandle
        if (h == 0L || !XingYuCoreHolder.nativeAvailable) return
        // R2-05 + B05: Honor live `auto_update_app` BEFORE acting on any persisted pending update!
        if (isAutoUpdateAppEnabled()) {
            val pending = XingYuCoreHolder.loadValidPendingAppUpdate(applicationContext)
            if (pending != null && !updateBusy && dismissedAutoUpdateVersion != pending.latestVersion) {
                cachedUpdate = pending
                showAutoUpdateProgressDialog(pending)
            }
        }
        // AND01/AND02: Delegate to process-wide coordinator (runs daily extra-dict check independently of APK update!)
        XingYuCoreHolder.runScheduledAutoUpdates(
            context = applicationContext,
            handle = h,
            postSystemNotification = false,
            onAppUpdateFound = { fetched ->
                runOnUiThread {
                    if (!isFinishing && !isDestroyed) {
                        cachedUpdate = fetched
                        if (isAutoUpdateAppEnabled() && !updateBusy && dismissedAutoUpdateVersion != fetched.latestVersion) {
                            showAutoUpdateProgressDialog(fetched)
                        }
                    }
                }
            },
            onDictsUpdated = { refreshed ->
                runOnUiThread {
                    if (isFinishing || isDestroyed) return@runOnUiThread
                    if (refreshed != null) {
                        extraDictsCache = refreshed
                    }
                    // AND03: Process-level dictBatchStateListener refreshes active UI; only fallback-refresh if needed.
                    if (activeTab == 0 && lastRenderedDictBatchBusy != XingYuCoreHolder.dictBatchBusy.get()) {
                        extraDictsContainer?.let { populateExtraDictsCard(it) }
                    }
                }
            },
        )
    }

    private fun showAutoUpdateProgressDialog(info: AndroidUpdateInfo) {
        if (isFinishing || isDestroyed || updateBusy) return
        runCatching { activeAutoUpdateDialog?.dismiss() }
        activeAutoUpdateDialog = null
        activeAutoUpdateCancelFlag?.set(true)
        activeAutoUpdateCancelFlag = null

        val officialSigned = isOfficialReleaseSigned()
        val mbText = if (info.apkSize > 0L) "（${formatUpdateMb(info.apkSize)}）" else ""
        if (!officialSigned) {
            val dlg = AlertDialog.Builder(this)
                .setTitle("发现新版本 v${info.latestVersion}")
                .setMessage("发现正式版 v${info.latestVersion}$mbText。\n当前为非官方签名版本，建议先备份个人数据再前往发布页手动安装。")
                .setPositiveButton("前往发布页") { _, _ ->
                    dismissedAutoUpdateVersion = info.latestVersion
                    XingYuCoreHolder.clearPendingAppUpdate(applicationContext)
                    runCatching {
                        startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/swy2018/XingYuIME/releases/latest")))
                    }
                }
                .setNegativeButton("稍后") { _, _ ->
                    dismissedAutoUpdateVersion = info.latestVersion
                    XingYuCoreHolder.clearPendingAppUpdate(applicationContext)
                }
                .create()
            activeAutoUpdateDialog = dlg
            dlg.show()
            return
        }

        val updateToken = XingYuCoreHolder.tryBeginAppUpdate() ?: return
        val cancelFlag = AtomicBoolean(false)
        activeAutoUpdateCancelFlag = cancelFlag

        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(14), dp(20), dp(8))
        }
        val statusTv = TextView(this).apply {
            text = "正在下载 v${info.latestVersion}$mbText…"
            setTextColor(colorTextPrimary())
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
        }
        val progBar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 100
            isIndeterminate = (info.apkSize <= 0L)
            progress = 0
            progressTintList = ColorStateList.valueOf(Color.parseColor("#2563EB"))
            indeterminateTintList = ColorStateList.valueOf(Color.parseColor("#2563EB"))
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(8),
            ).apply {
                topMargin = dp(12)
                bottomMargin = dp(6)
            }
        }
        val detailTv = TextView(this).apply {
            text = "正在连接更新服务器…"
            setTextColor(colorTextSecondary())
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        }
        box.addView(statusTv)
        box.addView(progBar)
        box.addView(detailTv)

        val dlg = AlertDialog.Builder(this)
            .setTitle("软件更新 · v${info.latestVersion}")
            .setView(box)
            .setCancelable(false)
            .setNegativeButton("取消") { dialog, _ ->
                cancelFlag.set(true)
                dismissedAutoUpdateVersion = info.latestVersion
                XingYuCoreHolder.clearPendingAppUpdate(applicationContext)
                dialog.dismiss()
            }
            .create()
        try {
            activeAutoUpdateDialog = dlg
            dlg.show()
            XingYuCoreHolder.appUpdateExecutor.execute {
                val result = try {
                    runCatching {
                        downloadVerifiedApk(info, isCancelled = { cancelFlag.get() }) { downloaded, total, speedBps, stage ->
                            val pct: Int
                            val detail: String
                            val status: String
                            when (stage) {
                                "cached" -> {
                                    pct = 100
                                    detail = "100% · 已使用本地缓存"
                                    status = "安装包已就绪，准备安装…"
                                }
                                "verifying" -> {
                                    pct = 100
                                    detail = "100% · 正在校验安装包完整性…"
                                    status = "下载完成，正在校验完整性…"
                                }
                                else -> {
                                    val speedPart = if (speedBps > 0L) " · ${formatUpdateSpeed(speedBps)}" else ""
                                    if (total > 0L) {
                                        pct = ((downloaded * 100L) / total).toInt().coerceIn(0, 99)
                                        detail = "$pct% · ${formatUpdateMb(downloaded)} / ${formatUpdateMb(total)}$speedPart"
                                        status = "正在下载 v${info.latestVersion}… $pct%"
                                    } else {
                                        pct = -2
                                        detail = "${formatUpdateMb(downloaded)}$speedPart"
                                        status = "正在下载 v${info.latestVersion}…"
                                    }
                                }
                            }
                            runOnUiThread {
                                if (isFinishing || isDestroyed || cancelFlag.get()) return@runOnUiThread
                                statusTv.text = status
                                detailTv.text = detail
                                if (pct == -2) {
                                    progBar.isIndeterminate = true
                                } else {
                                    progBar.isIndeterminate = false
                                    progBar.progress = pct.coerceIn(0, 100)
                                }
                            }
                        }
                    }
                } finally {
                    // R3-05: Always release process-wide lock in worker finally even if Activity is destroyed!
                    XingYuCoreHolder.endAppUpdate(updateToken)
                }
                runOnUiThread {
                    if (activeAutoUpdateCancelFlag === cancelFlag) {
                        activeAutoUpdateCancelFlag = null
                    }
                    if (isFinishing || isDestroyed) return@runOnUiThread
                    if (cancelFlag.get()) {
                        runCatching { dlg.dismiss() }
                        if (activeAutoUpdateDialog === dlg) activeAutoUpdateDialog = null
                        toast("已取消本次更新")
                        return@runOnUiThread
                    }
                    result.onSuccess { apkFile ->
                        runCatching { dlg.dismiss() }
                        if (activeAutoUpdateDialog === dlg) activeAutoUpdateDialog = null
                        // AND05: Only consume pendingAppUpdate and launch installer when Activity is foreground RESUMED;
                        // if backgrounded/paused, keep pendingAppUpdate persisted so onResume/next open installs the verified cached APK!
                        if (!lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
                            updateStatusMessage = "安装包已下载并校验完成，返回应用后将继续安装。"
                            if (activeTab == 3) renderActiveTab()
                            return@onSuccess
                        }
                        dismissedAutoUpdateVersion = info.latestVersion
                        XingYuCoreHolder.clearPendingAppUpdate(applicationContext)
                        updateStatusMessage = "安装包校验通过，正在打开系统安装程序…"
                        if (activeTab == 3) renderActiveTab()
                        launchVerifiedApkInstall(apkFile)
                    }.onFailure { err ->
                        if (err is CancellationException) {
                            runCatching { dlg.dismiss() }
                            if (activeAutoUpdateDialog === dlg) activeAutoUpdateDialog = null
                            return@onFailure
                        }
                        statusTv.text = "更新失败：${err.message ?: "网络或校验异常"}"
                        detailTv.text = "可关闭后在「更新与关于」页面重试"
                        progBar.isIndeterminate = false
                    }
                }
            }
        } catch (_: Throwable) {
            runCatching { dlg.dismiss() }
            if (activeAutoUpdateDialog === dlg) activeAutoUpdateDialog = null
            if (activeAutoUpdateCancelFlag === cancelFlag) activeAutoUpdateCancelFlag = null
            XingYuCoreHolder.endAppUpdate(updateToken)
        }
    }

    private fun launchVerifiedApkInstall(apkFile: File) {
        // AND02: Guard installer & settings intent launches so ActivityNotFoundException/SecurityException never crashes UI
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !packageManager.canRequestPackageInstalls()) {
                updateStatusMessage = "安装包已验证就绪。请在系统设置中允许星语输入法安装应用，返回后再次点击即可安装。"
                if (activeTab == 3) renderActiveTab()
                startActivity(
                    Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName"))
                )
                return
            }
            val uri = FileProvider.getUriForFile(this, "$packageName.fileprovider", apkFile)
            val installIntent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            startActivity(installIntent)
        }.onFailure { err ->
            updateStatusMessage = "无法打开系统安装程序：${err.message ?: "设备不支持应用内安装"}"
            if (activeTab == 3) renderActiveTab()
        }
    }

    private fun studioCreditLabel(): String {
        val loc = resources.configuration.locales[0]
        val lang = loc.language.lowercase()
        val country = loc.country.uppercase()
        val script = loc.script.lowercase()
        return when {
            lang == "zh" && (script == "hant" || country == "TW" || country == "HK" || country == "MO") ->
                "蘇晚顏軟體工作室出品"
            lang == "ja" ->
                "Su Wanyan Software Studio 制作"
            lang == "zh" ->
                "苏晚颜软件工作室出品"
            else ->
                "Created by Su Wanyan Software Studio"
        }
    }

    private fun renderPrivacyTab() {
        val ver = currentAppVersion()
        val info = cachedUpdate
        val officialSigned = isOfficialReleaseSigned()
        val credit = studioCreditLabel()

        // 1. Built-in Verified Self-Updater Card
        val signTag = if (officialSigned) "官方签名" else "非官方签名"
        val updateCard = makeCard("软件更新 · v$ver（$signTag）")
        updateCard.addView(makeSubtitle("星语输入法 · $credit"))
        val summary = when {
            info?.hasUpdate == true -> {
                val mb = if (info.apkSize > 0) String.format("%.1f MB", info.apkSize / (1024.0 * 1024.0)) else ""
                if (officialSigned) {
                    "发现新版本 v${info.latestVersion} $mb，更新后将完整保留个人词库与设置。"
                } else {
                    "发现正式版 v${info.latestVersion} $mb。当前为非官方签名版本，建议先备份个人数据，卸载后再安装官方正式版。"
                }
            }
            info != null -> "当前已是最新版本 v${info.currentVersion}。"
            officialSigned -> "检查并下载官方正式版本更新，更新时保留全部个人词库与设置。"
            else -> "当前为非官方签名版本，无法直接覆盖升级官方正式版。"
        }
        updateCard.addView(makeSubtitle(summary))
        if (updateStatusMessage.isNotEmpty()) {
            val statusTv = makeSubtitle(updateStatusMessage)
            activeUpdateStatusTv = statusTv
            updateCard.addView(statusTv)
        }
        if (updateBusy && updateProgressPct != -1) {
            val progBox = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(0, dp(8), 0, dp(2))
            }
            val bar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
                max = 100
                isIndeterminate = (updateProgressPct == -2)
                if (!isIndeterminate) {
                    progress = updateProgressPct.coerceIn(0, 100)
                }
                progressTintList = ColorStateList.valueOf(Color.parseColor("#2563EB"))
                indeterminateTintList = ColorStateList.valueOf(Color.parseColor("#2563EB"))
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    dp(8),
                )
            }
            val detailTv = TextView(this).apply {
                text = updateProgressDetail
                setTextColor(colorTextSecondary())
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setPadding(0, dp(4), 0, 0)
            }
            activeUpdateProgressBar = bar
            activeUpdateProgressTv = detailTv
            progBox.addView(bar)
            progBox.addView(detailTv)
            updateCard.addView(progBox)
        }

        val btnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(10), 0, 0)
        }
        btnRow.addView(makeActionButton(if (updateBusy) "检查中…" else "检查更新", primary = info?.hasUpdate != true) {
            val updateToken = XingYuCoreHolder.tryBeginAppUpdate() ?: return@makeActionButton
            updateStatusMessage = "正在检查最新版本…"
            renderActiveTab()
            try {
                XingYuCoreHolder.appUpdateExecutor.execute {
                    val result = try {
                        val r = runCatching { fetchAndroidUpdate() }
                        if (r.isSuccess && nativeHandle != 0L) {
                            runCatching { XingYuNative.recordAppUpdateChecked(nativeHandle) }
                        }
                        r
                    } finally {
                        XingYuCoreHolder.endAppUpdate(updateToken)
                    }
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        result.onSuccess { fetched ->
                            cachedUpdate = fetched
                            if (fetched.hasUpdate) {
                                if (isAutoUpdateAppEnabled()) {
                                    XingYuCoreHolder.persistPendingAppUpdate(applicationContext, fetched)
                                }
                                updateStatusMessage = "发现新版本 v${fetched.latestVersion}"
                            } else {
                                XingYuCoreHolder.clearPendingAppUpdate(applicationContext)
                                updateStatusMessage = "当前已是最新版本 v${fetched.currentVersion}"
                            }
                        }.onFailure { err ->
                            updateStatusMessage = "检查更新失败：${err.message ?: "网络异常"}"
                        }
                        // AND29: Rebuild ONLY if the user is still viewing the Updates/About tab!
                        if (activeTab == 3) renderActiveTab()
                    }
                }
            } catch (_: Throwable) {
                XingYuCoreHolder.endAppUpdate(updateToken)
                updateStatusMessage = "检查更新任务启动失败，请重试"
                if (activeTab == 3) renderActiveTab()
            }
        })
        if (info?.hasUpdate == true && officialSigned) {
            btnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
            btnRow.addView(makeActionButton(if (updateBusy) "下载中…" else "下载并更新 v${info.latestVersion}", primary = true) {
                val updateToken = XingYuCoreHolder.tryBeginAppUpdate() ?: return@makeActionButton
                updateProgressPct = if (info.apkSize > 0L) 0 else -2
                updateProgressDetail = "正在连接更新服务器…"
                updateStatusMessage = "正在下载 v${info.latestVersion}…"
                if (activeTab == 3) renderActiveTab()
                try {
                    XingYuCoreHolder.appUpdateExecutor.execute {
                        val result = try {
                            runCatching {
                                downloadVerifiedApk(info) { downloaded, total, speedBps, stage ->
                                    val pct: Int
                                    val detail: String
                                    val status: String
                                    when (stage) {
                                        "cached" -> {
                                            pct = 100
                                            detail = "100% · 已使用本地缓存"
                                            status = "安装包已就绪，准备安装…"
                                        }
                                        "verifying" -> {
                                            pct = 100
                                            detail = "100% · 正在校验完整性…"
                                            status = "下载完成，正在校验完整性…"
                                        }
                                        else -> {
                                            val speedPart = if (speedBps > 0L) " · ${formatUpdateSpeed(speedBps)}" else ""
                                            if (total > 0L) {
                                                pct = ((downloaded * 100L) / total).toInt().coerceIn(0, 99)
                                                detail = "$pct% · ${formatUpdateMb(downloaded)} / ${formatUpdateMb(total)}$speedPart"
                                                status = "正在下载 v${info.latestVersion}… $pct%"
                                            } else {
                                                pct = -2
                                                detail = "${formatUpdateMb(downloaded)}$speedPart"
                                                status = "正在下载 v${info.latestVersion}…"
                                            }
                                        }
                                    }
                                    updateProgressPct = pct
                                    updateProgressDetail = detail
                                    updateStatusMessage = status
                                    runOnUiThread {
                                        if (isFinishing || isDestroyed) return@runOnUiThread
                                        activeUpdateStatusTv?.text = status
                                        activeUpdateProgressTv?.text = detail
                                        activeUpdateProgressBar?.let { bar ->
                                            if (pct == -2) {
                                                bar.isIndeterminate = true
                                            } else {
                                                bar.isIndeterminate = false
                                                bar.progress = pct.coerceIn(0, 100)
                                            }
                                        }
                                    }
                                }
                            }
                        } finally {
                            XingYuCoreHolder.endAppUpdate(updateToken)
                        }
                        runOnUiThread {
                            updateProgressPct = -1
                            updateProgressDetail = ""
                            result.onSuccess { apkFile ->
                                // AND05: Do not clear pendingAppUpdate or fire background startActivity while paused/backgrounded
                                // or recreating; retain pendingManualApkInstall so onResume ALWAYS launches it even with auto_update_app OFF!
                                if (isFinishing) return@onSuccess
                                if (isDestroyed || !lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
                                    pendingManualApkInstall = info to apkFile
                                    // AND05: If a rotated/recreated MainActivity is already RESUMED, notify it immediately!
                                    activeResumedActivityRef?.get()?.let { liveAct ->
                                        if (!liveAct.isFinishing && !liveAct.isDestroyed) {
                                            liveAct.runOnUiThread {
                                                liveAct.window?.decorView?.post {
                                                    liveAct.consumePendingInstallOrRunScheduledUpdates()
                                                }
                                            }
                                        }
                                    }
                                    if (!isDestroyed) {
                                        updateStatusMessage = "安装包已下载并校验完成，返回应用后将继续安装。"
                                        if (activeTab == 3) renderActiveTab()
                                    }
                                    return@onSuccess
                                }
                                dismissedAutoUpdateVersion = info.latestVersion
                                XingYuCoreHolder.clearPendingAppUpdate(applicationContext)
                                updateStatusMessage = "安装包校验通过，正在打开系统安装程序…"
                                if (activeTab == 3) renderActiveTab()
                                launchVerifiedApkInstall(apkFile)
                            }.onFailure { err ->
                                if (isFinishing || isDestroyed) return@onFailure
                                updateStatusMessage = "更新失败：${err.message ?: "下载或校验异常"}"
                                if (activeTab == 3) renderActiveTab()
                            }
                        }
                    }
                } catch (_: Throwable) {
                    XingYuCoreHolder.endAppUpdate(updateToken)
                    updateProgressPct = -1
                    updateProgressDetail = ""
                    updateStatusMessage = "下载任务启动失败，请重试"
                    if (activeTab == 3) renderActiveTab()
                }
            })
        } else if (info?.hasUpdate == true) {
            btnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
            btnRow.addView(makeActionButton("前往发布页", primary = true) {
                runCatching {
                    startActivity(
                        Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/swy2018/XingYuIME/releases/latest"))
                    )
                }.onFailure {
                    updateStatusMessage = "无法打开浏览器，请手动访问 https://github.com/swy2018/XingYuIME/releases"
                    if (activeTab == 3) renderActiveTab()
                }
            })
        }
        updateCard.addView(btnRow)
        contentContainer.addView(updateCard)

        // 1.5 Scheduled Auto-Update Preferences Card (AND07: hide desktop-only model auto-update switch on Android!)
        val advObj = settingsJson.optJSONObject("advanced") ?: JSONObject().also { settingsJson.put("advanced", it) }
        val autoAppEnabled = advObj.optBoolean("auto_update_app", true)
        lastObservedNotifPermGranted = hasPostNotificationsPermission()
        val autoCard = makeCard("自动更新")
        autoCard.addView(makeSwitchRow("自动检查软件更新（每 8 小时）", autoAppEnabled) { v ->
            if (!v) {
                XingYuCoreHolder.clearPendingAppUpdate(applicationContext)
                activeAutoUpdateCancelFlag?.set(true)
                runCatching { activeAutoUpdateDialog?.dismiss() }
                activeAutoUpdateDialog = null
            } else {
                // AND02: Politely request POST_NOTIFICATIONS on Android 13+ when enabling auto-update reminders
                requestPostNotificationsPermission(allowOpenSettingsFallback = false)
            }
            saveSettingsPatch(onDone = { ok ->
                if (ok && activeTab == 3) renderActiveTab()
            }) { root ->
                val adv = root.optJSONObject("advanced") ?: JSONObject().also { root.put("advanced", it) }
                adv.put("auto_update_app", v)
                if (!adv.has("app_update_interval_hours")) {
                    adv.put("app_update_interval_hours", 8)
                }
            }
        })
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && autoAppEnabled && !hasPostNotificationsPermission()) {
            autoCard.addView(makeSubtitle("未开启系统通知权限，键盘后台检测到新版本时将无法弹出更新提醒。"))
            autoCard.addView(makeActionButton("允许更新提醒通知", primary = false) {
                requestPostNotificationsPermission(allowOpenSettingsFallback = true)
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    dp(36),
                ).apply {
                    topMargin = dp(4)
                    bottomMargin = dp(6)
                }
            })
        }
        autoCard.addView(makeSwitchRow("每天自动更新已安装词库", advObj.optBoolean("auto_update_dicts", true)) { v ->
            saveSettingsPatch { root ->
                val adv = root.optJSONObject("advanced") ?: JSONObject().also { root.put("advanced", it) }
                adv.put("auto_update_dicts", v)
            }
        })
        autoCard.addView(makeSwitchRow("每天自动校验并更新已下载语音模型", advObj.optBoolean("auto_update_models", true)) { v ->
            saveSettingsPatch { root ->
                val adv = root.optJSONObject("advanced") ?: JSONObject().also { root.put("advanced", it) }
                adv.put("auto_update_models", v)
            }
        })
        autoCard.addView(makeActionButton(
            if (XingYuCoreHolder.voiceModelBusy) "语音模型处理中…" else "立即校验并更新已下载语音模型",
            primary = false,
        ) {
            val h = nativeHandle
            if (h == 0L || XingYuCoreHolder.voiceModelBusy) {
                toast("当前有语音模型任务正在进行，请稍候")
                return@makeActionButton
            }
            if (XingYuCoreHolder.startManualVoiceModelsUpdate(h, this)) {
                toast("已开始校验已下载的语音模型")
            }
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(38),
            ).apply { topMargin = dp(6) }
        })
        contentContainer.addView(autoCard)

        // 2. Reset Defaults Card
        val resetCard = makeCard("恢复默认设置")
        resetCard.addView(makeSubtitle("将输入方案、键盘布局、模糊音与主题恢复为默认配置，保留个人词频、候选偏好、自定义短语与扩展词库。"))
        resetCard.addView(makeActionButton("恢复默认设置", primary = false, danger = true) {
            AlertDialog.Builder(this)
                .setTitle("恢复默认设置？")
                .setMessage("输入方案、键盘高度、模糊音与主题将恢复默认，已下载词库与个人词频将完整保留。")
                .setPositiveButton("恢复默认") { _, _ ->
                    saveSettingsPatch("已恢复默认设置", onDone = { ok ->
                        if (ok) renderActiveTab()
                    }) { root ->
                        val inp = root.optJSONObject("input") ?: JSONObject().also { root.put("input", it) }
                        inp.put("schema_id", "wanxiang_pro")
                        inp.put("input_mode", "quanpin")
                        inp.put("shuangpin_scheme", "xiaohe")
                        inp.put("page_size", 9)
                        inp.put("full_pinyin_preedit", false)
                        inp.put("xiaohe_aux_enabled", true)
                        inp.put("chaifen_default_on", false)
                        inp.put("super_jianpin", true)
                        inp.put("last_initial_enabled", true)
                        inp.put("emoji_enabled", true)
                        inp.put("smart_punct_after_number", true)
                        inp.put("symbol_pair_completion", false)
                        inp.put("learn_freq", true)
                        inp.put("learn_new_word", true)
                        inp.put("brand_case_autocorrect", true)
                        inp.put("url_email_completion", true)
                        inp.put("mobile_layout", "qwerty")
                        inp.put("keyboard_height", "normal")
                        inp.put("one_handed_mode", "off")
                        inp.put("haptic_feedback", false)
                        inp.put("adaptive_touch_hitbox", true)
                        inp.put("key_popup_preview", true)
                        inp.put("auto_capitalize", true)
                        inp.put("double_space_period", true)
                        inp.put("next_word_prediction", true)
                        val fz = inp.optJSONObject("fuzzy") ?: JSONObject().also { inp.put("fuzzy", it) }
                        fz.put("enabled", false)
                        val ap = root.optJSONObject("appearance") ?: JSONObject().also { root.put("appearance", it) }
                        ap.put("theme", "porcelain_slate_light")
                        ap.put("dark_theme", "porcelain_slate_dark")
                        ap.put("follow_system_theme", true)
                        ap.put("show_comment_badges", false)
                        val adv = root.optJSONObject("advanced") ?: JSONObject().also { root.put("advanced", it) }
                        adv.put("auto_update_app", true)
                        adv.put("app_update_interval_hours", 8)
                        adv.put("auto_update_dicts", true)
                        adv.put("auto_update_models", true)
                    }
                }
                .setNegativeButton("取消", null)
                .show()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(40)
            ).apply { topMargin = dp(8) }
        })
        contentContainer.addView(resetCard)

        // 3. Privacy & Open-Source Statement Card
        val card = makeCard("隐私与许可")
        card.addView(makeSubtitle(
            "• 本地优先、零遥测：日常打字、词库联想、个人词频记忆与本地离线语音识别均在设备本地离线完成，无需注册账号。\n\n" +
                "• 密码与隐私隔离：在密码及敏感输入栏自动停用组词、学习、联想与 AI 功能，并切换为安全 26 键直输。\n\n" +
                "• 按需联网：仅在您主动使用在线 AI、触发端到端加密同步、下载扩展词库或检查更新时发起网络请求；API 密钥与同步凭据仅存于本机。\n\n" +
                "• 版权与许可：$credit · Copyright © 2026 Wanyan Su。本软件采用 Apache-2.0 开源协议发布，第三方组件与词库致谢见随附的 THIRD_PARTY_NOTICES.md。"
        ))
        contentContainer.addView(card)
    }

    private fun exportPersonalBackupToUri(uri: Uri) {
        val h = nativeHandle
        if (h == 0L) return
        val appCtx = applicationContext
        backupStatusTv?.text = "正在生成个人数据备份..."
        XingYuCoreHolder.coreIo.execute {
            val raw = runCatching { XingYuNative.exportPersonalBackupJson(h) }.getOrNull()
            val validBackup = raw != null && raw.isNotBlank() && runCatching {
                JSONObject(raw).optInt("backup_version", 0) == 1
            }.getOrDefault(false)
            if (!validBackup) {
                runOnUiThread {
                    if (!isFinishing && !isDestroyed) {
                        backupStatusTv?.text = "❌ 导出失败：引擎未返回有效备份内容"
                        toast("导出备份失败")
                    }
                }
                return@execute
            }
            val writeErr = runCatching {
                val os = appCtx.contentResolver.openOutputStream(uri, "wt")
                    ?: throw IllegalStateException("无法写入目标文件")
                os.use { it.write(raw.toByteArray(Charsets.UTF_8)) }
            }.exceptionOrNull()
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                if (writeErr == null) {
                    val kb = String.format("%.1f KB", raw.toByteArray(Charsets.UTF_8).size / 1024.0)
                    backupStatusTv?.text = "已导出个人备份（$kb）"
                    toast("个人备份导出成功")
                } else {
                    backupStatusTv?.text = "写入备份失败：${writeErr.message}"
                    toast("写入备份失败")
                }
            }
        }
    }

    private fun importPersonalBackupFromUri(uri: Uri) {
        val h = nativeHandle
        if (h == 0L) return
        val appCtx = applicationContext
        backupStatusTv?.text = "正在读取并导入个人备份..."
        safIoExecutor.execute {
            val maxBytes = 16 * 1024 * 1024
            val jsonRes = runCatching {
                val ins = appCtx.contentResolver.openInputStream(uri)
                    ?: throw IllegalStateException("无法打开所选备份文件")
                ins.use { stream ->
                    val out = ByteArrayOutputStream()
                    val buf = ByteArray(32 * 1024)
                    var total = 0
                    while (true) {
                        val n = stream.read(buf)
                        if (n <= 0) break
                        total += n
                        if (total > maxBytes) throw IllegalStateException("备份文件超过 16 MiB 限制")
                        out.write(buf, 0, n)
                    }
                    out.toString(Charsets.UTF_8.name())
                }
            }
            val rawJson = jsonRes.getOrNull()
            if (rawJson.isNullOrBlank()) {
                val msg = jsonRes.exceptionOrNull()?.message ?: "备份文件为空"
                runOnUiThread {
                    if (!isFinishing && !isDestroyed) {
                        backupStatusTv?.text = "❌ 读取备份失败：$msg"
                        toast("读取备份失败")
                    }
                }
                return@execute
            }
            XingYuCoreHolder.coreIo.execute {
                val rep = runCatching {
                    JSONObject(XingYuNative.importPersonalBackupJson(h, rawJson, true))
                }.getOrNull()
                val ok = rep?.optBoolean("ok", false) == true
                if (ok) {
                    XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                }
                runOnUiThread {
                    if (isFinishing || isDestroyed) return@runOnUiThread
                    if (ok) {
                        val repObj = rep!!
                        val p = repObj.optInt("prefs_applied", 0)
                        val f = repObj.optInt("freq_entries", 0)
                        val ph = repObj.optInt("phrases_total", 0)
                        val missing = repObj.optJSONArray("missing_extra_dicts")?.length() ?: 0
                        val note = if (missing > 0) "，另有 $missing 套扩展词库可按需下载" else ""
                        val summary = "导入完成：已合并 $p 条偏好、$f 条词频、$ph 条短语$note"
                        activePrefsCache = null
                        extraDictsCache = null
                        reloadDataAsync {
                            if (activeTab == 0) renderActiveTab()
                            backupStatusTv?.text = summary
                            toast("个人数据导入成功")
                        }
                    } else {
                        val err = rep?.optString("error").takeUnless { it.isNullOrBlank() } ?: "备份格式无效"
                        backupStatusTv?.text = "导入失败：$err"
                        toast("导入失败：$err")
                    }
                }
            }
        }
    }

    private fun refreshEvolutionStatsAsync() {
        val h = nativeHandle
        if (h == 0L) return
        XingYuCoreHolder.coreIo.execute {
            val obj = runCatching { JSONObject(XingYuNative.getSelfEvolutionStatsJson(h)) }.getOrNull()
            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                val tv = evoStatsTv ?: return@runOnUiThread
                if (obj != null) {
                    val lw = obj.optInt("learned_words", 0)
                    val lb = obj.optInt("learned_bigrams", 0)
                    val sp = obj.optInt("synthesized_phrases", 0)
                    val cr = obj.optInt("correction_rules", 0)
                    val aa = obj.optInt("adapted_apps", 0)
                    tv.text = "常用词 $lw · 词组联想 $lb · 新词 $sp · 纠错 $cr · 应用适配 $aa"
                } else {
                    tv.text = "暂无本地学习记录"
                }
            }
        }
    }

    private fun refreshActivePrefsAsync() {
        val h = nativeHandle
        if (h == 0L || activePrefsLoading) return
        activePrefsLoading = true
        XingYuCoreHolder.coreIo.execute {
            val arr = runCatching { JSONArray(XingYuNative.getActivePrefsJson(h)) }.getOrElse { JSONArray() }
            runOnUiThread {
                activePrefsLoading = false
                if (isFinishing || isDestroyed) return@runOnUiThread
                activePrefsCache = arr
                if (activeTab == 0) {
                    activePrefsContainer?.let { populateActivePrefsCard(it) }
                }
            }
        }
    }

    private fun populateActivePrefsCard(container: LinearLayout) {
        container.removeAllViews()
        val arr = activePrefsCache
        if (arr == null) {
            container.addView(makeSubtitle("正在读取候选偏好记录..."))
            refreshActivePrefsAsync()
            return
        }
        if (arr.length() == 0) {
            container.addView(makeSubtitle("当前暂无置顶、调序或删词记录。"))
            return
        }
        val appCtx = applicationContext
        container.addView(makeSubtitle("共 ${arr.length()} 条记录："))
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val schemaId = o.optString("schema_id", "wanxiang_pro")
            val code = o.optString("code")
            val word = o.optString("word")
            val opObj = o.optJSONObject("op")
            val opKind = opObj?.optString("kind") ?: o.optString("kind")
            val kind = when {
                opKind == "Delete" || opKind == "delete" -> "已删"
                opKind == "Pin" && opObj?.optInt("slot", 0) == 1 -> "置顶"
                opKind == "pin" || opKind == "PinTop" -> "置顶"
                else -> "调序"
            }
            val row = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, dp(5), 0, dp(5))
            }
            row.addView(TextView(this).apply {
                text = "[$kind] $code → $word"
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                setTextColor(colorTextPrimary())
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            })
            row.addView(makeActionButton("还原", primary = false) {
                val h = nativeHandle
                if (h == 0L) return@makeActionButton
                XingYuCoreHolder.coreIo.execute {
                    val reply = runCatching {
                        JSONObject(XingYuNative.candidateAction(h, "clear_word", schemaId, code, word, 1, ""))
                    }.getOrNull()
                    val ok = reply?.optBoolean("ok", false) == true
                    if (ok) {
                        XingYuCoreHolder.notifySettingsUpdated(appCtx, inProcess = true)
                    }
                    val refreshed = runCatching { JSONArray(XingYuNative.getActivePrefsJson(h)) }.getOrElse { JSONArray() }
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        activePrefsCache = refreshed
                        activePrefsContainer?.let { populateActivePrefsCard(it) }
                        if (ok) {
                            toast("已还原「$word」默认排序")
                        } else {
                            toast("还原「$word」失败，请重试")
                        }
                    }
                }
            }.apply {
                setPadding(dp(8), 0, dp(8), 0)
                layoutParams = LinearLayout.LayoutParams(dp(60), dp(34))
            })
            container.addView(row)
        }
    }

    private fun isNightMode(): Boolean =
        (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES

    private fun colorPageBg(): Int = Color.parseColor(if (isNightMode()) "#0B1120" else "#F1F5F9")
    private fun colorTabBarBg(): Int = Color.parseColor(if (isNightMode()) "#111827" else "#FFFFFF")
    private fun colorCardBg(): Int = Color.parseColor(if (isNightMode()) "#1E293B" else "#FFFFFF")
    private fun colorCardBorder(): Int = Color.parseColor(if (isNightMode()) "#334155" else "#E2E8F0")
    private fun colorInputBg(): Int = Color.parseColor(if (isNightMode()) "#0F172A" else "#F8FAFC")
    private fun colorInputBorder(): Int = Color.parseColor(if (isNightMode()) "#475569" else "#CBD5E1")
    private fun colorTextPrimary(): Int = Color.parseColor(if (isNightMode()) "#F1F5F9" else "#0F172A")
    private fun colorTextSecondary(): Int = Color.parseColor(if (isNightMode()) "#94A3B8" else "#475569")
    private fun colorBtnSecBg(): Int = Color.parseColor(if (isNightMode()) "#334155" else "#F1F5F9")
    private fun colorBtnSecFg(): Int = Color.parseColor(if (isNightMode()) "#F1F5F9" else "#1E293B")
    private fun colorBtnSecBorder(): Int = Color.parseColor(if (isNightMode()) "#475569" else "#CBD5E1")

    private fun makeCard(title: String): LinearLayout {
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(14), dp(16), dp(14))
            background = roundedBox(colorCardBg(), colorCardBorder(), 12f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(12) }
            addView(TextView(this@MainActivity).apply {
                text = title
                typeface = Typeface.DEFAULT_BOLD
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
                setTextColor(colorTextPrimary())
                setPadding(0, 0, 0, dp(4))
            })
        }
    }

    private fun makeSubtitle(textStr: String): TextView {
        return TextView(this).apply {
            text = textStr
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            setTextColor(colorTextSecondary())
            setLineSpacing(dp(2).toFloat(), 1f)
            setPadding(0, dp(4), 0, dp(2))
        }
    }

    private fun makeSwitchRow(label: String, checked: Boolean, onChanged: (Boolean) -> Unit): View {
        return LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, dp(8), 0, dp(4))
            addView(TextView(this@MainActivity).apply {
                text = label
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                setTextColor(colorTextPrimary())
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            })
            addView(Switch(this@MainActivity).apply {
                isChecked = checked
                setOnCheckedChangeListener { _, isChecked -> onChanged(isChecked) }
            })
        }
    }

    private fun makeFieldInput(hintText: String, initial: String, password: Boolean = false): EditText {
        return EditText(this).apply {
            hint = hintText
            setText(initial)
            setTextColor(colorTextPrimary())
            setHintTextColor(colorTextSecondary())
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            inputType = if (password) {
                InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            } else {
                InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            }
            setPadding(dp(12), dp(10), dp(12), dp(10))
            background = roundedBox(colorInputBg(), colorInputBorder(), 8f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = dp(8) }
        }
    }

    private fun styleActionButton(btn: Button, primary: Boolean, danger: Boolean) {
        val dark = isNightMode()
        val bg = when {
            danger -> Color.parseColor(if (dark) "#450A0A" else "#FEF2F2")
            primary -> Color.parseColor("#2563EB")
            else -> colorBtnSecBg()
        }
        val fg = when {
            danger -> Color.parseColor(if (dark) "#FCA5A5" else "#DC2626")
            primary -> Color.WHITE
            else -> colorBtnSecFg()
        }
        val stroke = when {
            danger -> Color.parseColor(if (dark) "#991B1B" else "#FCA5A5")
            primary -> Color.TRANSPARENT
            else -> colorBtnSecBorder()
        }
        btn.setTextColor(fg)
        btn.background = roundedBox(bg, stroke, 8f)
    }

    private fun makeActionButton(
        label: String,
        primary: Boolean,
        danger: Boolean = false,
        onClick: () -> Unit,
    ): Button {
        return Button(this).apply {
            text = label
            isAllCaps = false
            isSingleLine = true
            ellipsize = TextUtils.TruncateAt.END
            gravity = Gravity.CENTER
            includeFontPadding = false
            minHeight = 0
            minimumHeight = 0
            minWidth = 0
            minimumWidth = 0
            setPadding(dp(10), dp(6), dp(10), dp(6))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
            styleActionButton(this, primary = primary, danger = danger)
            layoutParams = LinearLayout.LayoutParams(0, dp(42), 1f)
            setOnClickListener { onClick() }
        }
    }

    private fun roundedBox(fill: Int, stroke: Int, radiusDp: Float, strokeWidthDp: Int = 1): GradientDrawable {
        return GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = dp(radiusDp).toFloat()
            setColor(fill)
            if (stroke != Color.TRANSPARENT) {
                setStroke(dp(strokeWidthDp), stroke)
            }
        }
    }

    private fun webdavUrlOrigin(raw: String): String {
        val t = raw.trim()
        if (t.isEmpty()) return ""
        val u = runCatching { URI(t) }.getOrNull() ?: return t.lowercase()
        val scheme = u.scheme?.lowercase() ?: return t.lowercase()
        val host = u.host?.lowercase() ?: return t.lowercase()
        val port = if (u.port > 0) u.port else when (scheme) {
            "https" -> 443
            "http" -> 80
            else -> -1
        }
        return "$scheme://$host:$port"
    }

    private fun toast(msg: String) {
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
    }

    private fun dp(v: Int): Int = TypedValue.applyDimension(
        TypedValue.COMPLEX_UNIT_DIP, v.toFloat(), resources.displayMetrics
    ).toInt()

    private fun dp(v: Float): Int = TypedValue.applyDimension(
        TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics
    ).toInt()
}
