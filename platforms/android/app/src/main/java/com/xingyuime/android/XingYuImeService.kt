package com.xingyuime.android

import android.app.AlertDialog
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.inputmethodservice.InputMethodService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import android.widget.GridLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.core.content.ContextCompat
import androidx.core.graphics.ColorUtils
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import org.json.JSONObject
import java.text.BreakIterator

/**
 * Commercial-grade native Android InputMethodService for XingYu IME (中·英·日三语专业键盘).
 * - Uses system default font (Typeface.DEFAULT) with live 13-skin theme sync from Rust FFI
 * - Zero telemetry, 100% offline-first; AI mixed input triggers only on explicit user tap
 * - Full Quanpin + 8 Shuangpin schemes + Full Japanese + Taiwan Traditional + Accented Letters
 * - Candidate long-press pin/reorder/delete & `[` `]` select-char
 */
class XingYuImeService : InputMethodService() {

    private enum class PanelMode { LETTERS, NUMBERS, SYMBOLS, EMOJI }

    private var nativeHandle: Long = 0L
    private var skin: ResolvedSkin = XingYuCoreHolder.parseResolvedSkin("{}")
    private var currentSnapshot: CompositionSnapshot? = null
    private var currentRevision: Long = 0L
    private var panelMode: PanelMode = PanelMode.LETTERS
    private var shiftState: Int = 0 // 0=lower, 1=single-upper, 2=caps-lock
    private var lastShiftTapMs: Long = 0L
    private var sensitiveField: Boolean = false
    private var noPersonalizedLearning: Boolean = false
    private var lastSensitiveField: Boolean = false
    private var lastNoPersonalizedLearning: Boolean = false
    private var aiEnabledInSettings: Boolean = false
    private var shiftCommitAscii: Boolean = true
    private var activeAccountKey: String = "local"
    private var inputModeLabel: String = "全拼"
    private var candidateGridExpanded: Boolean = false
    private var inlineAccentTarget: Char? = null
    private var numbersAsciiSubPage: Boolean = false
    private var numbersBuiltAsciiSubPage: Boolean = false
    private var numbersBuiltIsEn: Boolean = false
    private var inputSessionGen: Long = 0L
    private var backspaceSessionGen: Long = -1L
    @Volatile
    private var serviceDestroyed: Boolean = false
    private var coreInitGen: Long = 0L
    private var activeCandidateDialog: AlertDialog? = null
    private var settingsDirty: Boolean = true
    private var settingsNeedDiskReload: Boolean = false
    private var currentBodyKind: String = ""
    private var lastEditorPackage: String? = null
    private var lastEditorFieldId: Int = 0
    private var lastEditorInputType: Int = 0
    private var lastCandScrollKey: String = ""
    private var commitsSinceFlush: Int = 0
    private var cachedDensity: Float = 1f
    private var cachedTouchSlop: Float = 24f
    private var isLandscape: Boolean = false
    private var lastSystemDark: Boolean = false
    private var leftInsetPx: Int = 0
    private var rightInsetPx: Int = 0
    private var bottomInsetPx: Int = 0
    private var aiPollDeadlineMs: Long = 0L
    private val charBreakIterator: BreakIterator = BreakIterator.getCharacterInstance()
    private val letterKeyViews: ArrayList<Pair<Char, TextView>> = ArrayList(26)
    private var shiftKeyBtn: TextView? = null
    private var langToggleKeyBtn: TextView? = null
    private var commaKeyBtn: TextView? = null
    private var spaceKeyBtn: TextView? = null
    private var punctKeyBtn: TextView? = null
    private var enterKeyBtn: TextView? = null

    private class CandSlotState {
        var downRev: Long = -1L
        var downWord: String? = null
        var downValid: Boolean = false
        var lastText: String = ""
        var lastHi: Boolean = false
        var lastThemeId: String = ""
    }

    private val candidatePool: ArrayList<TextView> = ArrayList(12)
    private val candidatePoolState: ArrayList<CandSlotState> = ArrayList(12)
    private var candidateBindRev: Long = 0L
    private var candidateBindSnap: CompositionSnapshot? = null

    private val mainHandler = Handler(Looper.getMainLooper())

    private lateinit var rootContainer: LinearLayout
    private lateinit var topHeaderBar: FrameLayout
    private lateinit var toolbarRow: LinearLayout
    private lateinit var composingContainer: LinearLayout
    private lateinit var preeditTextView: TextView
    private lateinit var aiTriggerBtn: TextView
    private lateinit var selectFirstBtn: TextView
    private lateinit var selectLastBtn: TextView
    private lateinit var expandGridBtn: TextView
    private lateinit var candidateScrollView: HorizontalScrollView
    private lateinit var candidateStrip: LinearLayout
    private lateinit var accentPopupStrip: LinearLayout
    private lateinit var keyboardBodySlot: FrameLayout
    private lateinit var modeBadgeBtn: TextView
    private lateinit var twBadgeBtn: TextView
    private lateinit var jaBadgeBtn: TextView

    private var backspaceRepeating = false
    private val backspaceRepeater = object : Runnable {
        override fun run() {
            if (!backspaceRepeating || !isInputViewShown || backspaceSessionGen != inputSessionGen) {
                backspaceRepeating = false
                return
            }
            performBackspace(isRepeat = true)
            mainHandler.postDelayed(this, 65L)
        }
    }

    private val aiPoller = object : Runnable {
        override fun run() {
            if (nativeHandle == 0L || !isInputViewShown || SystemClock.elapsedRealtime() > aiPollDeadlineMs) return
            val raw = runCatching { XingYuNative.getSnapshotJson(nativeHandle) }.getOrNull() ?: return
            val res = XingYuCoreHolder.parseKeyResult(raw)
            val snap = res.snapshot ?: return
            if (!snap.isComposing) return
            // A22 + AND-P1-03: Never roll back UI; skip redundant redraw when revision unchanged
            if (res.revision == 0L || res.revision > currentRevision) {
                currentSnapshot = snap
                if (res.revision > 0L) currentRevision = res.revision
                renderTopArea()
                if (candidateGridExpanded) {
                    rebuildBody()
                }
            }
            if (snap.aiLoading && SystemClock.elapsedRealtime() <= aiPollDeadlineMs) {
                mainHandler.postDelayed(this, 180L)
            }
        }
    }

    private val settingsReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            settingsDirty = true
            val inProcess = intent?.getBooleanExtra(XingYuCoreHolder.EXTRA_IN_PROCESS, false) == true
            if (!inProcess) settingsNeedDiskReload = true
            if (isInputViewShown && nativeHandle != 0L) {
                reloadThemeAndSettings(rebuildNow = true)
            }
        }
    }

    private inline fun <T> safeIc(block: (InputConnection) -> T): T? {
        val ic = currentInputConnection ?: return null
        return runCatching { block(ic) }.getOrNull()
    }

    private fun safeDismissCandidateDialog() {
        runCatching { activeCandidateDialog?.dismiss() }
        activeCandidateDialog = null
    }

    private fun stopRepeaterAndPoller() {
        backspaceRepeating = false
        mainHandler.removeCallbacks(backspaceRepeater)
        mainHandler.removeCallbacks(aiPoller)
    }

    private fun isSystemDarkMode(config: Configuration = resources.configuration): Boolean {
        return (config.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
    }

    private fun flushUserFreqAsync() {
        val h = nativeHandle
        if (h == 0L) return
        commitsSinceFlush = 0
        runCatching {
            XingYuCoreHolder.coreIo.execute {
                runCatching { XingYuNative.flushUserFreq(h) }
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        serviceDestroyed = false
        val initGen = ++coreInitGen
        cachedDensity = resources.displayMetrics.density
        cachedTouchSlop = ViewConfiguration.get(this).scaledTouchSlop.toFloat()
        isLandscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        lastSystemDark = isSystemDarkMode()
        val filter = IntentFilter(XingYuCoreHolder.ACTION_SETTINGS_UPDATED)
        ContextCompat.registerReceiver(this, settingsReceiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        // AND26: Fast-attach if the shared core handle is already open (avoids waiting behind queued coreIo downloads!)
        val existing = XingYuCoreHolder.existingHandle()
        if (existing != 0L) {
            nativeHandle = existing
            loadRuntimeConfig()
            settingsDirty = false
            return
        }
        // AND-P0-02 + AND13/AND14: Warm up Rust FFI + lexicon on process-wide coreIo off UI thread,
        // guard against early destruction, and render top area BEFORE rebuilding keyboard body.
        val appCtx = applicationContext
        XingYuCoreHolder.coreIo.execute {
            if (serviceDestroyed) return@execute
            val h = XingYuCoreHolder.ensureOpen(appCtx)
            mainHandler.post {
                if (serviceDestroyed || initGen != coreInitGen) return@post
                nativeHandle = h
                if (h != 0L) {
                    loadRuntimeConfig()
                    settingsDirty = false
                    if (::rootContainer.isInitialized) {
                        applySkinToContainers()
                        currentInputEditorInfo?.let { info ->
                            runCatching {
                                XingYuNative.setEphemeralMode(h, noPersonalizedLearning)
                                val res = XingYuCoreHolder.parseKeyResult(XingYuNative.focusApp(h, info.packageName ?: ""))
                                if (sensitiveField) XingYuNative.clearComposition(h)
                                currentSnapshot = res.snapshot
                                currentRevision = res.revision
                            }
                            renderTopArea()
                        } ?: refreshSnapshotFromNative()
                        rebuildBody()
                    }
                }
            }
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        safeDismissCandidateDialog()
        stopRepeaterAndPoller()
        cachedDensity = resources.displayMetrics.density
        cachedTouchSlop = ViewConfiguration.get(this).scaledTouchSlop.toFloat()
        val nextLand = newConfig.orientation == Configuration.ORIENTATION_LANDSCAPE
        val nextDark = isSystemDarkMode(newConfig)
        val changed = (nextLand != isLandscape) || (nextDark != lastSystemDark)
        isLandscape = nextLand
        lastSystemDark = nextDark
        if (::rootContainer.isInitialized) {
            ViewCompat.requestApplyInsets(rootContainer)
        }
        if (changed && ::rootContainer.isInitialized) {
            if (nativeHandle != 0L) {
                skin = XingYuCoreHolder.getResolvedSkinSafe(nativeHandle, lastSystemDark)
            }
            applySkinToContainers()
            renderTopArea()
            rebuildBody()
        }
    }

    override fun onFinishInput() {
        stopRepeaterAndPoller()
        safeDismissCandidateDialog()
        flushUserFreqAsync()
        super.onFinishInput()
    }

    override fun onDestroy() {
        serviceDestroyed = true
        coreInitGen += 1L
        stopRepeaterAndPoller()
        safeDismissCandidateDialog()
        val h = nativeHandle
        if (h != 0L) {
            runCatching {
                XingYuCoreHolder.coreIo.execute { runCatching { XingYuNative.flushUserFreq(h) } }
            }
        }
        mainHandler.removeCallbacksAndMessages(null)
        runCatching { unregisterReceiver(settingsReceiver) }
        super.onDestroy()
    }

    override fun onCreateInputView(): View {
        cachedDensity = resources.displayMetrics.density
        isLandscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        lastSystemDark = isSystemDarkMode()
        if (nativeHandle != 0L) {
            loadRuntimeConfig()
            settingsDirty = false
        }
        candidatePool.clear()
        candidatePoolState.clear()
        currentBodyKind = ""
        lastCandScrollKey = ""
        rootContainer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
            setPadding(dp(4) + leftInsetPx, dp(4), dp(4) + rightInsetPx, dp(8) + bottomInsetPx)
        }
        // AND-P1-05 + AND16: Respect edge-to-edge gesture/navigation bar & landscape display-cutout insets
        ViewCompat.setOnApplyWindowInsetsListener(rootContainer) { v, insets ->
            val bars = insets.getInsets(
                WindowInsetsCompat.Type.navigationBars() or WindowInsetsCompat.Type.displayCutout()
            )
            if (bars.left != leftInsetPx || bars.right != rightInsetPx || bars.bottom != bottomInsetPx) {
                leftInsetPx = bars.left
                rightInsetPx = bars.right
                bottomInsetPx = bars.bottom
                v.setPadding(dp(4) + leftInsetPx, dp(4), dp(4) + rightInsetPx, dp(8) + bottomInsetPx)
            }
            insets
        }

        // AND-P1-02: Fixed-height top header FrameLayout prevents IME resize & host adjustResize jank per word!
        topHeaderBar = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(68)
            )
        }

        toolbarRow = buildIdleToolbar()
        composingContainer = buildComposingBar()
        accentPopupStrip = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            setPadding(dp(6), dp(4), dp(6), dp(4))
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }

        topHeaderBar.addView(toolbarRow)
        topHeaderBar.addView(composingContainer)
        topHeaderBar.addView(accentPopupStrip)
        rootContainer.addView(topHeaderBar)

        // 2. Main Keyboard / Expanded Candidate Grid Body
        keyboardBodySlot = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            )
        }
        rootContainer.addView(keyboardBodySlot)

        applySkinToContainers()
        refreshSnapshotFromNative()
        rebuildBody()
        return rootContainer
    }

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        inputSessionGen += 1L
        safeDismissCandidateDialog()
        val sameField = restarting &&
            info?.packageName == lastEditorPackage &&
            (info?.fieldId ?: 0) == lastEditorFieldId &&
            (info?.inputType ?: 0) == lastEditorInputType
        lastEditorPackage = info?.packageName
        lastEditorFieldId = info?.fieldId ?: 0
        lastEditorInputType = info?.inputType ?: 0

        val nextSensitive = isPasswordInput(info)
        val nextNoLearn = nextSensitive ||
            (((info?.imeOptions ?: 0) and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING) != 0)
        val privacyChanged = (nextSensitive != lastSensitiveField) || (nextNoLearn != lastNoPersonalizedLearning)

        if (!sameField || privacyChanged) {
            stopRepeaterAndPoller()
            if (!sameField || nextSensitive) {
                shiftState = 0
            }
        }
        val didReloadSettings = settingsDirty && nativeHandle != 0L
        if (didReloadSettings) {
            reloadThemeAndSettings(rebuildNow = false)
            settingsDirty = false
        }
        val wasExpanded = candidateGridExpanded
        sensitiveField = nextSensitive
        noPersonalizedLearning = nextNoLearn
        lastSensitiveField = nextSensitive
        lastNoPersonalizedLearning = nextNoLearn
        candidateGridExpanded = false
        inlineAccentTarget = null
        if (!sameField) {
            numbersAsciiSubPage = false
            panelMode = if (isNumericOnlyInput(info)) PanelMode.NUMBERS else PanelMode.LETTERS
        }

        // AND22: Clear candidate bindings AND core composition whenever switching fields (!sameField), not only on privacy change!
        if (!sameField || privacyChanged || sensitiveField) {
            candidateBindSnap = null
            candidateBindRev = 0L
            for (st in candidatePoolState) {
                st.downValid = false
                st.downRev = -1L
                st.downWord = null
            }
        }

        if (nativeHandle != 0L) {
            runCatching {
                XingYuNative.setEphemeralMode(nativeHandle, noPersonalizedLearning)
                if (!sameField || sensitiveField || privacyChanged) {
                    XingYuNative.clearComposition(nativeHandle)
                }
                val pkg = info?.packageName ?: ""
                val res = XingYuCoreHolder.parseKeyResult(XingYuNative.focusApp(nativeHandle, pkg))
                currentSnapshot = res.snapshot
                currentRevision = res.revision
            }
        }
        renderTopArea()
        val isEn = sensitiveField || (currentSnapshot?.isAsciiMode == true)
        val numbersStale = currentBodyKind == PanelMode.NUMBERS.name &&
            (numbersBuiltAsciiSubPage != numbersAsciiSubPage || numbersBuiltIsEn != isEn)
        if (didReloadSettings || wasExpanded || currentBodyKind != panelMode.name || numbersStale) {
            rebuildBody()
        } else if (currentBodyKind == PanelMode.LETTERS.name) {
            updateLettersKeyboardDynamicLabels()
        } else if (currentBodyKind == PanelMode.NUMBERS.name) {
            enterKeyBtn?.let { btn ->
                val lbl = resolveEnterLabel()
                if (!btn.text.contentEquals(lbl)) btn.text = lbl
            }
        }
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        inputSessionGen += 1L
        stopRepeaterAndPoller()
        safeDismissCandidateDialog()
        if (nativeHandle != 0L) {
            runCatching { XingYuNative.clearComposition(nativeHandle) }
            flushUserFreqAsync()
        }
        super.onFinishInputView(finishingInput)
    }

    private fun isPasswordInput(info: EditorInfo?): Boolean {
        val it = info?.inputType ?: return false
        val cls = it and InputType.TYPE_MASK_CLASS
        val variation = it and InputType.TYPE_MASK_VARIATION
        return (cls == InputType.TYPE_CLASS_TEXT && (
            variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD ||
                variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
            )) || (cls == InputType.TYPE_CLASS_NUMBER && variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD)
    }

    private fun isNumericOnlyInput(info: EditorInfo?): Boolean {
        val cls = (info?.inputType ?: 0) and InputType.TYPE_MASK_CLASS
        return cls == InputType.TYPE_CLASS_NUMBER || cls == InputType.TYPE_CLASS_PHONE
    }

    private fun loadRuntimeConfig() {
        if (nativeHandle == 0L) return
        skin = XingYuCoreHolder.getResolvedSkinSafe(nativeHandle, lastSystemDark)
        val nextAcct = XingYuCoreHolder.accountSessionKey(nativeHandle)
        if (nextAcct != activeAccountKey) {
            // AND35: Account switched — drop active composition, AI poller, dialogs, and stale candidate bindings!
            activeAccountKey = nextAcct
            inputSessionGen += 1L
            mainHandler.removeCallbacks(aiPoller)
            safeDismissCandidateDialog()
            runCatching { XingYuNative.clearComposition(nativeHandle) }
            candidateBindSnap = null
            candidateBindRev = 0L
            for (st in candidatePoolState) {
                st.downValid = false
                st.downRev = -1L
                st.downWord = null
            }
            currentSnapshot = null
            currentRevision = 0L
        }
        val settingsObj = runCatching { JSONObject(XingYuNative.getSettingsJson(nativeHandle)) }.getOrNull()
        val aiObj = settingsObj?.optJSONObject("ai")
        aiEnabledInSettings = (aiObj?.optBoolean("enabled", false) == true) &&
            !aiObj.optString("endpoint_url").isNullOrBlank()
        // AND24: shift_commit_ascii lives under settings.hotkeys!
        val hotkeysObj = settingsObj?.optJSONObject("hotkeys")
        shiftCommitAscii = hotkeysObj?.optBoolean("shift_commit_ascii", true) ?: true
        val inpObj = settingsObj?.optJSONObject("input")
        val mode = inpObj?.optString("input_mode", "quanpin") ?: "quanpin"
        val sp = inpObj?.optString("shuangpin_scheme", "xiaohe") ?: "xiaohe"
        inputModeLabel = if (mode == "shuangpin") {
            when (sp) {
                "xiaohe" -> "小鹤"
                "ziranma" -> "自然码"
                "sogou" -> "搜狗双拼"
                "ms" -> "微软双拼"
                "abc" -> "智能ABC"
                "ziguang" -> "紫光"
                "pyjj" -> "拼音加加"
                "gb" -> "国标"
                else -> "双拼"
            }
        } else {
            "全拼"
        }
    }

    private fun reloadThemeAndSettings(rebuildNow: Boolean = true) {
        if (nativeHandle != 0L && settingsNeedDiskReload) {
            runCatching { XingYuNative.reloadSettings(nativeHandle) }
            settingsNeedDiskReload = false
        }
        loadRuntimeConfig()
        settingsDirty = false
        if (::rootContainer.isInitialized) {
            applySkinToContainers()
            if (rebuildNow) {
                refreshSnapshotFromNative()
                rebuildBody()
            }
        }
    }

    private fun applySkinToContainers() {
        val kbBg = if (skin.isDark) {
            ColorUtils.blendARGB(skin.panelBg, Color.BLACK, 0.25f)
        } else {
            ColorUtils.blendARGB(skin.panelBg, Color.parseColor("#CBD5E1"), 0.24f)
        }
        rootContainer.setBackgroundColor(kbBg)
        topHeaderBar.setBackgroundColor(skin.panelBg)
    }

    private fun buildIdleToolbar(): LinearLayout {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                dp(42),
                Gravity.CENTER_VERTICAL
            )
            setPadding(dp(4), dp(2), dp(4), dp(2))
        }

        modeBadgeBtn = makeToolbarPill("中") { if (!sensitiveField) toggleModeCmd(0) }
        twBadgeBtn = makeToolbarPill("繁") { if (!sensitiveField) toggleModeCmd(1) }
        jaBadgeBtn = makeToolbarPill("あ") { if (!sensitiveField) toggleModeCmd(2) }
        val accentBtn = makeToolbarPill("é") { if (!sensitiveField) toggleModeCmd(4) }
        val symBtn = makeToolbarPill("符") {
            panelMode = if (panelMode == PanelMode.SYMBOLS) PanelMode.LETTERS else PanelMode.SYMBOLS
            candidateGridExpanded = false
            rebuildBody()
        }
        val emojiBtn = makeToolbarPill("😊") {
            panelMode = if (panelMode == PanelMode.EMOJI) PanelMode.LETTERS else PanelMode.EMOJI
            candidateGridExpanded = false
            rebuildBody()
        }
        val settingsBtn = makeToolbarPill("⚙") {
            runCatching {
                val i = Intent(this, MainActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                startActivity(i)
            }
        }
        val hideBtn = makeToolbarPill("⌄") { requestHideSelf(0) }

        listOf(modeBadgeBtn, twBadgeBtn, jaBadgeBtn, accentBtn, symBtn, emojiBtn, settingsBtn, hideBtn)
            .forEach { row.addView(it) }
        return row
    }

    private fun makeToolbarPill(label: String, onClick: () -> Unit): TextView {
        return TextView(this).apply {
            text = label
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(0, dp(34), 1f).apply {
                setMargins(dp(2), 0, dp(2), 0)
            }
            setOnClickListener {
                performHaptic(it)
                onClick()
            }
        }
    }

    private fun buildComposingBar(): LinearLayout {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }

        // Preedit + [ ] select-char + ✨AI + Expand Grid
        val preRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(28)
            )
            setPadding(dp(8), dp(2), dp(6), dp(0))
        }
        preeditTextView = TextView(this).apply {
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            maxLines = 1
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        selectFirstBtn = makeBoundPartialChip("首字", '[')
        selectLastBtn = makeBoundPartialChip("尾字", ']')
        aiTriggerBtn = makeMiniActionChip("✨AI") { triggerAiMixedInput() }
        expandGridBtn = makeMiniActionChip("▾") {
            candidateGridExpanded = !candidateGridExpanded
            expandGridBtn.text = if (candidateGridExpanded) "▴" else "▾"
            rebuildBody()
        }

        preRow.addView(preeditTextView)
        preRow.addView(selectFirstBtn)
        preRow.addView(selectLastBtn)
        preRow.addView(aiTriggerBtn)
        preRow.addView(expandGridBtn)
        box.addView(preRow)

        candidateScrollView = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(40)
            )
        }
        candidateStrip = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(6), dp(2), dp(6), dp(4))
        }
        candidateScrollView.addView(candidateStrip)
        box.addView(candidateScrollView)
        return box
    }

    // AND41: Bind first/last-char selection strictly to (revision, highlightedWord, sessionGen) on ACTION_DOWN
    // so async AI candidate refreshes mid-tap never commit the wrong character!
    private fun makeBoundPartialChip(label: String, bracket: Char): TextView {
        var downRev = -1L
        var downWord: String? = null
        var downSessionGen = -1L
        return TextView(this).apply {
            text = label
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
            gravity = Gravity.CENTER
            setPadding(dp(7), dp(3), dp(7), dp(3))
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply {
                marginStart = dp(4)
            }
            setOnTouchListener { _, ev ->
                if (ev.actionMasked == MotionEvent.ACTION_DOWN) {
                    val s = candidateBindSnap
                    val word = if (s != null && s.isComposing && s.candidates.isNotEmpty()) {
                        s.candidates[s.highlightedIndex.coerceIn(0, s.candidates.size - 1)].text
                    } else null
                    downRev = candidateBindRev
                    downWord = word
                    downSessionGen = inputSessionGen
                } else if (ev.actionMasked == MotionEvent.ACTION_CANCEL) {
                    downRev = -1L
                    downWord = null
                    downSessionGen = -1L
                }
                false
            }
            setOnClickListener {
                val isTouch = downRev != -1L
                val expectedRev = downRev
                val expectedWord = downWord
                val sessionOk = downSessionGen == inputSessionGen
                downRev = -1L
                downWord = null
                downSessionGen = -1L
                if (isTouch) {
                    val s = candidateBindSnap
                    val curWord = if (s != null && s.isComposing && s.candidates.isNotEmpty()) {
                        s.candidates[s.highlightedIndex.coerceIn(0, s.candidates.size - 1)].text
                    } else null
                    if (!sessionOk || expectedWord == null || expectedRev != candidateBindRev || expectedWord != curWord) {
                        return@setOnClickListener
                    }
                }
                performHaptic(it)
                commitPartialBracket(bracket)
            }
        }
    }

    private fun makeMiniActionChip(label: String, onClick: () -> Unit): TextView {
        return TextView(this).apply {
            text = label
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
            gravity = Gravity.CENTER
            setPadding(dp(7), dp(3), dp(7), dp(3))
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply {
                marginStart = dp(4)
            }
            setOnClickListener {
                performHaptic(it)
                onClick()
            }
        }
    }

    private fun refreshSnapshotFromNative() {
        if (nativeHandle == 0L) return
        val raw = runCatching { XingYuNative.getSnapshotJson(nativeHandle) }.getOrNull() ?: return
        val res = XingYuCoreHolder.parseKeyResult(raw)
        currentSnapshot = res.snapshot
        currentRevision = res.revision
        renderTopArea()
        // AND25: Keep Enter/mode key labels in sync after non-applyKeyResult snapshot refreshes (e.g. partial-char commit)
        if (currentBodyKind == PanelMode.LETTERS.name) {
            updateLettersKeyboardDynamicLabels()
        } else if (currentBodyKind == PanelMode.NUMBERS.name) {
            enterKeyBtn?.let { btn ->
                val lbl = resolveEnterLabel()
                if (!btn.text.contentEquals(lbl)) btn.text = lbl
            }
        }
    }

    private fun renderTopArea() {
        if (!::toolbarRow.isInitialized) return
        val snap = currentSnapshot
        val activeComposing = !sensitiveField && snap != null && snap.isComposing

        // Refresh inline accent popup if active
        renderInlineAccentStrip()

        if (!activeComposing) {
            if (candidateGridExpanded) {
                candidateGridExpanded = false
                rebuildBody()
            }
            if (toolbarRow.visibility != View.VISIBLE) toolbarRow.visibility = View.VISIBLE
            if (composingContainer.visibility != View.GONE) composingContainer.visibility = View.GONE
            lastCandScrollKey = ""
            styleToolbarBadges(snap)
            return
        }

        if (toolbarRow.visibility != View.GONE) toolbarRow.visibility = View.GONE
        if (composingContainer.visibility != View.VISIBLE) composingContainer.visibility = View.VISIBLE

        val preText = buildString {
            append(snap!!.preedit)
            if (snap.aiLoading) {
                append("  ·  ")
                append(snap.aiStatus.ifBlank { "AI 混输思考中..." })
            } else if (snap.aiStatus.isNotBlank()) {
                append("  ·  ")
                append(snap.aiStatus)
            }
        }
        if (!preeditTextView.text.contentEquals(preText)) {
            preeditTextView.text = preText
        }
        preeditTextView.setTextColor(skin.preeditText)

        styleMiniChip(selectFirstBtn, false)
        styleMiniChip(selectLastBtn, false)
        val wantAiVis = if (aiEnabledInSettings && !sensitiveField && !noPersonalizedLearning) View.VISIBLE else View.GONE
        if (aiTriggerBtn.visibility != wantAiVis) aiTriggerBtn.visibility = wantAiVis
        val wantAiLbl = if (snap.aiLoading) "✨..." else "✨AI"
        if (!aiTriggerBtn.text.contentEquals(wantAiLbl)) aiTriggerBtn.text = wantAiLbl
        styleMiniChip(aiTriggerBtn, snap.aiLoading)
        val wantExpLbl = if (candidateGridExpanded) "▴" else "▾"
        if (!expandGridBtn.text.contentEquals(wantExpLbl)) expandGridBtn.text = wantExpLbl
        styleMiniChip(expandGridBtn, candidateGridExpanded)

        val prevRev = candidateBindRev
        candidateBindRev = currentRevision
        candidateBindSnap = snap
        val scrollKey = "${snap.rawInput}#${snap.pageNo}"
        if (scrollKey != lastCandScrollKey) {
            lastCandScrollKey = scrollKey
            candidateScrollView.scrollTo(0, 0)
        }
        val cands = snap.candidates
        while (candidatePool.size < cands.size) {
            val slotIdx = candidatePool.size
            val slotState = CandSlotState()
            val tv = TextView(this).apply {
                typeface = Typeface.DEFAULT
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
                setPadding(dp(11), dp(4), dp(11), dp(4))
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT
                ).apply {
                    marginEnd = dp(4)
                }
                // AND01: Bind exact rendered (revision, word) on ACTION_DOWN so async AI rebind before ACTION_UP never commits wrong candidate!
                setOnTouchListener { _, ev ->
                    if (ev.actionMasked == MotionEvent.ACTION_DOWN) {
                        slotState.downRev = candidateBindRev
                        slotState.downWord = candidateBindSnap?.candidates?.getOrNull(slotIdx)?.text
                        slotState.downValid = slotState.downWord != null
                    } else if (ev.actionMasked == MotionEvent.ACTION_CANCEL) {
                        slotState.downValid = false
                        slotState.downRev = -1L
                        slotState.downWord = null
                    }
                    false
                }
                setOnClickListener {
                    val curWord = candidateBindSnap?.candidates?.getOrNull(slotIdx)?.text
                    val isTouchPress = slotState.downRev != -1L
                    val ok = if (isTouchPress) {
                        slotState.downValid && slotState.downRev == candidateBindRev && slotState.downWord == curWord
                    } else {
                        curWord != null
                    }
                    slotState.downValid = false
                    slotState.downRev = -1L
                    slotState.downWord = null
                    if (ok) {
                        performHaptic(it)
                        commitCandidateAt(slotIdx, candidateBindRev)
                    }
                }
                setOnLongClickListener {
                    val s = candidateBindSnap
                    val c = s?.candidates?.getOrNull(slotIdx)
                    val isTouchPress = slotState.downRev != -1L
                    val ok = !isTouchPress || (slotState.downValid && slotState.downRev == candidateBindRev && slotState.downWord == c?.text)
                    slotState.downValid = false
                    slotState.downRev = -1L
                    slotState.downWord = null
                    if (ok && s != null && c != null) {
                        performHaptic(it)
                        showCandidateActionMenu(s, slotIdx, c)
                    }
                    true
                }
            }
            candidatePool.add(tv)
            candidatePoolState.add(slotState)
            candidateStrip.addView(tv)
        }
        val revChanged = prevRev != candidateBindRev
        for (idx in 0 until candidatePool.size) {
            val tv = candidatePool[idx]
            val st = candidatePoolState[idx]
            if (idx < cands.size) {
                val cand = cands[idx]
                val isHi = idx == snap.highlightedIndex
                val label = buildString {
                    append(cand.text)
                    if (cand.isPinned) append("•")
                    if (cand.comment.isNotBlank()) {
                        append(" ")
                        append(cand.comment)
                    }
                }
                if (revChanged || st.lastText != label) {
                    st.downValid = false
                }
                if (tv.visibility != View.VISIBLE) tv.visibility = View.VISIBLE
                if (st.lastText != label) {
                    tv.text = label
                    st.lastText = label
                }
                if (st.lastHi != isHi || st.lastThemeId != skin.id) {
                    tv.setTextColor(if (isHi) skin.hiliteText else skin.textColor)
                    applyRoundedBg(
                        tv,
                        fill = if (isHi) skin.hiliteBg else Color.TRANSPARENT,
                        stroke = if (isHi) skin.hiliteBorder else Color.TRANSPARENT,
                        radiusDp = 8f
                    )
                    st.lastHi = isHi
                    st.lastThemeId = skin.id
                }
            } else {
                st.downValid = false
                if (tv.visibility != View.GONE) tv.visibility = View.GONE
            }
        }
    }

    private fun styleToolbarBadges(snap: CompositionSnapshot?) {
        val isEn = sensitiveField || (snap?.isAsciiMode == true)
        val isTw = !isEn && (snap?.isTraditional == true) && (snap?.isJaMode != true)
        val isJa = !isEn && (snap?.isJaMode == true)
        modeBadgeBtn.text = if (isEn) "英" else "中"

        for (i in 0 until toolbarRow.childCount) {
            val tv = toolbarRow.getChildAt(i) as? TextView ?: continue
            val active = when (tv) {
                modeBadgeBtn -> !isEn && !isJa
                twBadgeBtn -> isTw
                jaBadgeBtn -> isJa
                else -> false
            }
            tv.setTextColor(if (active) skin.hiliteText else skin.textColor)
            applyRoundedBg(
                tv,
                fill = if (active) skin.hiliteBg else Color.TRANSPARENT,
                stroke = if (active) skin.hiliteBorder else Color.TRANSPARENT,
                radiusDp = 8f
            )
        }
    }

    private fun styleMiniChip(tv: TextView, highlighted: Boolean) {
        tv.setTextColor(if (highlighted) skin.hiliteText else skin.labelColor)
        applyRoundedBg(
            tv,
            fill = if (highlighted) skin.hiliteBg else ColorUtils.setAlphaComponent(skin.dividerColor, 140),
            stroke = if (highlighted) skin.hiliteBorder else Color.TRANSPARENT,
            radiusDp = 6f
        )
    }

    private fun renderInlineAccentStrip() {
        val ch = inlineAccentTarget
        if (ch == null) {
            accentPopupStrip.visibility = View.GONE
            return
        }
        val variants = ACCENT_LONG_PRESS[ch] ?: run {
            accentPopupStrip.visibility = View.GONE
            return
        }
        accentPopupStrip.removeAllViews()
        accentPopupStrip.visibility = View.VISIBLE
        accentPopupStrip.setBackgroundColor(skin.hiliteBg)
        variants.forEach { acc ->
            val btn = TextView(this).apply {
                text = acc
                typeface = Typeface.DEFAULT_BOLD
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
                setTextColor(skin.hiliteText)
                gravity = Gravity.CENTER
                layoutParams = LinearLayout.LayoutParams(0, dp(34), 1f)
                setOnClickListener {
                    performHaptic(it)
                    commitDirectText(acc)
                    inlineAccentTarget = null
                    renderInlineAccentStrip()
                }
            }
            accentPopupStrip.addView(btn)
        }
        val closeBtn = TextView(this).apply {
            text = "✕"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setTextColor(skin.labelColor)
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(dp(34), dp(34))
            setOnClickListener {
                inlineAccentTarget = null
                renderInlineAccentStrip()
            }
        }
        accentPopupStrip.addView(closeBtn)
    }

    private fun rebuildBody() {
        if (!::keyboardBodySlot.isInitialized) return
        letterKeyViews.clear()
        shiftKeyBtn = null
        langToggleKeyBtn = null
        commaKeyBtn = null
        spaceKeyBtn = null
        punctKeyBtn = null
        enterKeyBtn = null
        keyboardBodySlot.removeAllViews()
        val (kind, view) = when {
            candidateGridExpanded && currentSnapshot?.isComposing == true -> "GRID" to buildExpandedCandidateGrid()
            panelMode == PanelMode.LETTERS -> PanelMode.LETTERS.name to buildLettersKeyboard()
            panelMode == PanelMode.NUMBERS -> PanelMode.NUMBERS.name to buildNumbersKeyboard()
            panelMode == PanelMode.SYMBOLS -> PanelMode.SYMBOLS.name to buildSymbolsPanel()
            panelMode == PanelMode.EMOJI -> PanelMode.EMOJI.name to buildEmojiPanel()
            else -> PanelMode.LETTERS.name to buildLettersKeyboard()
        }
        currentBodyKind = kind
        keyboardBodySlot.addView(view)
    }

    private fun updateLettersKeyboardDynamicLabels() {
        if (currentBodyKind != PanelMode.LETTERS.name) return
        val upper = shiftState > 0
        for ((ch, tv) in letterKeyViews) {
            val want = if (upper) ch.uppercaseChar().toString() else ch.toString()
            if (!tv.text.contentEquals(want)) tv.text = want
        }
        shiftKeyBtn?.let { btn ->
            val shiftLabel = when (shiftState) {
                2 -> "⇪"
                1 -> "⬆"
                else -> "⇧"
            }
            if (!btn.text.contentEquals(shiftLabel)) btn.text = shiftLabel
            styleKeyButton(btn, isSpecial = true, isPrimary = shiftState > 0)
        }
        val snap = currentSnapshot
        val isEn = sensitiveField || (snap?.isAsciiMode == true)
        val langLabel = if (isEn) "中" else "英"
        langToggleKeyBtn?.let { if (!it.text.contentEquals(langLabel)) it.text = langLabel }
        val commaLabel = when {
            isEn -> ","
            snap?.isJaMode == true -> "、"
            else -> "，"
        }
        commaKeyBtn?.let { if (!it.text.contentEquals(commaLabel)) it.text = commaLabel }
        val spaceLabel = when {
            sensitiveField -> "密码安全直输"
            snap?.isAsciiMode == true -> "English"
            snap?.isJaMode == true -> "星语 · 日本語"
            snap?.isTraditional == true -> "星语 · 繁 ($inputModeLabel)"
            else -> "星语 · $inputModeLabel"
        }
        spaceKeyBtn?.let {
            if (!it.text.contentEquals(spaceLabel)) {
                it.text = spaceLabel
                it.setTextSize(TypedValue.COMPLEX_UNIT_SP, if (spaceLabel.length > 3) 12.5f else 17.5f)
            }
        }
        val punctLabel = if (isEn) "." else "。"
        punctKeyBtn?.let { if (!it.text.contentEquals(punctLabel)) it.text = punctLabel }
        val enterLabel = resolveEnterLabel()
        enterKeyBtn?.let {
            if (!it.text.contentEquals(enterLabel)) {
                it.text = enterLabel
                it.setTextSize(TypedValue.COMPLEX_UNIT_SP, if (enterLabel.length > 3) 12.5f else 17.5f)
            }
        }
    }

    private fun buildExpandedCandidateGrid(): View {
        val snap = currentSnapshot ?: return buildLettersKeyboard()
        val container = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(skin.panelBg)
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                dp(224)
            )
            setPadding(dp(6), dp(4), dp(6), dp(4))
        }
        val scroll = ScrollView(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }
        val grid = GridLayout(this).apply {
            columnCount = 4
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }
        val renderedRev = currentRevision
        snap.candidates.forEachIndexed { idx, cand ->
            val cell = TextView(this).apply {
                text = if (cand.isPinned) "${cand.text}•" else cand.text
                typeface = Typeface.DEFAULT
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
                setTextColor(if (idx == snap.highlightedIndex) skin.hiliteText else skin.textColor)
                gravity = Gravity.CENTER
                setPadding(dp(6), dp(10), dp(6), dp(10))
                background = roundedRect(
                    fill = if (idx == snap.highlightedIndex) skin.hiliteBg else Color.TRANSPARENT,
                    stroke = skin.dividerColor,
                    radiusDp = 8f
                )
                layoutParams = GridLayout.LayoutParams().apply {
                    width = 0
                    columnSpec = GridLayout.spec(GridLayout.UNDEFINED, 1f)
                    setMargins(dp(3), dp(3), dp(3), dp(3))
                }
                setOnClickListener {
                    performHaptic(it)
                    candidateGridExpanded = false
                    commitCandidateAt(idx, renderedRev)
                    rebuildBody()
                }
                setOnLongClickListener {
                    performHaptic(it)
                    showCandidateActionMenu(snap, idx, cand)
                    true
                }
            }
            grid.addView(cell)
        }
        scroll.addView(grid)
        container.addView(scroll)

        val footer = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(38)
            )
        }
        footer.addView(makeKeyButton("◀ 上一页", 1f, isSpecial = true) {
            sendNativeKey(0xFF55, 0)
            rebuildBody()
        })
        footer.addView(makeKeyButton("下一页 ▶", 1f, isSpecial = true) {
            sendNativeKey(0xFF56, 0)
            rebuildBody()
        })
        footer.addView(makeKeyButton("返回键盘", 1f, isPrimary = true) {
            candidateGridExpanded = false
            rebuildBody()
        })
        container.addView(footer)
        return container
    }

    private fun buildLettersKeyboard(): View {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }
        val rows = listOf(
            listOf("q", "w", "e", "r", "t", "y", "u", "i", "o", "p"),
            listOf("a", "s", "d", "f", "g", "h", "j", "k", "l"),
            listOf("z", "x", "c", "v", "b", "n", "m"),
        )
        val upper = shiftState > 0

        // Row 1
        box.addView(makeKeyRow().apply {
            rows[0].forEach { k -> addView(makeLetterKey(k, upper)) }
        })

        // Row 2 (centered with subtle side padding like commercial keyboards)
        box.addView(makeKeyRow().apply {
            setPadding(dp(14), 0, dp(14), 0)
            rows[1].forEach { k -> addView(makeLetterKey(k, upper)) }
        })

        // Row 3: Shift + z..m + Backspace
        box.addView(makeKeyRow().apply {
            val shiftLabel = when (shiftState) {
                2 -> "⇪"
                1 -> "⬆"
                else -> "⇧"
            }
            val sBtn = makeKeyButton(shiftLabel, 1.45f, isSpecial = true, isPrimary = shiftState > 0) {
                val now = System.currentTimeMillis()
                val snap = currentSnapshot
                val allowCapsLock = sensitiveField || (snap != null && !snap.isComposing && snap.isAsciiMode) || nativeHandle == 0L
                if (allowCapsLock) {
                    shiftState = when {
                        shiftState == 1 && (now - lastShiftTapMs) < 350L -> 2
                        shiftState > 0 -> 0
                        else -> 1
                    }
                } else {
                    shiftState = if (shiftState == 0) 1 else 0
                }
                lastShiftTapMs = now
                updateLettersKeyboardDynamicLabels()
            }
            shiftKeyBtn = sBtn
            addView(sBtn)
            rows[2].forEach { k -> addView(makeLetterKey(k, upper)) }
            addView(makeBackspaceButton(1.45f))
        })

        // Row 4: 123 | 中/英 | 🌐 | Space (dynamic mode label) | 。/, | Enter
        val snap = currentSnapshot
        val isEn = sensitiveField || (snap?.isAsciiMode == true)
        val spaceLabel = when {
            sensitiveField -> "密码安全直输"
            snap?.isAsciiMode == true -> "English"
            snap?.isJaMode == true -> "星语 · 日本語"
            snap?.isTraditional == true -> "星语 · 繁 ($inputModeLabel)"
            else -> "星语 · $inputModeLabel"
        }
        val punctKey = when {
            isEn -> "."
            snap?.isJaMode == true -> "。"
            else -> "。"
        }
        val commaKey = when {
            isEn -> ","
            snap?.isJaMode == true -> "、"
            else -> "，"
        }

        box.addView(makeKeyRow().apply {
            addView(makeKeyButton("123", 1.25f, isSpecial = true) {
                panelMode = PanelMode.NUMBERS
                rebuildBody()
            })
            val lBtn = makeKeyButton(if (isEn) "中" else "英", 1.05f, isSpecial = true) {
                // CORE01: Soft-keyboard 中/英 toggle always works regardless of hardware Shift-tap setting!
                if (!sensitiveField) toggleModeCmd(0)
            }
            langToggleKeyBtn = lBtn
            addView(lBtn)
            val cBtn = makeKeyButton(commaKey, 0.85f) {
                handlePunctKey(',')
            }
            commaKeyBtn = cBtn
            addView(cBtn)
            val spBtn = makeSpaceKeyButton(spaceLabel, 3.3f)
            spaceKeyBtn = spBtn
            addView(spBtn)
            val pBtn = makeKeyButton(punctKey, 0.85f) {
                handlePunctKey('.')
            }
            punctKeyBtn = pBtn
            addView(pBtn)
            addView(makeKeyButton("🌐", 0.9f, isSpecial = true) {
                switchInputMethodCompat()
            })
            val eBtn = makeKeyButton(resolveEnterLabel(), 1.55f, isPrimary = true) {
                handleEnterKey()
            }
            enterKeyBtn = eBtn
            addView(eBtn)
        })
        return box
    }

    private fun buildNumbersKeyboard(): View {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val isEn = sensitiveField || (currentSnapshot?.isAsciiMode == true)
        numbersBuiltAsciiSubPage = numbersAsciiSubPage
        numbersBuiltIsEn = isEn
        val rows = if (numbersAsciiSubPage) {
            listOf(
                listOf("_", "!", ":", "=", "?", ";", "\"", "'", "\\", "|"),
                listOf("~", "^", "*", "<", ">", "[", "]", "{", "}", "`"),
                listOf("@", "#", "$", "%", "&", "-", "+", "(", ")", "/"),
            )
        } else if (isEn) {
            listOf(
                listOf("1", "2", "3", "4", "5", "6", "7", "8", "9", "0"),
                listOf("@", "#", "$", "%", "&", "-", "+", "(", ")", "/"),
                listOf(".", ",", ":", ";", "!", "?", "_", "=", "\"", "'"),
            )
        } else {
            listOf(
                listOf("1", "2", "3", "4", "5", "6", "7", "8", "9", "0"),
                listOf("，", "。", "？", "！", "：", "；", "（", "）", ".", ":"),
                listOf("—", "~", "…", "、", "《", "》", "【", "】", "「", "」"),
            )
        }
        rows.forEach { r ->
            box.addView(makeKeyRow().apply {
                r.forEach { sym ->
                    addView(makeKeyButton(sym, 1f) {
                        // AND02 + AUX01C: Route ';' and '\'' while composing, '-' only in Japanese mode,
                        // and '/' while composing in Shuangpin for Xiaohe aux shape filtering (`ui/o`)!
                        val snap = currentSnapshot
                        val routeToEngine = !sensitiveField && snap?.isComposing == true &&
                            (sym == ";" || sym == "'" || sym == "/" || (sym == "-" && snap.isJaMode))
                        if (routeToEngine) {
                            sendNativeKey(sym[0].code, 0, fallbackText = sym)
                        } else {
                            commitDirectText(sym)
                        }
                    })
                }
            })
        }
        box.addView(makeKeyRow().apply {
            addView(makeKeyButton("返回", 1.25f, isSpecial = true) {
                numbersAsciiSubPage = false
                panelMode = PanelMode.LETTERS
                rebuildBody()
            })
            addView(makeKeyButton(if (numbersAsciiSubPage) "123" else "#+=", 1.25f, isSpecial = true, isPrimary = numbersAsciiSubPage) {
                numbersAsciiSubPage = !numbersAsciiSubPage
                rebuildBody()
            })
            addView(makeKeyButton("希腊/数学", 1.5f, isSpecial = true) {
                panelMode = PanelMode.SYMBOLS
                rebuildBody()
            })
            addView(makeSpaceKeyButton("空格", 2.0f))
            addView(makeBackspaceButton(1.25f))
            val numEnter = makeKeyButton(resolveEnterLabel(), 1.45f, isPrimary = true) { handleEnterKey() }
            enterKeyBtn = numEnter
            addView(numEnter)
        })
        return box
    }

    private fun buildSymbolsPanel(): View {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val rows = listOf(
            listOf("α", "β", "γ", "δ", "ε", "θ", "λ", "μ", "π", "σ"),
            listOf("ω", "Ω", "Δ", "∑", "∫", "∞", "√", "±", "≠", "≈"),
            listOf("≥", "≤", "×", "÷", "°", "℃", "→", "←", "↑", "↓"),
            listOf("✅", "❌", "★", "☆", "△", "▲", "¥", "$", "€", "£"),
        )
        rows.forEach { r ->
            box.addView(makeKeyRow().apply {
                r.forEach { sym ->
                    addView(makeKeyButton(sym, 1f) { commitDirectText(sym) })
                }
            })
        }
        box.addView(makeKeyRow().apply {
            addView(makeKeyButton("返回键盘", 2f, isPrimary = true) {
                panelMode = PanelMode.LETTERS
                rebuildBody()
            })
            addView(makeKeyButton("123", 1.4f, isSpecial = true) {
                panelMode = PanelMode.NUMBERS
                rebuildBody()
            })
            addView(makeKeyButton("😊 表情国旗", 2f, isSpecial = true) {
                panelMode = PanelMode.EMOJI
                rebuildBody()
            })
            addView(makeBackspaceButton(1.4f))
        })
        return box
    }

    private fun buildEmojiPanel(): View {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val rows = listOf(
            listOf("🇹🇼", "🇨🇳", "🇯🇵", "🇺🇸", "🇬🇧", "🇫🇷", "🇩🇪", "🇰🇷", "🇭🇰", "🇸🇬"),
            listOf("😊", "😂", "🤣", "🥹", "😍", "🤔", "😅", "🙏", "👍", "👏"),
            listOf("❤️", "🔥", "✨", "⭐", "🎉", "🚀", "💡", "⚡", "📌", "✅"),
            listOf("💻", "📱", "🎓", "📊", "📝", "📅", "☕", "🍜", "🍣", "🎮"),
        )
        rows.forEach { r ->
            box.addView(makeKeyRow().apply {
                r.forEach { emoji ->
                    addView(makeKeyButton(emoji, 1f) { commitDirectText(emoji) })
                }
            })
        }
        box.addView(makeKeyRow().apply {
            addView(makeKeyButton("返回键盘", 2.2f, isPrimary = true) {
                panelMode = PanelMode.LETTERS
                rebuildBody()
            })
            addView(makeKeyButton("符 数学希腊", 2f, isSpecial = true) {
                panelMode = PanelMode.SYMBOLS
                rebuildBody()
            })
            addView(makeBackspaceButton(1.6f))
        })
        return box
    }

    private fun makeKeyRow(): LinearLayout {
        val rowHeightDp = if (isLandscape) 38 else 48
        return LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(rowHeightDp)
            ).apply {
                topMargin = dp(if (isLandscape) 3 else 4)
            }
        }
    }

    private fun makeLetterKey(letter: String, upper: Boolean): TextView {
        val ch = letter[0]
        val display = if (upper) letter.uppercase() else letter
        val hasAccent = ACCENT_LONG_PRESS.containsKey(ch)
        val btn = makeKeyButton(
            label = display,
            weight = 1f,
            onLongPress = if (hasAccent) {
                {
                    inlineAccentTarget = if (shiftState > 0) ch.uppercaseChar() else ch
                    renderInlineAccentStrip()
                }
            } else null
        ) {
            val activeChar = if (shiftState > 0) ch.uppercaseChar() else ch
            handleLetterTap(activeChar)
        }
        letterKeyViews.add(ch to btn)
        return btn
    }

    private fun styleKeyButton(
        tv: TextView,
        isSpecial: Boolean = false,
        isPrimary: Boolean = false,
        isPressed: Boolean = false,
    ) {
        val baseBg = when {
            isPrimary -> skin.accentColor
            isSpecial && skin.isDark -> ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.14f)
            isSpecial -> ColorUtils.blendARGB(skin.panelBg, Color.parseColor("#94A3B8"), 0.24f)
            skin.isDark -> ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.22f)
            else -> Color.WHITE
        }
        val keyBg = if (isPressed) {
            ColorUtils.blendARGB(baseBg, if (skin.isDark || isPrimary) Color.WHITE else skin.accentColor, 0.22f)
        } else {
            baseBg
        }
        val keyFg = if (isPrimary) Color.WHITE else skin.textColor
        val keyStroke = if (isPrimary) Color.TRANSPARENT else ColorUtils.setAlphaComponent(skin.panelBorder, 150)
        tv.setTextColor(keyFg)
        applyRoundedBg(tv, keyBg, keyStroke, 7f)
    }

    private fun makeKeyButton(
        label: String,
        weight: Float,
        isSpecial: Boolean = false,
        isPrimary: Boolean = false,
        onLongPress: (() -> Unit)? = null,
        onClick: () -> Unit,
    ): TextView {
        return TextView(this).apply {
            text = label
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (label.length > 3) 12.5f else 17.5f)
            gravity = Gravity.CENTER
            isClickable = true
            styleKeyButton(this, isSpecial = isSpecial, isPrimary = isPrimary)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, weight).apply {
                setMargins(dp(2.5f), dp(1), dp(2.5f), dp(1))
            }
            // TalkBack & accessibility click path; physical touch calls v.performClick() on valid ACTION_UP
            setOnClickListener { onClick() }
            var longFired = false
            var cancelled = false
            var downSessionGen = -1L
            val longRunnable = if (onLongPress != null) {
                Runnable {
                    if (cancelled || downSessionGen != inputSessionGen || !isInputViewShown) {
                        styleKeyButton(this, isSpecial = isSpecial, isPrimary = isPrimary, isPressed = false)
                        return@Runnable
                    }
                    longFired = true
                    performHaptic(this)
                    styleKeyButton(this, isSpecial = isSpecial, isPrimary = isPrimary, isPressed = false)
                    onLongPress()
                }
            } else null
            setOnTouchListener { v, ev ->
                when (ev.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        longFired = false
                        cancelled = false
                        downSessionGen = inputSessionGen
                        performHaptic(v)
                        styleKeyButton(this, isSpecial = isSpecial, isPrimary = isPrimary, isPressed = true)
                        if (longRunnable != null) {
                            mainHandler.removeCallbacks(longRunnable)
                            mainHandler.postDelayed(longRunnable, 420L)
                        }
                        true
                    }
                    MotionEvent.ACTION_MOVE -> {
                        val slop = cachedTouchSlop
                        val inside = ev.x >= -slop && ev.x <= v.width + slop &&
                            ev.y >= -slop && ev.y <= v.height + slop
                        if (!inside && !cancelled) {
                            cancelled = true
                            downSessionGen = -1L
                            if (longRunnable != null) mainHandler.removeCallbacks(longRunnable)
                            styleKeyButton(this, isSpecial = isSpecial, isPrimary = isPrimary, isPressed = false)
                        }
                        true
                    }
                    MotionEvent.ACTION_UP -> {
                        if (longRunnable != null) mainHandler.removeCallbacks(longRunnable)
                        styleKeyButton(this, isSpecial = isSpecial, isPrimary = isPrimary, isPressed = false)
                        val sessionOk = (downSessionGen == inputSessionGen)
                        downSessionGen = -1L
                        if (!longFired && !cancelled && sessionOk) {
                            v.performClick()
                        }
                        true
                    }
                    MotionEvent.ACTION_CANCEL -> {
                        cancelled = true
                        downSessionGen = -1L
                        if (longRunnable != null) mainHandler.removeCallbacks(longRunnable)
                        styleKeyButton(this, isSpecial = isSpecial, isPrimary = isPrimary, isPressed = false)
                        true
                    }
                    else -> false
                }
            }
        }
    }

    // AND11: Bind rendered (snapshot, revision, sessionGen) on ACTION_DOWN so async AI updates before ACTION_UP
    // never cause Space to commit an unseen candidate.
    private fun makeSpaceKeyButton(label: String, weight: Float): TextView {
        return TextView(this).apply {
            text = label
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (label.length > 3) 12.5f else 17.5f)
            gravity = Gravity.CENTER
            isClickable = true
            styleKeyButton(this, isSpecial = false, isPrimary = false)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, weight).apply {
                setMargins(dp(2.5f), dp(1), dp(2.5f), dp(1))
            }
            var cancelled = false
            var downSnap: CompositionSnapshot? = null
            var downRev: Long = -1L
            var downSessionGen: Long = -1L
            setOnClickListener {
                if (downRev != -1L) {
                    val snap = downSnap
                    val rev = downRev
                    val genOk = (downSessionGen == inputSessionGen)
                    downSnap = null
                    downRev = -1L
                    downSessionGen = -1L
                    if (genOk) {
                        handleSpaceKey(snap, rev)
                    }
                } else {
                    handleSpaceKey(currentSnapshot, currentRevision)
                }
            }
            setOnTouchListener { v, ev ->
                when (ev.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        cancelled = false
                        downSnap = currentSnapshot
                        downRev = currentRevision
                        downSessionGen = inputSessionGen
                        performHaptic(v)
                        styleKeyButton(this, isSpecial = false, isPrimary = false, isPressed = true)
                        true
                    }
                    MotionEvent.ACTION_MOVE -> {
                        val slop = cachedTouchSlop
                        val inside = ev.x >= -slop && ev.x <= v.width + slop &&
                            ev.y >= -slop && ev.y <= v.height + slop
                        if (!inside && !cancelled) {
                            cancelled = true
                            downSnap = null
                            downRev = -1L
                            downSessionGen = -1L
                            styleKeyButton(this, isSpecial = false, isPrimary = false, isPressed = false)
                        }
                        true
                    }
                    MotionEvent.ACTION_UP -> {
                        styleKeyButton(this, isSpecial = false, isPrimary = false, isPressed = false)
                        if (!cancelled && downSessionGen == inputSessionGen) {
                            v.performClick()
                        } else {
                            downSnap = null
                            downRev = -1L
                            downSessionGen = -1L
                        }
                        true
                    }
                    MotionEvent.ACTION_CANCEL -> {
                        cancelled = true
                        downSnap = null
                        downRev = -1L
                        downSessionGen = -1L
                        styleKeyButton(this, isSpecial = false, isPrimary = false, isPressed = false)
                        true
                    }
                    else -> false
                }
            }
        }
    }

    private fun makeBackspaceButton(weight: Float): TextView {
        return TextView(this).apply {
            text = "⌫"
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 17.5f)
            gravity = Gravity.CENTER
            isClickable = true
            styleKeyButton(this, isSpecial = true)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, weight).apply {
                setMargins(dp(2.5f), dp(1), dp(2.5f), dp(1))
            }
            setOnClickListener { performBackspace(isRepeat = false) }
            setOnTouchListener { v, event ->
                when (event.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        backspaceSessionGen = inputSessionGen
                        performHaptic(v)
                        styleKeyButton(this, isSpecial = true, isPressed = true)
                        performBackspace(isRepeat = false)
                        backspaceRepeating = true
                        mainHandler.removeCallbacks(backspaceRepeater)
                        mainHandler.postDelayed(backspaceRepeater, 380L)
                        true
                    }
                    MotionEvent.ACTION_MOVE -> {
                        val slop = cachedTouchSlop
                        val inside = event.x >= -slop && event.x <= v.width + slop &&
                            event.y >= -slop && event.y <= v.height + slop
                        if (!inside && backspaceRepeating) {
                            backspaceRepeating = false
                            backspaceSessionGen = -1L
                            mainHandler.removeCallbacks(backspaceRepeater)
                            styleKeyButton(this, isSpecial = true, isPressed = false)
                        }
                        true
                    }
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                        backspaceRepeating = false
                        backspaceSessionGen = -1L
                        mainHandler.removeCallbacks(backspaceRepeater)
                        styleKeyButton(this, isSpecial = true, isPressed = false)
                        true
                    }
                    else -> false
                }
            }
        }
    }

    private fun handleLetterTap(ch: Char) {
        mainHandler.removeCallbacks(aiPoller)
        inlineAccentTarget = null
        if (nativeHandle == 0L || sensitiveField || currentSnapshot?.isAsciiMode == true) {
            safeIc { it.commitText(ch.toString(), 1) }
            if (shiftState == 1) {
                shiftState = 0
                updateLettersKeyboardDynamicLabels()
            }
            return
        }
        val mask = if (ch.isUpperCase()) 1 else 0
        // AND01: Safe direct fallback when native engine leaves printable ASCII unhandled (e.g. Shift+A idle or 64-byte cap)
        sendNativeKey(ch.code, mask, fallbackText = ch.toString())
        if (shiftState == 1) {
            shiftState = 0
            updateLettersKeyboardDynamicLabels()
        }
    }

    private fun handlePunctKey(asciiPunct: Char) {
        mainHandler.removeCallbacks(aiPoller)
        if (nativeHandle == 0L || sensitiveField || currentSnapshot?.isAsciiMode == true) {
            safeIc { it.commitText(asciiPunct.toString(), 1) }
            return
        }
        // AND04: Drain full composing buffer; if preedit cannot make progress, keep it intact without injecting suffix ahead
        if (!flushComposingBeforeDirect()) return
        sendNativeKey(asciiPunct.code, 0, fallbackText = asciiPunct.toString())
    }

    private fun switchInputMethodCompat() {
        val imm = getSystemService(INPUT_METHOD_SERVICE) as? InputMethodManager
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            if (!switchToNextInputMethod(false)) {
                imm?.showInputMethodPicker()
            }
        } else {
            imm?.showInputMethodPicker()
        }
    }

    private fun handleSpaceKey(
        boundSnap: CompositionSnapshot? = currentSnapshot,
        boundRev: Long = currentRevision,
    ) {
        val snap = boundSnap
        if (!sensitiveField && snap?.isComposing == true) {
            // A21 + AND11 + AND23 + AND39: Commit ONLY the exact highlighted candidate rendered on screen at boundRev;
            // keep aiPoller alive when Space is a zero-candidate no-op so async AI results still arrive!
            if (snap.candidates.isNotEmpty()) {
                mainHandler.removeCallbacks(aiPoller)
                val hi = snap.highlightedIndex.coerceIn(0, snap.candidates.size - 1)
                commitCandidateAt(hi, boundRev)
            }
        } else {
            mainHandler.removeCallbacks(aiPoller)
            safeIc { it.commitText(" ", 1) }
        }
    }

    private fun handleEnterKey() {
        mainHandler.removeCallbacks(aiPoller)
        if (!sensitiveField && currentSnapshot?.isComposing == true) {
            sendNativeKey(0xFF0D, 0)
            return
        }
        safeIc { ic ->
            val imeOpts = currentInputEditorInfo?.imeOptions ?: 0
            val noEnterAction = (imeOpts and EditorInfo.IME_FLAG_NO_ENTER_ACTION) != 0
            val action = imeOpts and EditorInfo.IME_MASK_ACTION
            if (!noEnterAction && action != EditorInfo.IME_ACTION_NONE && action != EditorInfo.IME_ACTION_UNSPECIFIED) {
                ic.performEditorAction(action)
            } else {
                ic.commitText("\n", 1)
            }
        }
    }

    private fun resolveEnterLabel(): String {
        if (!sensitiveField && currentSnapshot?.isComposing == true) return "确认"
        val imeOpts = currentInputEditorInfo?.imeOptions ?: 0
        if ((imeOpts and EditorInfo.IME_FLAG_NO_ENTER_ACTION) != 0) return "换行"
        return when (imeOpts and EditorInfo.IME_MASK_ACTION) {
            EditorInfo.IME_ACTION_SEARCH -> "搜索"
            EditorInfo.IME_ACTION_SEND -> "发送"
            EditorInfo.IME_ACTION_GO -> "前往"
            EditorInfo.IME_ACTION_NEXT -> "下一项"
            EditorInfo.IME_ACTION_DONE -> "完成"
            else -> "换行"
        }
    }

    private fun performBackspace(isRepeat: Boolean = false) {
        mainHandler.removeCallbacks(aiPoller)
        if (!sensitiveField && currentSnapshot?.isComposing == true) {
            sendNativeKey(0xFF08, 0)
            return
        }
        // AND12: Always dispatch editor-native KEYCODE_DEL directly (zero synchronous getSelectedText/getTextBeforeCursor
        // Binder IPC stalls on main thread; editors natively handle selection, ZWJ emoji/surrogates, and password fields).
        safeIc { ic ->
            ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DEL))
            ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DEL))
        }
    }

    private fun sendNativeKey(keycode: Int, mask: Int, fallbackText: String? = null) {
        if (nativeHandle == 0L) {
            if (!fallbackText.isNullOrEmpty()) safeIc { it.commitText(fallbackText, 1) }
            return
        }
        val raw = runCatching { XingYuNative.processKey(nativeHandle, keycode, mask, sensitiveField) }.getOrNull()
        val res = if (raw != null) XingYuCoreHolder.parseKeyResult(raw) else KeyResult(false, null, 0L, null)
        applyKeyResult(res)
        if (!res.handled && res.commit.isNullOrEmpty() && !fallbackText.isNullOrEmpty()) {
            // AND01: Always settle active preedit BEFORE committing an unhandled fallback char so order never inverts!
            if (!sensitiveField && currentSnapshot?.isComposing == true) {
                if (!flushComposingBeforeDirect()) return
            }
            safeIc { it.commitText(fallbackText, 1) }
        }
    }

    private fun commitCandidateAt(index: Int, expectedRev: Long = currentRevision) {
        if (nativeHandle == 0L) return
        mainHandler.removeCallbacks(aiPoller)
        val raw = runCatching { XingYuNative.selectCandidate(nativeHandle, index, expectedRev) }.getOrNull() ?: return
        applyKeyResult(XingYuCoreHolder.parseKeyResult(raw))
    }

    private fun commitPartialBracket(bracket: Char) {
        if (nativeHandle == 0L || sensitiveField) return
        mainHandler.removeCallbacks(aiPoller)
        // A21: Extract first/last grapheme from the exact rendered highlighted candidate on screen!
        val snap = currentSnapshot ?: return
        if (!snap.isComposing || snap.candidates.isEmpty()) return
        val hi = snap.highlightedIndex.coerceIn(0, snap.candidates.size - 1)
        val text = snap.candidates[hi].text
        val picked = if (bracket == '[') firstGrapheme(text) else lastGrapheme(text)
        if (picked.isNotEmpty()) {
            runCatching { XingYuNative.clearComposition(nativeHandle) }
            safeIc { it.commitText(picked, 1) }
            refreshSnapshotFromNative()
        }
    }

    private fun toggleModeCmd(cmd: Int) {
        if (nativeHandle == 0L) return
        mainHandler.removeCallbacks(aiPoller)
        // AND24: Soft 中/英 key respects settings.hotkeys.shift_commit_ascii to preserve typed pinyin before toggling!
        if (cmd == 0 && !sensitiveField && shiftCommitAscii) {
            val snap = currentSnapshot
            if (snap != null && snap.isComposing && snap.rawInput.isNotEmpty() && snap.rawInput != "/ac") {
                safeIc { it.commitText(snap.rawInput, 1) }
            }
        }
        val raw = runCatching { XingYuNative.toggleMode(nativeHandle, cmd) }.getOrNull() ?: return
        val res = XingYuCoreHolder.parseKeyResult(raw)
        applyKeyResult(res)
        if (currentBodyKind == PanelMode.LETTERS.name) {
            updateLettersKeyboardDynamicLabels()
        } else if (currentBodyKind == PanelMode.NUMBERS.name) {
            rebuildBody()
        }
    }

    private fun triggerAiMixedInput() {
        val snap = currentSnapshot ?: return
        if (nativeHandle == 0L || sensitiveField || noPersonalizedLearning || !aiEnabledInSettings || !snap.isComposing) return
        // AND32: Block AI immediately if the user revoked ai.enabled or its toggle failed to persist!
        if (XingYuCoreHolder.aiRevokedPending || XingYuCoreHolder.failedConsentFields.contains("ai.enabled")) return
        // A22: Native triggerAi is already non-blocking (spawns async Tokio task and returns immediately).
        val raw = runCatching { XingYuNative.triggerAi(nativeHandle, "") }.getOrNull() ?: return
        val res = XingYuCoreHolder.parseKeyResult(raw)
        if (res.snapshot != null && (res.revision == 0L || res.revision >= currentRevision)) {
            currentSnapshot = res.snapshot
            if (res.revision > 0L) currentRevision = res.revision
            renderTopArea()
            if (candidateGridExpanded) rebuildBody()
        }
        aiPollDeadlineMs = SystemClock.elapsedRealtime() + 32_000L
        mainHandler.removeCallbacks(aiPoller)
        mainHandler.postDelayed(aiPoller, 180L)
    }

    private fun flushComposingBeforeDirect(): Boolean {
        // AND04 + AND40: Loop strictly while rawInput shrinks; if a composing state has zero candidates,
        // return false instead of simulating Enter (never dump raw codes like `woZZ` on punctuation/digits!).
        while (!sensitiveField && currentSnapshot?.isComposing == true) {
            val snap = currentSnapshot ?: break
            val prevRaw = snap.rawInput
            if (snap.candidates.isEmpty()) {
                return false
            }
            val hi = snap.highlightedIndex.coerceIn(0, snap.candidates.size - 1)
            commitCandidateAt(hi, currentRevision)
            val after = currentSnapshot
            if (after?.isComposing == true && after.rawInput.length >= prevRaw.length) {
                return false
            }
        }
        return true
    }

    private fun commitDirectText(text: String) {
        // AND04: Ensure all composing segments are flushed before inserting trailing digits/symbols
        if (!flushComposingBeforeDirect()) return
        safeIc { it.commitText(text, 1) }
    }

    private fun applyKeyResult(res: KeyResult) {
        if (!res.commit.isNullOrEmpty()) {
            safeIc { it.commitText(res.commit, 1) }
            commitsSinceFlush += 1
            if (commitsSinceFlush >= 16) {
                flushUserFreqAsync()
            }
        }
        if (res.snapshot != null) {
            val prevComposing = currentSnapshot?.isComposing == true
            val prevMode = currentSnapshot?.modeBadge
            val prevIsEn = sensitiveField || (currentSnapshot?.isAsciiMode == true)
            currentSnapshot = res.snapshot
            if (res.revision > 0L) currentRevision = res.revision
            renderTopArea()
            val nowIsEn = sensitiveField || res.snapshot.isAsciiMode
            // A23: Refresh expanded candidate grid on snapshot update; otherwise update dynamic labels
            // in place on LETTERS keyboard instead of tearing down and re-inflating ~35 Views per word!
            if (candidateGridExpanded) {
                rebuildBody()
            } else if (currentBodyKind == PanelMode.LETTERS.name) {
                if (prevComposing != res.snapshot.isComposing || prevMode != res.snapshot.modeBadge) {
                    updateLettersKeyboardDynamicLabels()
                }
            } else if (currentBodyKind == PanelMode.NUMBERS.name) {
                if (prevIsEn != nowIsEn || numbersBuiltIsEn != nowIsEn) {
                    rebuildBody()
                } else if (prevComposing != res.snapshot.isComposing) {
                    enterKeyBtn?.let { btn ->
                        val lbl = resolveEnterLabel()
                        if (!btn.text.contentEquals(lbl)) btn.text = lbl
                    }
                }
            }
        }
    }

    private fun showCandidateActionMenu(snap: CompositionSnapshot, idx: Int, cand: CandidateItem) {
        if (sensitiveField || !::rootContainer.isInitialized || !rootContainer.isAttachedToWindow || !isInputViewShown) return
        val dialogSessionGen = inputSessionGen
        val dialogRev = currentRevision
        val dialogAcctKey = activeAccountKey
        // AND03: Use exact core-returned global native rank and cross-page neighbors so end-of-page moves always work!
        val fallbackPos = (snap.pageNo.coerceAtLeast(0) * snap.pageSize.coerceAtLeast(1)) + idx + 1
        val coreRank = snap.candidateNativeRanks.getOrNull(idx)?.takeIf { it > 0 } ?: fallbackPos
        val neighborPrev = snap.candidatePrevWords.getOrNull(idx) ?: snap.candidates.getOrNull(idx - 1)?.text ?: ""
        val neighborNext = snap.candidateNextWords.getOrNull(idx) ?: snap.candidates.getOrNull(idx + 1)?.text ?: ""

        // AND04: In incognito / IME_FLAG_NO_PERSONALIZED_LEARNING fields, hide all persistent preference mutations!
        val entries = ArrayList<Pair<String, () -> Unit>>(7)
        if (!noPersonalizedLearning) {
            entries.add("📌 固定到首位（云同步）" to { runCandidateAction("pin", snap, cand.text, coreRank, "", dialogSessionGen, dialogRev, dialogAcctKey) })
            entries.add("◀ 前移一位" to { runCandidateAction("up", snap, cand.text, coreRank, neighborPrev, dialogSessionGen, dialogRev, dialogAcctKey) })
            entries.add("▶ 后移一位" to { runCandidateAction("down", snap, cand.text, coreRank, neighborNext, dialogSessionGen, dialogRev, dialogAcctKey) })
            entries.add("🗑 删词隐藏（云同步）" to { runCandidateAction("delete", snap, cand.text, coreRank, "", dialogSessionGen, dialogRev, dialogAcctKey) })
        }
        entries.add("「首字」以词定字上屏" to {
            val first = firstGrapheme(cand.text)
            if (first.isNotEmpty()) {
                runCatching { XingYuNative.clearComposition(nativeHandle) }
                safeIc { it.commitText(first, 1) }
                refreshSnapshotFromNative()
            }
        })
        entries.add("「尾字」以词定字上屏" to {
            val last = lastGrapheme(cand.text)
            if (last.isNotEmpty()) {
                runCatching { XingYuNative.clearComposition(nativeHandle) }
                safeIc { it.commitText(last, 1) }
                refreshSnapshotFromNative()
            }
        })
        if (!noPersonalizedLearning) {
            entries.add("↺ 还原该编码默认排序" to { runCandidateAction("reset", snap, cand.text, coreRank, "", dialogSessionGen, dialogRev, dialogAcctKey) })
        }
        val options = entries.map { it.first }.toTypedArray()

        val dialog = AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
            .setTitle("管理候选「${cand.text}」")
            .setItems(options) { _, which ->
                if (inputSessionGen != dialogSessionGen || currentRevision != dialogRev || nativeHandle == 0L) {
                    return@setItems
                }
                entries.getOrNull(which)?.second?.invoke()
            }
            .create()
        safeDismissCandidateDialog()
        val token = rootContainer.windowToken ?: window?.window?.attributes?.token
        if (token != null) {
            dialog.window?.let { w ->
                val lp = w.attributes
                lp.token = token
                lp.type = WindowManager.LayoutParams.TYPE_APPLICATION_ATTACHED_DIALOG
                w.attributes = lp
                w.addFlags(WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM)
            }
            dialog.setOnDismissListener {
                if (activeCandidateDialog === dialog) activeCandidateDialog = null
            }
            activeCandidateDialog = dialog
            runCatching { dialog.show() }.onFailure { activeCandidateDialog = null }
        }
    }

    private fun runCandidateAction(
        action: String,
        snap: CompositionSnapshot,
        word: String,
        fromPos: Int,
        neighbor: String,
        reqSessionGen: Long,
        reqRev: Long,
        expectedAcctKey: String,
    ) {
        val h = nativeHandle
        if (h == 0L || sensitiveField || noPersonalizedLearning) return
        // AND21: Offload synchronous disk-writing candidateAction onto serial coreIo guarded by (sessionGen, rev, accountKey)
        XingYuCoreHolder.coreIo.execute {
            if (serviceDestroyed) return@execute
            if (XingYuCoreHolder.accountSessionKey(h) != expectedAcctKey) return@execute
            val liveSnap = runCatching { XingYuCoreHolder.parseKeyResult(XingYuNative.getSnapshotJson(h)) }.getOrNull()
            if (liveSnap == null || liveSnap.revision != reqRev || liveSnap.snapshot?.rawInput != snap.rawInput) {
                return@execute
            }
            val raw = runCatching {
                XingYuNative.candidateAction(
                    h,
                    action,
                    snap.schemaId,
                    snap.rawInput,
                    word,
                    fromPos,
                    neighbor
                )
            }.getOrNull() ?: return@execute
            val res = XingYuCoreHolder.parseKeyResult(raw)
            mainHandler.post {
                if (serviceDestroyed || nativeHandle != h || inputSessionGen != reqSessionGen || currentRevision != reqRev) {
                    return@post
                }
                if (res.snapshot != null) {
                    currentSnapshot = res.snapshot
                    if (res.revision > 0L) currentRevision = res.revision
                    renderTopArea()
                    if (candidateGridExpanded) rebuildBody()
                }
            }
        }
    }

    private fun firstGrapheme(s: String): String {
        if (s.isEmpty()) return ""
        charBreakIterator.setText(s)
        val start = charBreakIterator.first()
        val next = charBreakIterator.next()
        return if (next != BreakIterator.DONE) s.substring(start, next) else s.take(1)
    }

    private fun lastGrapheme(s: String): String {
        if (s.isEmpty()) return ""
        charBreakIterator.setText(s)
        val end = charBreakIterator.last()
        val prev = charBreakIterator.previous()
        return if (prev != BreakIterator.DONE) s.substring(prev, end) else s.takeLast(1)
    }

    private fun applyRoundedBg(v: View, fill: Int, stroke: Int, radiusDp: Float) {
        val gd = (v.background as? GradientDrawable) ?: GradientDrawable().also {
            it.shape = GradientDrawable.RECTANGLE
            v.background = it
        }
        gd.cornerRadius = dp(radiusDp).toFloat()
        gd.setColor(fill)
        gd.setStroke(if (stroke != Color.TRANSPARENT) dp(1) else 0, stroke)
    }

    private fun roundedRect(fill: Int, stroke: Int, radiusDp: Float): GradientDrawable {
        return GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = dp(radiusDp).toFloat()
            setColor(fill)
            if (stroke != Color.TRANSPARENT) {
                setStroke(dp(1), stroke)
            }
        }
    }

    private fun performHaptic(v: View) {
        v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
    }

    private fun dp(v: Int): Int = (v * cachedDensity + 0.5f).toInt()

    private fun dp(v: Float): Int = (v * cachedDensity + 0.5f).toInt()

    companion object {
        private val ACCENT_LONG_PRESS: Map<Char, List<String>> = mapOf(
            'a' to listOf("á", "à", "â", "ä", "ã", "å", "ā", "æ"),
            'A' to listOf("Á", "À", "Â", "Ä", "Ã", "Å", "Ā", "Æ"),
            'e' to listOf("é", "è", "ê", "ë", "ē", "ė", "ę"),
            'E' to listOf("É", "È", "Ê", "Ë", "Ē", "Ė", "Ę"),
            'i' to listOf("í", "ì", "î", "ï", "ī", "į"),
            'I' to listOf("Í", "Ì", "Î", "Ï", "Ī", "Į"),
            'o' to listOf("ó", "ò", "ô", "ö", "õ", "ø", "ō", "œ"),
            'O' to listOf("Ó", "Ò", "Ô", "Ö", "Õ", "Ø", "Ō", "Œ"),
            'u' to listOf("ú", "ù", "û", "ü", "ū", "ů"),
            'U' to listOf("Ú", "Ù", "Û", "Ü", "Ū", "Ů"),
            'c' to listOf("ç", "ć", "č"),
            'C' to listOf("Ç", "Ć", "Č"),
            'n' to listOf("ñ", "ń", "ň"),
            'N' to listOf("Ñ", "Ń", "Ň"),
            's' to listOf("ß", "ś", "š", "ş"),
            'S' to listOf("Ś", "Š", "Ş"),
        )
    }
}
