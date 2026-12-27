package com.xingyuime.android

import android.app.AlertDialog
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.inputmethodservice.InputMethodService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import android.widget.GridLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.core.content.ContextCompat
import androidx.core.graphics.ColorUtils
import org.json.JSONObject
import java.text.BreakIterator
import java.util.concurrent.Executors

/**
 * Commercial-grade native Android InputMethodService for XingYu IME (中·英·日三语专业键盘).
 * - Uses system default font (Typeface.DEFAULT) with live 13-skin theme sync from Rust FFI
 * - Zero telemetry, 100% offline-first; AI mixed input triggers only on explicit user tap
 * - Full Quanpin + 8 Shuangpin schemes + Full Japanese + Taiwan Traditional + Accented Letters
 * - Sogou-parity candidate long-press pin/reorder/delete & `[` `]` select-char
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
    private var aiEnabledInSettings: Boolean = false
    private var inputModeLabel: String = "全拼"
    private var candidateGridExpanded: Boolean = false
    private var inlineAccentTarget: Char? = null
    private var numbersAsciiSubPage: Boolean = false
    private var inputSessionGen: Long = 0L
    private var activeCandidateDialog: AlertDialog? = null

    private val mainHandler = Handler(Looper.getMainLooper())
    private val ioExecutor = Executors.newSingleThreadExecutor()

    private lateinit var rootContainer: LinearLayout
    private lateinit var topHeaderBar: LinearLayout
    private lateinit var toolbarRow: LinearLayout
    private lateinit var composingContainer: LinearLayout
    private lateinit var preeditTextView: TextView
    private lateinit var aiTriggerBtn: TextView
    private lateinit var selectFirstBtn: TextView
    private lateinit var selectLastBtn: TextView
    private lateinit var expandGridBtn: TextView
    private lateinit var candidateStrip: LinearLayout
    private lateinit var accentPopupStrip: LinearLayout
    private lateinit var keyboardBodySlot: FrameLayout
    private lateinit var modeBadgeBtn: TextView
    private lateinit var twBadgeBtn: TextView
    private lateinit var jaBadgeBtn: TextView

    private var backspaceRepeating = false
    private val backspaceRepeater = object : Runnable {
        override fun run() {
            if (!backspaceRepeating) return
            performBackspace()
            mainHandler.postDelayed(this, 65L)
        }
    }

    private val aiPoller = object : Runnable {
        override fun run() {
            if (nativeHandle == 0L) return
            val res = XingYuCoreHolder.parseKeyResult(XingYuNative.getSnapshotJson(nativeHandle))
            val snap = res.snapshot
            // A22: Never roll back UI with an older revision
            if (snap != null && (res.revision == 0L || res.revision >= currentRevision)) {
                currentSnapshot = snap
                if (res.revision > 0L) currentRevision = res.revision
                renderTopArea()
                if (candidateGridExpanded) {
                    rebuildBody()
                }
                if (snap.aiLoading) {
                    mainHandler.postDelayed(this, 180L)
                }
            }
        }
    }

    private val settingsReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            reloadThemeAndSettings()
        }
    }

    override fun onCreate() {
        super.onCreate()
        nativeHandle = XingYuCoreHolder.ensureOpen(this)
        val filter = IntentFilter(XingYuCoreHolder.ACTION_SETTINGS_UPDATED)
        ContextCompat.registerReceiver(this, settingsReceiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        loadRuntimeConfig()
    }

    override fun onFinishInput() {
        // MEM03: Persist buffered user frequency updates on input session teardown too
        if (nativeHandle != 0L) {
            runCatching { XingYuNative.flushUserFreq(nativeHandle) }
        }
        super.onFinishInput()
    }

    override fun onDestroy() {
        if (nativeHandle != 0L) {
            runCatching { XingYuNative.flushUserFreq(nativeHandle) }
        }
        backspaceRepeating = false
        activeCandidateDialog?.dismiss()
        activeCandidateDialog = null
        mainHandler.removeCallbacksAndMessages(null)
        runCatching { unregisterReceiver(settingsReceiver) }
        ioExecutor.shutdownNow()
        super.onDestroy()
    }

    override fun onCreateInputView(): View {
        loadRuntimeConfig()
        rootContainer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
            setPadding(dp(4), dp(4), dp(4), dp(8))
        }

        // 1. Top Header (Idle Toolbar <-> Composing Preedit + Candidates)
        topHeaderBar = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            )
        }

        toolbarRow = buildIdleToolbar()
        composingContainer = buildComposingBar()
        accentPopupStrip = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            setPadding(dp(6), dp(4), dp(6), dp(4))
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
        activeCandidateDialog?.dismiss()
        activeCandidateDialog = null
        reloadThemeAndSettings()
        sensitiveField = isPasswordInput(info)
        val noPersonalizedLearning = sensitiveField ||
            (((info?.imeOptions ?: 0) and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING) != 0)
        candidateGridExpanded = false
        inlineAccentTarget = null
        numbersAsciiSubPage = false
        panelMode = if (isNumericOnlyInput(info)) PanelMode.NUMBERS else PanelMode.LETTERS

        if (nativeHandle != 0L) {
            XingYuNative.setEphemeralMode(nativeHandle, noPersonalizedLearning)
            val pkg = info?.packageName ?: ""
            val res = XingYuCoreHolder.parseKeyResult(XingYuNative.focusApp(nativeHandle, pkg))
            if (sensitiveField) {
                XingYuNative.clearComposition(nativeHandle)
            }
            currentSnapshot = res.snapshot
            currentRevision = res.revision
        }
        renderTopArea()
        rebuildBody()
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        inputSessionGen += 1L
        backspaceRepeating = false
        activeCandidateDialog?.dismiss()
        activeCandidateDialog = null
        mainHandler.removeCallbacks(backspaceRepeater)
        mainHandler.removeCallbacks(aiPoller)
        if (nativeHandle != 0L) {
            XingYuNative.clearComposition(nativeHandle)
            // MEM03: Flush any buffered learned word frequencies to disk before process backgrounding
            XingYuNative.flushUserFreq(nativeHandle)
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
        skin = XingYuCoreHolder.parseResolvedSkin(XingYuNative.getResolvedSkinJson(nativeHandle))
        val settingsObj = runCatching { JSONObject(XingYuNative.getSettingsJson(nativeHandle)) }.getOrNull()
        val aiObj = settingsObj?.optJSONObject("ai")
        aiEnabledInSettings = (aiObj?.optBoolean("enabled", false) == true) &&
            !aiObj.optString("endpoint_url").isNullOrBlank()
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

    private fun reloadThemeAndSettings() {
        if (nativeHandle != 0L) {
            XingYuNative.reloadSettings(nativeHandle)
        }
        loadRuntimeConfig()
        if (::rootContainer.isInitialized) {
            applySkinToContainers()
            refreshSnapshotFromNative()
            rebuildBody()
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
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(42)
            )
            setPadding(dp(4), dp(2), dp(4), dp(2))
        }

        modeBadgeBtn = makeToolbarPill("中") { toggleModeCmd(0) }
        twBadgeBtn = makeToolbarPill("繁") { toggleModeCmd(1) }
        jaBadgeBtn = makeToolbarPill("あ") { toggleModeCmd(2) }
        val accentBtn = makeToolbarPill("é") { toggleModeCmd(4) }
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
            val i = Intent(this, MainActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            startActivity(i)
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
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            )
        }

        // Preedit + [ ] select-char + ✨AI + Expand Grid
        val preRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(8), dp(4), dp(6), dp(2))
        }
        preeditTextView = TextView(this).apply {
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            maxLines = 1
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        selectFirstBtn = makeMiniActionChip("首字") { commitPartialBracket('[') }
        selectLastBtn = makeMiniActionChip("尾字") { commitPartialBracket(']') }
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

        val scroll = HorizontalScrollView(this).apply {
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
        scroll.addView(candidateStrip)
        box.addView(scroll)
        return box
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
        val res = XingYuCoreHolder.parseKeyResult(XingYuNative.getSnapshotJson(nativeHandle))
        currentSnapshot = res.snapshot
        currentRevision = res.revision
        renderTopArea()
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
            toolbarRow.visibility = View.VISIBLE
            composingContainer.visibility = View.GONE
            styleToolbarBadges(snap)
            return
        }

        toolbarRow.visibility = View.GONE
        composingContainer.visibility = View.VISIBLE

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
        preeditTextView.text = preText
        preeditTextView.setTextColor(skin.preeditText)

        styleMiniChip(selectFirstBtn, false)
        styleMiniChip(selectLastBtn, false)
        aiTriggerBtn.visibility = if (aiEnabledInSettings && !sensitiveField) View.VISIBLE else View.GONE
        aiTriggerBtn.text = if (snap.aiLoading) "✨..." else "✨AI"
        styleMiniChip(aiTriggerBtn, snap.aiLoading)
        expandGridBtn.text = if (candidateGridExpanded) "▴" else "▾"
        styleMiniChip(expandGridBtn, candidateGridExpanded)

        candidateStrip.removeAllViews()
        val renderedRev = currentRevision
        snap.candidates.forEachIndexed { idx, cand ->
            val isHi = idx == snap.highlightedIndex
            val tv = TextView(this).apply {
                typeface = Typeface.DEFAULT
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
                text = buildString {
                    append(cand.text)
                    if (cand.isPinned) append("•")
                    if (cand.comment.isNotBlank()) {
                        append(" ")
                        append(cand.comment)
                    }
                }
                setTextColor(if (isHi) skin.hiliteText else skin.textColor)
                setPadding(dp(11), dp(4), dp(11), dp(4))
                background = roundedRect(
                    fill = if (isHi) skin.hiliteBg else Color.TRANSPARENT,
                    stroke = if (isHi) skin.hiliteBorder else Color.TRANSPARENT,
                    radiusDp = 8f
                )
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT
                ).apply {
                    marginEnd = dp(4)
                }
                setOnClickListener {
                    performHaptic(it)
                    commitCandidateAt(idx, renderedRev)
                }
                setOnLongClickListener {
                    performHaptic(it)
                    showCandidateActionMenu(snap, idx, cand)
                    true
                }
            }
            candidateStrip.addView(tv)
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
            tv.background = roundedRect(
                fill = if (active) skin.hiliteBg else Color.TRANSPARENT,
                stroke = if (active) skin.hiliteBorder else Color.TRANSPARENT,
                radiusDp = 8f
            )
        }
    }

    private fun styleMiniChip(tv: TextView, highlighted: Boolean) {
        tv.setTextColor(if (highlighted) skin.hiliteText else skin.labelColor)
        tv.background = roundedRect(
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
        keyboardBodySlot.removeAllViews()
        val view = when {
            candidateGridExpanded && currentSnapshot?.isComposing == true -> buildExpandedCandidateGrid()
            panelMode == PanelMode.LETTERS -> buildLettersKeyboard()
            panelMode == PanelMode.NUMBERS -> buildNumbersKeyboard()
            panelMode == PanelMode.SYMBOLS -> buildSymbolsPanel()
            panelMode == PanelMode.EMOJI -> buildEmojiPanel()
            else -> buildLettersKeyboard()
        }
        keyboardBodySlot.addView(view)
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
            addView(makeKeyButton(shiftLabel, 1.45f, isSpecial = true, isPrimary = shiftState > 0) {
                val now = System.currentTimeMillis()
                val snap = currentSnapshot
                if (!sensitiveField && snap != null && !snap.isComposing && snap.isAsciiMode) {
                    shiftState = when {
                        shiftState == 1 && (now - lastShiftTapMs) < 350L -> 2
                        shiftState > 0 -> 0
                        else -> 1
                    }
                } else {
                    shiftState = if (shiftState == 0) 1 else 0
                }
                lastShiftTapMs = now
                rebuildBody()
            })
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
            addView(makeKeyButton(if (isEn) "中" else "英", 1.05f, isSpecial = true) {
                if (!sensitiveField) handleShiftLanguageToggle()
            })
            addView(makeKeyButton(commaKey, 0.85f) {
                handlePunctKey(',')
            })
            addView(makeKeyButton(spaceLabel, 3.3f) {
                handleSpaceKey()
            })
            addView(makeKeyButton(punctKey, 0.85f) {
                handlePunctKey('.')
            })
            addView(makeKeyButton("🌐", 0.9f, isSpecial = true) {
                switchInputMethodCompat()
            })
            addView(makeKeyButton(resolveEnterLabel(), 1.55f, isPrimary = true) {
                handleEnterKey()
            })
        })
        return box
    }

    private fun buildNumbersKeyboard(): View {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val isEn = sensitiveField || (currentSnapshot?.isAsciiMode == true)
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
            addView(makeKeyButton("空格", 2.0f) { commitDirectText(" ") })
            addView(makeBackspaceButton(1.25f))
            addView(makeKeyButton(resolveEnterLabel(), 1.45f, isPrimary = true) { handleEnterKey() })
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
        return LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(48)
            ).apply {
                topMargin = dp(4)
            }
        }
    }

    private fun makeLetterKey(letter: String, upper: Boolean): TextView {
        val ch = letter[0]
        val display = if (upper) letter.uppercase() else letter
        return makeKeyButton(display, 1f) {
            handleLetterTap(display[0])
        }.apply {
            if (ACCENT_LONG_PRESS.containsKey(ch)) {
                setOnLongClickListener {
                    performHaptic(it)
                    inlineAccentTarget = if (upper) ch.uppercaseChar() else ch
                    renderInlineAccentStrip()
                    true
                }
            }
        }
    }

    private fun makeKeyButton(
        label: String,
        weight: Float,
        isSpecial: Boolean = false,
        isPrimary: Boolean = false,
        onClick: () -> Unit,
    ): TextView {
        val keyBg = when {
            isPrimary -> skin.accentColor
            isSpecial && skin.isDark -> ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.14f)
            isSpecial -> ColorUtils.blendARGB(skin.panelBg, Color.parseColor("#94A3B8"), 0.24f)
            skin.isDark -> ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.22f)
            else -> Color.WHITE
        }
        val keyFg = when {
            isPrimary -> Color.WHITE
            else -> skin.textColor
        }
        val keyStroke = if (isPrimary) Color.TRANSPARENT else ColorUtils.setAlphaComponent(skin.panelBorder, 150)

        return TextView(this).apply {
            text = label
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (label.length > 3) 12.5f else 17.5f)
            setTextColor(keyFg)
            gravity = Gravity.CENTER
            background = roundedRect(keyBg, keyStroke, 7f)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, weight).apply {
                setMargins(dp(2.5f), dp(1), dp(2.5f), dp(1))
            }
            setOnClickListener {
                performHaptic(it)
                onClick()
            }
        }
    }

    private fun makeBackspaceButton(weight: Float): TextView {
        return makeKeyButton("⌫", weight, isSpecial = true) {}.apply {
            setOnTouchListener { v, event ->
                when (event.action) {
                    MotionEvent.ACTION_DOWN -> {
                        performHaptic(v)
                        performBackspace()
                        backspaceRepeating = true
                        mainHandler.removeCallbacks(backspaceRepeater)
                        mainHandler.postDelayed(backspaceRepeater, 380L)
                        true
                    }
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                        backspaceRepeating = false
                        mainHandler.removeCallbacks(backspaceRepeater)
                        true
                    }
                    else -> false
                }
            }
        }
    }

    private fun handleLetterTap(ch: Char) {
        inlineAccentTarget = null
        if (nativeHandle == 0L || sensitiveField || currentSnapshot?.isAsciiMode == true) {
            currentInputConnection?.commitText(ch.toString(), 1)
            if (shiftState == 1) {
                shiftState = 0
                rebuildBody()
            }
            return
        }
        val mask = if (ch.isUpperCase()) 1 else 0
        // AND01: Safe direct fallback when native engine leaves printable ASCII unhandled (e.g. Shift+A idle or 64-byte cap)
        sendNativeKey(ch.code, mask, fallbackText = ch.toString())
        if (shiftState == 1) {
            shiftState = 0
            rebuildBody()
        }
    }

    private fun handlePunctKey(asciiPunct: Char) {
        if (nativeHandle == 0L || sensitiveField || currentSnapshot?.isAsciiMode == true) {
            currentInputConnection?.commitText(asciiPunct.toString(), 1)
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

    private fun handleSpaceKey() {
        val snap = currentSnapshot
        if (!sensitiveField && snap?.isComposing == true) {
            // A21: Commit the exact highlighted candidate rendered on screen at currentRevision (never an unseen AI result)
            if (snap.candidates.isNotEmpty()) {
                val hi = snap.highlightedIndex.coerceIn(0, snap.candidates.size - 1)
                commitCandidateAt(hi, currentRevision)
            } else {
                sendNativeKey(0x20, 0, fallbackText = " ")
            }
        } else {
            currentInputConnection?.commitText(" ", 1)
        }
    }

    private fun handleEnterKey() {
        if (!sensitiveField && currentSnapshot?.isComposing == true) {
            sendNativeKey(0xFF0D, 0)
            return
        }
        val ic = currentInputConnection ?: return
        val imeOpts = currentInputEditorInfo?.imeOptions ?: 0
        val noEnterAction = (imeOpts and EditorInfo.IME_FLAG_NO_ENTER_ACTION) != 0
        val action = imeOpts and EditorInfo.IME_MASK_ACTION
        if (!noEnterAction && action != EditorInfo.IME_ACTION_NONE && action != EditorInfo.IME_ACTION_UNSPECIFIED) {
            ic.performEditorAction(action)
        } else {
            ic.commitText("\n", 1)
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

    private fun performBackspace() {
        if (!sensitiveField && currentSnapshot?.isComposing == true) {
            sendNativeKey(0xFF08, 0)
            return
        }
        val ic = currentInputConnection ?: return
        // A26: Never query text around cursor on password/sensitive fields; send KEYCODE_DEL so editor handles selection & surrogates safely
        if (sensitiveField) {
            ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DEL))
            ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DEL))
            return
        }
        val selected = ic.getSelectedText(0)
        if (!selected.isNullOrEmpty()) {
            ic.commitText("", 1)
            return
        }
        // Grapheme-safe delete so flags (🇹🇼) and multi-codepoint emoji never leave broken surrogates (P0-08)
        val before = ic.getTextBeforeCursor(16, 0)?.toString()
        if (before.isNullOrEmpty()) {
            ic.deleteSurroundingText(1, 0)
            return
        }
        val bi = BreakIterator.getCharacterInstance()
        bi.setText(before)
        val end = bi.last()
        val prev = bi.previous()
        val delUnits = if (prev != BreakIterator.DONE && end > prev) end - prev else 1
        ic.deleteSurroundingText(delUnits, 0)
    }

    private fun sendNativeKey(keycode: Int, mask: Int, fallbackText: String? = null) {
        if (nativeHandle == 0L) return
        val res = XingYuCoreHolder.parseKeyResult(
            XingYuNative.processKey(nativeHandle, keycode, mask, sensitiveField)
        )
        applyKeyResult(res)
        if (!res.handled && res.commit.isNullOrEmpty() && !fallbackText.isNullOrEmpty()) {
            // AND01: Always settle active preedit BEFORE committing an unhandled fallback char so order never inverts!
            if (!sensitiveField && currentSnapshot?.isComposing == true) {
                if (!flushComposingBeforeDirect()) return
            }
            currentInputConnection?.commitText(fallbackText, 1)
        }
    }

    private fun commitCandidateAt(index: Int, expectedRev: Long = currentRevision) {
        if (nativeHandle == 0L) return
        val res = XingYuCoreHolder.parseKeyResult(
            XingYuNative.selectCandidate(nativeHandle, index, expectedRev)
        )
        applyKeyResult(res)
    }

    private fun commitPartialBracket(bracket: Char) {
        if (nativeHandle == 0L || sensitiveField) return
        // A21: Extract first/last grapheme from the exact rendered highlighted candidate on screen!
        val snap = currentSnapshot ?: return
        if (!snap.isComposing || snap.candidates.isEmpty()) return
        val hi = snap.highlightedIndex.coerceIn(0, snap.candidates.size - 1)
        val text = snap.candidates[hi].text
        val picked = if (bracket == '[') firstGrapheme(text) else lastGrapheme(text)
        if (picked.isNotEmpty()) {
            XingYuNative.clearComposition(nativeHandle)
            currentInputConnection?.commitText(picked, 1)
            refreshSnapshotFromNative()
        }
    }

    private fun handleShiftLanguageToggle() {
        if (nativeHandle == 0L) return
        val res = XingYuCoreHolder.parseKeyResult(XingYuNative.shiftTap(nativeHandle))
        applyKeyResult(res)
        rebuildBody()
    }

    private fun toggleModeCmd(cmd: Int) {
        if (nativeHandle == 0L) return
        val res = XingYuCoreHolder.parseKeyResult(XingYuNative.toggleMode(nativeHandle, cmd))
        applyKeyResult(res)
        rebuildBody()
    }

    private fun triggerAiMixedInput() {
        val snap = currentSnapshot ?: return
        if (nativeHandle == 0L || sensitiveField || !aiEnabledInSettings || !snap.isComposing) return
        // A22: Native triggerAi is already non-blocking (spawns async Tokio task and returns immediately).
        // Calling it synchronously on tap guarantees zero cross-field raw_code race!
        val raw = XingYuNative.triggerAi(nativeHandle, "")
        val res = XingYuCoreHolder.parseKeyResult(raw)
        if (res.snapshot != null && (res.revision == 0L || res.revision >= currentRevision)) {
            currentSnapshot = res.snapshot
            if (res.revision > 0L) currentRevision = res.revision
            renderTopArea()
            if (candidateGridExpanded) rebuildBody()
        }
        mainHandler.removeCallbacks(aiPoller)
        mainHandler.postDelayed(aiPoller, 180L)
    }

    private fun flushComposingBeforeDirect(): Boolean {
        // AND04: Loop strictly while rawInput shrinks (no artificial 8-segment cap); if no progress is made,
        // keep composition intact and return false so trailing digits/symbols never jump ahead of preedit!
        while (!sensitiveField && currentSnapshot?.isComposing == true) {
            val snap = currentSnapshot ?: break
            val prevRaw = snap.rawInput
            if (snap.candidates.isNotEmpty()) {
                val hi = snap.highlightedIndex.coerceIn(0, snap.candidates.size - 1)
                commitCandidateAt(hi, currentRevision)
            } else {
                sendNativeKey(0xFF0D, 0)
            }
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
        currentInputConnection?.commitText(text, 1)
    }

    private fun applyKeyResult(res: KeyResult) {
        if (!res.commit.isNullOrEmpty()) {
            currentInputConnection?.commitText(res.commit, 1)
        }
        if (res.snapshot != null) {
            val prevComposing = currentSnapshot?.isComposing == true
            val prevMode = currentSnapshot?.modeBadge
            currentSnapshot = res.snapshot
            if (res.revision > 0L) currentRevision = res.revision
            renderTopArea()
            // A23: Always refresh expanded candidate grid whenever snapshot updates (e.g. partial prefix commit)
            if (candidateGridExpanded || prevComposing != res.snapshot.isComposing || prevMode != res.snapshot.modeBadge) {
                rebuildBody()
            }
        }
    }

    private fun showCandidateActionMenu(snap: CompositionSnapshot, idx: Int, cand: CandidateItem) {
        val options = arrayOf(
            "📌 固定到首位（云同步）",
            "◀ 前移一位",
            "▶ 后移一位",
            "🗑 删词隐藏（云同步）",
            "「首字」以词定字上屏",
            "「尾字」以词定字上屏",
            "↺ 还原该编码默认排序",
        )
        // AND03: Use exact core-returned global native rank and cross-page neighbors so end-of-page moves always work!
        val fallbackPos = (snap.pageNo.coerceAtLeast(0) * snap.pageSize.coerceAtLeast(1)) + idx + 1
        val coreRank = snap.candidateNativeRanks.getOrNull(idx)?.takeIf { it > 0 } ?: fallbackPos
        val neighborPrev = snap.candidatePrevWords.getOrNull(idx) ?: snap.candidates.getOrNull(idx - 1)?.text ?: ""
        val neighborNext = snap.candidateNextWords.getOrNull(idx) ?: snap.candidates.getOrNull(idx + 1)?.text ?: ""

        val dialog = AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
            .setTitle("管理候选「${cand.text}」")
            .setItems(options) { _, which ->
                when (which) {
                    0 -> runCandidateAction("pin", snap, cand.text, coreRank, "")
                    1 -> runCandidateAction("up", snap, cand.text, coreRank, neighborPrev)
                    2 -> runCandidateAction("down", snap, cand.text, coreRank, neighborNext)
                    3 -> runCandidateAction("delete", snap, cand.text, coreRank, "")
                    4 -> {
                        val first = firstGrapheme(cand.text)
                        if (first.isNotEmpty()) {
                            XingYuNative.clearComposition(nativeHandle)
                            currentInputConnection?.commitText(first, 1)
                            refreshSnapshotFromNative()
                        }
                    }
                    5 -> {
                        val last = lastGrapheme(cand.text)
                        if (last.isNotEmpty()) {
                            XingYuNative.clearComposition(nativeHandle)
                            currentInputConnection?.commitText(last, 1)
                            refreshSnapshotFromNative()
                        }
                    }
                    6 -> runCandidateAction("reset", snap, cand.text, coreRank, "")
                }
            }
            .create()
        activeCandidateDialog?.dismiss()
        activeCandidateDialog = null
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
            dialog.show()
        }
    }

    private fun runCandidateAction(
        action: String,
        snap: CompositionSnapshot,
        word: String,
        fromPos: Int,
        neighbor: String,
    ) {
        if (nativeHandle == 0L) return
        val raw = XingYuNative.candidateAction(
            nativeHandle,
            action,
            snap.schemaId,
            snap.rawInput,
            word,
            fromPos,
            neighbor
        )
        val res = XingYuCoreHolder.parseKeyResult(raw)
        if (res.snapshot != null) {
            currentSnapshot = res.snapshot
            currentRevision = res.revision
            renderTopArea()
            if (candidateGridExpanded) rebuildBody()
        }
    }

    private fun firstGrapheme(s: String): String {
        if (s.isEmpty()) return ""
        val bi = BreakIterator.getCharacterInstance()
        bi.setText(s)
        val start = bi.first()
        val next = bi.next()
        return if (next != BreakIterator.DONE) s.substring(start, next) else s.take(1)
    }

    private fun lastGrapheme(s: String): String {
        if (s.isEmpty()) return ""
        val bi = BreakIterator.getCharacterInstance()
        bi.setText(s)
        val end = bi.last()
        val prev = bi.previous()
        return if (prev != BreakIterator.DONE) s.substring(prev, end) else s.takeLast(1)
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

    private fun dp(v: Int): Int = TypedValue.applyDimension(
        TypedValue.COMPLEX_UNIT_DIP, v.toFloat(), resources.displayMetrics
    ).toInt()

    private fun dp(v: Float): Int = TypedValue.applyDimension(
        TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics
    ).toInt()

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
