package com.xingyuime.android

import android.Manifest
import android.app.AlertDialog
import android.content.BroadcastReceiver
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.Icon
import android.inputmethodservice.InputMethodService
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.InputType
import android.text.TextUtils
import android.util.Size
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
import android.view.inputmethod.InlineSuggestion
import android.view.inputmethod.InlineSuggestionsRequest
import android.view.inputmethod.InlineSuggestionsResponse
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import android.widget.GridLayout
import android.widget.HorizontalScrollView
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import android.widget.inline.InlinePresentationSpec
import androidx.annotation.RequiresApi
import androidx.autofill.inline.UiVersions
import androidx.autofill.inline.common.ImageViewStyle
import androidx.autofill.inline.common.TextViewStyle
import androidx.autofill.inline.common.ViewStyle
import androidx.autofill.inline.v1.InlineSuggestionUi
import androidx.core.content.ContextCompat
import androidx.core.graphics.ColorUtils
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import org.json.JSONObject

/**
 * Commercial-grade native Android InputMethodService for XingYu IME (中·英·日三语专业键盘).
 * - Uses system default font (Typeface.DEFAULT) with live 13-skin theme sync from Rust FFI
 * - Zero telemetry, 100% offline-first; AI mixed input triggers only on explicit user tap
 * - Full Quanpin + 8 Shuangpin schemes + Full Japanese + Taiwan Traditional + Accented Letters
 * - Candidate long-press pin/reorder/delete & `[` `]` select-char
 */
class XingYuImeService : InputMethodService() {

    private enum class PanelMode { LETTERS, NUMBERS, SYMBOLS, EMOJI, CLIPBOARD }

    private var nativeHandle: Long = 0L
    private var skin: ResolvedSkin = XingYuCoreHolder.parseResolvedSkin("{}")
    private var currentSnapshot: CompositionSnapshot? = null
    private var currentRevision: Long = 0L
    private var panelMode: PanelMode = PanelMode.LETTERS
    private var shiftState: Int = 0 // 0=lower, 1=single-upper, 2=caps-lock
    private var shiftIsAuto: Boolean = false
    private var lastShiftTapMs: Long = 0L
    private var sensitiveField: Boolean = false
    private var noPersonalizedLearning: Boolean = false
    private var lastSensitiveField: Boolean = false
    private var lastNoPersonalizedLearning: Boolean = false
    private var aiEnabledInSettings: Boolean = false
    private var shiftCommitAscii: Boolean = true
    private var showCommentBadges: Boolean = false
    private var symbolPairCompletion: Boolean = false
    private var hwShiftDownAlone: Boolean = false
    private var hwShiftDownKeyCode: Int = 0
    private var hwShiftDownTimeMs: Long = 0L
    private var activeAccountKey: String? = null
    private var inputModeLabel: String = "全拼"
    private var mobileLayout: String = "qwerty" // "qwerty" | "t9"
    private var keyboardHeightMode: String = "normal" // "compact" | "normal" | "tall"
    private var oneHandedMode: String = "off" // "off" | "left" | "right"
    private var hapticFeedbackEnabled: Boolean = false
    private var adaptiveTouchHitboxEnabled: Boolean = true
    private var nextKeyWeights: FloatArray = FloatArray(26) { 0.5f }
    private var keyPopupPreviewEnabled: Boolean = true
    private var autoCapitalizeEnabled: Boolean = true
    private var doubleSpacePeriodEnabled: Boolean = true
    private var nextWordPredictionEnabled: Boolean = true
    private var lastEnSpaceMs: Long = 0L
    private var lastEnSpacePos: Int = -1
    private var lastEnSpaceContext: String? = null
    private var lastKnownSelStart: Int = -1
    private var lastKnownSelEnd: Int = -1
    private var expectedSelfSpaceSel: Int = -1
    private val expectedSelfCommitSels: ArrayDeque<Int> = ArrayDeque(4)
    private var activeInlineComposing: String = ""
    private var activeInlineComposingStart: Int = -1
    private var hasPartialCommitInSession: Boolean = false
    private var inlineComposingRejected: Boolean = false
    private var hostComposingUnfinished: Boolean = false
    private var suppressComposingSelectionUntilMs: Long = 0L
    private var quickMenuOpen: Boolean = false
    private var expandedFilterTab: Int = 0 // 0: 词频, 1: 词组, 2: 单字
    private var settingsToggleKeyBtn: TextView? = null
    private var schemeCycleBadgeBtn: TextView? = null
    private var nameBadgeBtn: TextView? = null
    private var radicalBadgeBtn: TextView? = null
    private var punctBadgeBtn: TextView? = null
    private var fullShapeBadgeBtn: TextView? = null
    private var mobileLayoutGen: Long = 0L
    private var oneHandedGen: Long = 0L
    private var diskReloadGen: Long = 0L
    private var backspaceRepeatTicks: Int = 0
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
    private val letterKeyViews: ArrayList<Pair<Char, TextView>> = ArrayList(26)
    private var shiftKeyBtn: TextView? = null
    private var emojiKeyBtn: TextView? = null
    private var commaKeyBtn: TextView? = null
    private var spaceKeyBtn: TextView? = null
    private var punctKeyBtn: TextView? = null
    private var enterKeyBtn: TextView? = null
    private var t9SidebarList: LinearLayout? = null
    private var t9Key1Btn: TextView? = null
    private var t9ClearBtn: TextView? = null
    private var t9EnterBtn: TextView? = null
    private var layoutTogglePill: TextView? = null
    private var oneHandTogglePill: TextView? = null
    private val keyHintPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.RIGHT
        typeface = Typeface.DEFAULT
    }

    private inner class KeyCapView(
        context: Context,
        var cornerHint: String = "",
        var bottomRightBadge: String = "",
    ) : TextView(context) {
        var centerIcon: Drawable? = null
        var centerIconSizeDp: Float = 21f

        override fun onDraw(canvas: Canvas) {
            super.onDraw(canvas)
            centerIcon?.let { d ->
                if (width > 0 && height > 0) {
                    val sz = dp(centerIconSizeDp)
                        .coerceAtMost(minOf(width, height) - dp(6))
                        .coerceAtLeast(dp(14))
                    val l = (width - sz) / 2
                    val t = (height - sz) / 2
                    d.setBounds(l, t, l + sz, t + sz)
                    d.draw(canvas)
                }
            }
            if (cornerHint.isNotEmpty() && width > 0 && height > 0) {
                keyHintPaint.textSize = dp(9f).toFloat()
                keyHintPaint.color = ColorUtils.setAlphaComponent(skin.labelColor, 175)
                canvas.drawText(cornerHint, width - dp(4f).toFloat(), dp(10.5f).toFloat(), keyHintPaint)
            }
            if (bottomRightBadge.isNotEmpty() && width > 0 && height > 0) {
                keyHintPaint.textSize = dp(10f).toFloat()
                // F15: Use textColor at 0.75 alpha so muted spacebar scheme badge still satisfies WCAG contrast on all 13 skins
                keyHintPaint.color = ColorUtils.setAlphaComponent(skin.textColor, 192)
                canvas.drawText(bottomRightBadge, width - dp(6f).toFloat(), height - dp(4.5f).toFloat(), keyHintPaint)
            }
        }
    }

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

    private lateinit var outerRoot: FrameLayout
    private lateinit var keyPopupBubble: TextView
    private var keyPopupGen: Long = 0L
    private var keyPopupHideRunnable: Runnable? = null
    private lateinit var rootContainer: LinearLayout
    private lateinit var topHeaderBar: FrameLayout
    private lateinit var toolbarScroll: HorizontalScrollView
    private lateinit var toolbarRow: LinearLayout
    private lateinit var predictionBar: LinearLayout
    private lateinit var predictionStrip: LinearLayout
    private var predictionHairline: View? = null
    private var predictionHideBtn: TextView? = null
    // Android 11+ (API 30+) Official Inline Autofill strip (Bitwarden / password managers / system SMS OTP — zero READ_SMS permission!)
    private var inlineAutofillBar: LinearLayout? = null
    private var inlineAutofillScroll: HorizontalScrollView? = null
    private var inlineAutofillStrip: LinearLayout? = null
    private var inlineAutofillPinnedSlot: LinearLayout? = null
    private var inlineAutofillHairline: View? = null
    private var inlineAutofillHideBtn: TextView? = null
    private var inlineAutofillGen: Long = 0L
    private var hasActiveInlineSuggestions: Boolean = false
    private var lastAutofillFieldKey: String? = null
    private var inflatedInlineAutofillSlots: MutableList<Pair<Boolean, View>?> = ArrayList()
    // Single integrated bottom navigation chin bar (lives INSIDE Android's single 44dp system nav bar row,
    // centered cleanly between SystemUI's bottom-left ⌄ and bottom-right ⌨ — packed with live status & quick tools!)
    private var bottomChinBar: LinearLayout? = null
    private var bottomLangModeBtn: TextView? = null
    private var bottomTwModeBtn: TextView? = null
    private var bottomJaModeBtn: TextView? = null
    private var bottomClipboardBtn: ImageView? = null
    private var bottomVoiceMicBtn: ImageView? = null
    // Pure in-memory Gboard-style clipboard state (never written to disk, never synced, never learned!)
    private data class LiveClipSnapshot(
        val text: String,
        val isSensitive: Boolean,
        val key: String,
    )
    private data class ActiveFreshClip(
        val previewText: String?,
        val isSensitive: Boolean,
        val key: String,
    )
    private val clipboardHistory: ArrayDeque<String> = ArrayDeque(16)
    private var freshClipPreview: String? = null
    private var freshClipHasLiveSensitive: Boolean = false
    private var freshClipSensitive: Boolean = false
    private var freshClipKey: String? = null
    private var freshClipRawHash: String? = null
    private var freshClipTimeMs: Long = 0L
    private var freshClipDismissed: Boolean = false
    private var lastObservedPrimaryClipKey: String? = null
    private var lastObservedPrimarySensitive: Boolean = false
    private var lastIngestedHistoryKey: String? = null
    private var clipboardManagerRef: ClipboardManager? = null
    private val primaryClipListener = ClipboardManager.OnPrimaryClipChangedListener {
        mainHandler.post {
            if (!serviceDestroyed) {
                captureSystemClipboard(markFresh = true)
                renderTopArea()
                if (panelMode == PanelMode.CLIPBOARD && currentBodyKind == PanelMode.CLIPBOARD.name) {
                    rebuildBody()
                }
            }
        }
    }
    // Embedded native voice dictation UI (replaces top bar & keyboard body seamlessly in-place)
    private var voiceOverlayBar: LinearLayout? = null
    private var voiceSegContainer: LinearLayout? = null
    private var voiceBaseSegBtn: TextView? = null
    private var voiceAiSegBtn: TextView? = null
    private var voiceVariantBtn: TextView? = null
    private var voiceCancelTopBtn: ImageView? = null
    private var voiceWaveView: VoiceWaveView? = null
    private var voiceLiveDot: View? = null
    private var voiceSpinner: ProgressBar? = null
    private var voiceStatusLabel: TextView? = null
    private var voiceSubLabel: TextView? = null
    private var voiceCommitBtn: TextView? = null
    private var lastKeyboardTotalHeightPx: Int = 0
    private var voiceBaseEnabled: Boolean = false
    private var voiceAiMixedEnabled: Boolean = false
    private var voiceMandarinVariant: String = "auto"
    private var voiceLastSettingsGen: Long = -1L
    private var voiceVariantSyncedOnce: Boolean = false
    private var voicePreferredTrack: String = "base"
    private var voiceAiModelId: String = "ai_custom_api"
    private var voiceCustomApiUrl: String = ""
    // N04: Target snapshot bound strictly at recording start (never mutated mid-recording!)
    private var voiceBoundAiModelId: String = "ai_custom_api"
    private var voiceBoundCustomApiUrl: String = ""
    private var voiceActiveTrack: String = "base"
    @Volatile private var voiceOverlayActive: Boolean = false
    @Volatile private var voiceTranscribing: Boolean = false
    @Volatile private var voiceSessionGen: Long = 0L
    private val voiceExecutor = java.util.concurrent.Executors.newSingleThreadExecutor()

    /** Crisp monochrome vector linear Microphone icon (matching Fig 2 Option B bottom-right corner). */
    private class MicIconDrawable(
        private val strokeColor: Int,
        private val accentDotColor: Int? = null,
    ) : Drawable() {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
            color = strokeColor
        }
        private val dotPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = accentDotColor ?: Color.TRANSPARENT
        }

        override fun draw(canvas: Canvas) {
            val b = bounds
            val w = b.width().toFloat()
            val h = b.height().toFloat()
            val s = minOf(w, h)
            if (s <= 0f) return
            val cx = b.exactCenterX()
            val cy = b.exactCenterY()
            val u = s / 24f
            paint.strokeWidth = (1.9f * u).coerceAtLeast(1.5f)

            val head = RectF(cx - 3.1f * u, cy - 9.2f * u, cx + 3.1f * u, cy + 1.0f * u)
            canvas.drawRoundRect(head, 3.1f * u, 3.1f * u, paint)

            val arcRect = RectF(cx - 6.6f * u, cy - 5.6f * u, cx + 6.6f * u, cy + 5.0f * u)
            canvas.drawArc(arcRect, 0f, 180f, false, paint)

            canvas.drawLine(cx, cy + 5.0f * u, cx, cy + 8.8f * u, paint)
            canvas.drawLine(cx - 3.4f * u, cy + 8.8f * u, cx + 3.4f * u, cy + 8.8f * u, paint)

            if (accentDotColor != null) {
                canvas.drawCircle(cx + 6.6f * u, cy - 6.8f * u, 2.5f * u, dotPaint)
            }
        }

        override fun setAlpha(alpha: Int) { paint.alpha = alpha; dotPaint.alpha = alpha }
        override fun setColorFilter(colorFilter: ColorFilter?) { paint.colorFilter = colorFilter }
        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Crisp monochrome vector Clipboard icon (with optional fresh-clip accent dot). */
    private class ClipboardIconDrawable(
        private val strokeColor: Int,
        private val dotColor: Int? = null,
    ) : Drawable() {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
            color = strokeColor
        }
        private val dotPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
        }

        override fun draw(canvas: Canvas) {
            val b = bounds
            val s = minOf(b.width(), b.height()).toFloat()
            if (s <= 0f) return
            val cx = b.exactCenterX()
            val cy = b.exactCenterY()
            val u = s / 24f
            paint.strokeWidth = (1.85f * u).coerceAtLeast(1.5f)
            // Board body
            canvas.drawRoundRect(
                RectF(cx - 6.6f * u, cy - 6.0f * u, cx + 6.6f * u, cy + 8.6f * u),
                2.2f * u, 2.2f * u, paint
            )
            // Top clip clasp
            canvas.drawRoundRect(
                RectF(cx - 3.2f * u, cy - 8.6f * u, cx + 3.2f * u, cy - 4.4f * u),
                1.3f * u, 1.3f * u, paint
            )
            // Subtle text lines
            canvas.drawLine(cx - 3.2f * u, cy + 0.2f * u, cx + 3.2f * u, cy + 0.2f * u, paint)
            canvas.drawLine(cx - 3.2f * u, cy + 3.8f * u, cx + 1.6f * u, cy + 3.8f * u, paint)
            if (dotColor != null) {
                dotPaint.color = dotColor
                canvas.drawCircle(cx + 7.2f * u, cy - 6.6f * u, 2.4f * u, dotPaint)
            }
        }

        override fun setAlpha(alpha: Int) {
            paint.alpha = alpha
            dotPaint.alpha = alpha
        }
        override fun setColorFilter(colorFilter: ColorFilter?) {
            paint.colorFilter = colorFilter
            dotPaint.colorFilter = colorFilter
        }
        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Crisp monochrome vector Keyboard icon for returning from embedded dictation panel. */
    private class KeyboardIconDrawable(private val strokeColor: Int) : Drawable() {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
            color = strokeColor
        }
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = strokeColor
        }

        override fun draw(canvas: Canvas) {
            val b = bounds
            val s = minOf(b.width(), b.height()).toFloat()
            if (s <= 0f) return
            val cx = b.exactCenterX()
            val cy = b.exactCenterY()
            val u = s / 24f
            paint.strokeWidth = (1.8f * u).coerceAtLeast(1.4f)
            canvas.drawRoundRect(RectF(cx - 9.5f * u, cy - 6.5f * u, cx + 9.5f * u, cy + 6.5f * u), 2.4f * u, 2.4f * u, paint)
            val dotR = 1.05f * u
            for (dx in listOf(-5.5f, -1.8f, 1.8f, 5.5f)) {
                canvas.drawCircle(cx + dx * u, cy - 2.3f * u, dotR, fillPaint)
            }
            for (dx in listOf(-4.2f, 0f, 4.2f)) {
                canvas.drawCircle(cx + dx * u, cy + 0.6f * u, dotR, fillPaint)
            }
            canvas.drawLine(cx - 4.8f * u, cy + 3.6f * u, cx + 4.8f * u, cy + 3.6f * u, paint)
        }

        override fun setAlpha(alpha: Int) { paint.alpha = alpha; fillPaint.alpha = alpha }
        override fun setColorFilter(colorFilter: ColorFilter?) { paint.colorFilter = colorFilter }
        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Crisp vector Close (X) icon. */
    private class CloseIconDrawable(private val strokeColor: Int) : Drawable() {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
            color = strokeColor
        }

        override fun draw(canvas: Canvas) {
            val b = bounds
            val s = minOf(b.width(), b.height()).toFloat()
            if (s <= 0f) return
            val cx = b.exactCenterX()
            val cy = b.exactCenterY()
            val r = s * 0.25f
            paint.strokeWidth = (s * 0.085f).coerceAtLeast(1.6f)
            canvas.drawLine(cx - r, cy - r, cx + r, cy + r, paint)
            canvas.drawLine(cx + r, cy - r, cx - r, cy + r, paint)
        }

        override fun setAlpha(alpha: Int) { paint.alpha = alpha }
        override fun setColorFilter(colorFilter: ColorFilter?) { paint.colorFilter = colorFilter }
        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Native-proportioned wide vector Shift / Shift-Active / Caps-Lock icon (replaces skinny Unicode ⇧). */
    private class ShiftIconDrawable(
        private val shiftState: Int,
        private val tintColor: Int,
    ) : Drawable() {
        private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
            color = tintColor
        }
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL_AND_STROKE
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
            color = tintColor
        }
        private val path = Path()

        private fun buildRoundedPolygon(pts: FloatArray, radius: Float) {
            path.reset()
            val n = pts.size / 2
            for (i in 0 until n) {
                val p0x = pts[((i - 1 + n) % n) * 2]
                val p0y = pts[((i - 1 + n) % n) * 2 + 1]
                val p1x = pts[i * 2]
                val p1y = pts[i * 2 + 1]
                val p2x = pts[((i + 1) % n) * 2]
                val p2y = pts[((i + 1) % n) * 2 + 1]
                val v1x = p0x - p1x
                val v1y = p0y - p1y
                val v2x = p2x - p1x
                val v2y = p2y - p1y
                val l1 = kotlin.math.hypot(v1x.toDouble(), v1y.toDouble()).toFloat().coerceAtLeast(0.001f)
                val l2 = kotlin.math.hypot(v2x.toDouble(), v2y.toDouble()).toFloat().coerceAtLeast(0.001f)
                val r = minOf(radius, l1 * 0.38f, l2 * 0.38f)
                val sx = p1x + (v1x / l1) * r
                val sy = p1y + (v1y / l1) * r
                val ex = p1x + (v2x / l2) * r
                val ey = p1y + (v2y / l2) * r
                if (i == 0) path.moveTo(sx, sy) else path.lineTo(sx, sy)
                path.quadTo(p1x, p1y, ex, ey)
            }
            path.close()
        }

        override fun draw(canvas: Canvas) {
            val b = bounds
            val s = minOf(b.width(), b.height()).toFloat()
            if (s <= 0f) return
            val cx = b.exactCenterX()
            val cy = b.exactCenterY()
            val u = s / 24f
            val isCaps = shiftState == 2
            val yOff = if (isCaps) -1.2f * u else 0f
            val baseY = if (isCaps) cy + 4.3f * u else cy + 6.4f * u
            val pts = floatArrayOf(
                cx, cy - 7.4f * u + yOff,
                cx + 8.3f * u, cy + 0.9f * u + yOff,
                cx + 3.6f * u, cy + 0.9f * u + yOff,
                cx + 3.6f * u, baseY,
                cx - 3.6f * u, baseY,
                cx - 3.6f * u, cy + 0.9f * u + yOff,
                cx - 8.3f * u, cy + 0.9f * u + yOff,
            )
            buildRoundedPolygon(pts, 1.35f * u)
            if (shiftState == 0) {
                strokePaint.strokeWidth = (1.95f * u).coerceAtLeast(1.6f)
                canvas.drawPath(path, strokePaint)
            } else {
                fillPaint.strokeWidth = (0.7f * u).coerceAtLeast(0.6f)
                canvas.drawPath(path, fillPaint)
                if (isCaps) {
                    val bar = RectF(cx - 4.3f * u, cy + 6.5f * u, cx + 4.3f * u, cy + 8.5f * u)
                    canvas.drawRoundRect(bar, 1.0f * u, 1.0f * u, fillPaint)
                }
            }
        }

        override fun setAlpha(alpha: Int) { strokePaint.alpha = alpha; fillPaint.alpha = alpha }
        override fun setColorFilter(colorFilter: ColorFilter?) {
            strokePaint.colorFilter = colorFilter
            fillPaint.colorFilter = colorFilter
        }
        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Precision 8-tooth rounded vector Settings Gear icon (matching Mic & Clipboard stroke geometry). */
    private class GearIconDrawable(private val strokeColor: Int) : Drawable() {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
            color = strokeColor
        }
        private val path = Path()

        override fun draw(canvas: Canvas) {
            val b = bounds
            val s = minOf(b.width(), b.height()).toFloat()
            if (s <= 0f) return
            val cx = b.exactCenterX()
            val cy = b.exactCenterY()
            val u = s / 24f
            paint.strokeWidth = (1.85f * u).coerceAtLeast(1.5f)

            val teeth = 8
            val rOut = 9.2f * u
            val rIn = 6.85f * u
            val step = (2.0 * Math.PI) / teeth
            val pts = FloatArray(teeth * 4 * 2)
            val offsets = doubleArrayOf(-0.29, -0.155, 0.155, 0.29)
            val radii = floatArrayOf(rIn, rOut, rOut, rIn)
            var idx = 0
            for (i in 0 until teeth) {
                val baseAngle = i * step - Math.PI / 2.0
                for (j in 0 until 4) {
                    val a = baseAngle + offsets[j] * step
                    val r = radii[j]
                    pts[idx++] = cx + (kotlin.math.cos(a) * r).toFloat()
                    pts[idx++] = cy + (kotlin.math.sin(a) * r).toFloat()
                }
            }
            path.reset()
            val n = teeth * 4
            val cornerR = 1.05f * u
            for (i in 0 until n) {
                val p0x = pts[((i - 1 + n) % n) * 2]
                val p0y = pts[((i - 1 + n) % n) * 2 + 1]
                val p1x = pts[i * 2]
                val p1y = pts[i * 2 + 1]
                val p2x = pts[((i + 1) % n) * 2]
                val p2y = pts[((i + 1) % n) * 2 + 1]
                val v1x = p0x - p1x
                val v1y = p0y - p1y
                val v2x = p2x - p1x
                val v2y = p2y - p1y
                val l1 = kotlin.math.hypot(v1x.toDouble(), v1y.toDouble()).toFloat().coerceAtLeast(0.001f)
                val l2 = kotlin.math.hypot(v2x.toDouble(), v2y.toDouble()).toFloat().coerceAtLeast(0.001f)
                val cr = minOf(cornerR, l1 * 0.42f, l2 * 0.42f)
                val sx = p1x + (v1x / l1) * cr
                val sy = p1y + (v1y / l1) * cr
                val ex = p1x + (v2x / l2) * cr
                val ey = p1y + (v2y / l2) * cr
                if (i == 0) path.moveTo(sx, sy) else path.lineTo(sx, sy)
                path.quadTo(p1x, p1y, ex, ey)
            }
            path.close()
            canvas.drawPath(path, paint)
            canvas.drawCircle(cx, cy, 2.95f * u, paint)
        }

        override fun setAlpha(alpha: Int) { paint.alpha = alpha }
        override fun setColorFilter(colorFilter: ColorFilter?) { paint.colorFilter = colorFilter }
        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Crisp native-keyboard style monochrome vector Emoji smiley icon (for the 123-right key). */
    private class EmojiIconDrawable(private val strokeColor: Int) : Drawable() {
        private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
            color = strokeColor
        }
        private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.FILL
            color = strokeColor
        }

        override fun draw(canvas: Canvas) {
            val b = bounds
            val s = minOf(b.width(), b.height()).toFloat()
            if (s <= 0f) return
            val cx = b.exactCenterX()
            val cy = b.exactCenterY()
            val u = s / 24f
            strokePaint.strokeWidth = (1.85f * u).coerceAtLeast(1.5f)
            canvas.drawCircle(cx, cy, 8.6f * u, strokePaint)
            canvas.drawCircle(cx - 3.0f * u, cy - 2.0f * u, 1.25f * u, fillPaint)
            canvas.drawCircle(cx + 3.0f * u, cy - 2.0f * u, 1.25f * u, fillPaint)
            val mouth = RectF(cx - 4.4f * u, cy - 3.0f * u, cx + 4.4f * u, cy + 4.8f * u)
            canvas.drawArc(mouth, 22f, 136f, false, strokePaint)
        }

        override fun setAlpha(alpha: Int) { strokePaint.alpha = alpha; fillPaint.alpha = alpha }
        override fun setColorFilter(colorFilter: ColorFilter?) {
            strokePaint.colorFilter = colorFilter
            fillPaint.colorFilter = colorFilter
        }
        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    /** Smooth 16-bar live audio equalizer rendered directly inside the embedded dictation panel. */
    private class VoiceWaveView(context: Context) : View(context) {
        private val bars = FloatArray(16) { 0.16f }
        private val barPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
        private var transcribing = false
        private var phase = 0

        fun setAccentColor(color: Int) {
            barPaint.color = color
            invalidate()
        }

        fun setTranscribing(active: Boolean) {
            transcribing = active
            if (active) {
                for (i in bars.indices) bars[i] = 0.24f
            }
            invalidate()
        }

        fun pushLevel(level0To100: Int) {
            transcribing = false
            val norm = (level0To100 / 100f).coerceIn(0.08f, 1.0f)
            phase += 1
            for (i in bars.indices) {
                val distFromCenter = kotlin.math.abs(i - 7.5f) / 7.5f
                val envelope = 1.0f - 0.55f * distFromCenter * distFromCenter
                val ripple = 0.72f + 0.28f * kotlin.math.sin((phase * 0.7 + i * 0.85)).toFloat()
                val target = (norm * envelope * ripple).coerceIn(0.14f, 1.0f)
                bars[i] = bars[i] * 0.42f + target * 0.58f
            }
            invalidate()
        }

        fun resetIdle() {
            transcribing = false
            for (i in bars.indices) bars[i] = 0.16f
            invalidate()
        }

        override fun onDraw(canvas: Canvas) {
            super.onDraw(canvas)
            val w = width.toFloat()
            val h = height.toFloat()
            if (w <= 0f || h <= 0f) return
            val count = bars.size
            val barW = (w * 0.017f).coerceAtLeast(3f)
            val gap = (barW * 1.15f).coerceAtLeast(3f)
            val totalW = count * barW + (count - 1) * gap
            var x = (w - totalW) * 0.5f
            val cy = h * 0.5f
            val maxH = h * 0.72f
            val minH = (h * 0.14f).coerceAtLeast(4f)
            for (i in 0 until count) {
                val bh = (bars[i] * maxH).coerceAtLeast(minH)
                val r = barW * 0.5f
                canvas.drawRoundRect(x, cy - bh * 0.5f, x + barW, cy + bh * 0.5f, r, r, barPaint)
                x += barW + gap
            }
        }
    }
    private lateinit var composingContainer: LinearLayout
    private lateinit var composingModeBadge: TextView
    private lateinit var jaHiraBtn: TextView
    private lateinit var jaKataBtn: TextView
    private lateinit var jaHalfKataBtn: TextView
    private lateinit var jaAsciiBtn: TextView
    private var composingHairline: View? = null
    private lateinit var expandGridBtn: TextView
    private lateinit var expandedHeaderBar: LinearLayout
    private var expandedSegContainer: LinearLayout? = null
    private val expandedTabBtns: ArrayList<TextView> = ArrayList(3)
    private var expandedHeaderHairline: View? = null
    private var expandedCollapseBtn: TextView? = null
    private lateinit var candidateScrollView: HorizontalScrollView
    private lateinit var candidateStrip: LinearLayout
    private lateinit var enSuggestionBar: LinearLayout
    private lateinit var accentPopupStrip: LinearLayout
    private lateinit var keyboardBodySlot: FrameLayout
    private var lastShownAiStatus: String = ""
    // Full Mobile English & Japanese mobile layout state (defaults to Romaji QWERTY; optional 12-key Kana Flick)
    private var jaMobileLayout: String = "romaji" // "romaji" (default QWERTY ローマ字) | "flick12" (12キー・フリック入力)
    private var enSmartTrailingSpaceActive: Boolean = false
    private var enSmartSpaceSessionGen: Long = -1L
    private var enSmartSpaceExpectedEndPos: Int = -1
    private var enSmartSpaceContextBefore: String = ""
    // EN01: Bind mobile English Backspace autocorrect undo strictly to session + absolute cursor endPos + suffix!
    private var enUndoSessionGen: Long = -1L
    private var enUndoExpectedSuffix: String = ""
    private var enUndoExpectedEndPos: Int = -1
    private var jaFlickLastKeyIdx: Int = -1
    private var jaFlickTapCycleIdx: Int = 0
    private var jaFlickLastTapMs: Long = 0L
    private var flickCrossPopup: android.widget.PopupWindow? = null
    private var jaFlickEnterBtn: TextView? = null

    private var backspaceRepeating = false
    private val backspaceRepeater = object : Runnable {
        override fun run() {
            if (!backspaceRepeating || !isInputViewShown || backspaceSessionGen != inputSessionGen) {
                backspaceRepeating = false
                backspaceRepeatTicks = 0
                return
            }
            backspaceRepeatTicks += 1
            performBackspace(isRepeat = true)
            val delay = if (backspaceRepeatTicks >= 8) 38L else 65L
            mainHandler.postDelayed(this, delay)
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
        backspaceRepeatTicks = 0
        mainHandler.removeCallbacks(backspaceRepeater)
        mainHandler.removeCallbacks(aiPoller)
        hideKeyPopup()
        dismissFlickCrossPopup()
    }

    private fun dismissFlickCrossPopup() {
        runCatching { flickCrossPopup?.dismiss() }
        flickCrossPopup = null
    }

    private fun clearEnUndoEligibility() {
        enUndoSessionGen = -1L
        enUndoExpectedSuffix = ""
        enUndoExpectedEndPos = -1
    }

    private fun clearEnSmartTrailingSpace() {
        enSmartTrailingSpaceActive = false
        enSmartSpaceSessionGen = -1L
        enSmartSpaceExpectedEndPos = -1
        enSmartSpaceContextBefore = ""
    }

    private fun armEnSmartTrailingSpace() {
        val live = queryLiveCollapsedBefore(16)
        if (live != null && live.second.endsWith(" ")) {
            enSmartTrailingSpaceActive = true
            enSmartSpaceSessionGen = inputSessionGen
            enSmartSpaceExpectedEndPos = live.first
            enSmartSpaceContextBefore = live.second
        } else {
            clearEnSmartTrailingSpace()
        }
    }

    private fun canUseMobileEnComposing(info: EditorInfo? = currentInputEditorInfo): Boolean {
        return nativeHandle != 0L && !sensitiveField && !noPersonalizedLearning && isPlainTextAutoAssistAllowed(info)
    }

    private fun loadJaMobileLayoutPref() {
        val prefs = getSharedPreferences("xingyu_ime_prefs", MODE_PRIVATE)
        val saved = prefs.getString("ja_mobile_layout", "romaji")
        jaMobileLayout = if (saved == "flick12") "flick12" else "romaji"
    }

    private fun switchJaMobileLayout(next: String) {
        val target = if (next == "flick12") "flick12" else "romaji"
        val changed = jaMobileLayout != target
        if (changed) {
            jaMobileLayout = target
            jaFlickLastKeyIdx = -1
            getSharedPreferences("xingyu_ime_prefs", MODE_PRIVATE).edit()
                .putString("ja_mobile_layout", target)
                .apply()
            if (nativeHandle != 0L && currentSnapshot?.isComposing == true) {
                clearInlineComposingInEditor()
                runCatching { XingYuNative.clearComposition(nativeHandle) }
                refreshSnapshotFromNative()
            }
        }
        val needReturnLetters = panelMode != PanelMode.LETTERS || candidateGridExpanded || quickMenuOpen || inlineAccentTarget != null
        if (!changed && !needReturnLetters) return
        inlineAccentTarget = null
        accentPopupStrip.visibility = View.GONE
        numbersAsciiSubPage = false
        panelMode = PanelMode.LETTERS
        candidateGridExpanded = false
        quickMenuOpen = false
        renderTopArea()
        rebuildBody()
        updateTopVoiceMicStyle()
    }

    private fun ensureKeyContrastColor(startBg: Int, fgColor: Int, towardWhite: Boolean): Int {
        val opaqueFg = ColorUtils.setAlphaComponent(fgColor, 255)
        var cur = ColorUtils.setAlphaComponent(startBg, 255)
        val target = if (towardWhite) Color.WHITE else Color.BLACK
        for (i in 0 until 12) {
            if (ColorUtils.calculateContrast(opaqueFg, cur) >= 4.5) return cur
            cur = ColorUtils.blendARGB(cur, target, 0.25f)
        }
        return cur
    }

    private fun applyCandidatePressBg(
        v: View,
        normalFill: Int,
        stroke: Int = Color.TRANSPARENT,
        fgColor: Int = skin.textColor,
        radiusDp: Float = 8f,
    ) {
        val opaquePanel = ColorUtils.setAlphaComponent(skin.panelBg, 255)
        val fgOpaque = ColorUtils.setAlphaComponent(fgColor, 255)
        // R5: Exact WCAG geometric crossover (L > 0.1791) so mid-luminance foregrounds always reach >= 4.5:1!
        val fgIsLight = ColorUtils.calculateContrast(fgOpaque, Color.BLACK) >=
            ColorUtils.calculateContrast(fgOpaque, Color.WHITE)
        val rawPressed = if (normalFill == Color.TRANSPARENT) {
            if (skin.isDark) {
                ColorUtils.blendARGB(opaquePanel, Color.WHITE, 0.24f)
            } else {
                Color.parseColor("#CFD6E0")
            }
        } else {
            val baseOpaque = if (Color.alpha(normalFill) < 255) {
                ColorUtils.compositeColors(normalFill, opaquePanel)
            } else {
                normalFill
            }
            if (fgIsLight) {
                ColorUtils.blendARGB(baseOpaque, Color.BLACK, 0.34f)
            } else {
                ColorUtils.blendARGB(baseOpaque, Color.parseColor("#475569"), 0.28f)
            }
        }
        val pressedFill = ensureKeyContrastColor(rawPressed, fgOpaque, towardWhite = !fgIsLight)
        val sld = android.graphics.drawable.StateListDrawable().apply {
            setEnterFadeDuration(0)
            setExitFadeDuration(0)
            addState(intArrayOf(android.R.attr.state_pressed), roundedRect(pressedFill, stroke, radiusDp))
            val normalDrawable: Drawable = if (normalFill == Color.TRANSPARENT && stroke == Color.TRANSPARENT) {
                android.graphics.drawable.ColorDrawable(Color.TRANSPARENT)
            } else {
                roundedRect(normalFill, stroke, radiusDp)
            }
            addState(android.util.StateSet.WILD_CARD, normalDrawable)
        }
        v.background = sld
        v.foreground = null
        v.stateListAnimator = null
        v.isClickable = true
        v.isSoundEffectsEnabled = false
        v.isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
    }

    private fun showKeyPopup(anchor: View, label: String) {
        // AND04: Never show magnified key popup bubble in password/sensitive fields!
        if (sensitiveField || !keyPopupPreviewEnabled || !::keyPopupBubble.isInitialized || !::outerRoot.isInitialized || label.isEmpty()) return
        if (outerRoot.width <= 0 || anchor.width <= 0) return
        keyPopupHideRunnable?.let { mainHandler.removeCallbacks(it) }
        keyPopupHideRunnable = null
        keyPopupGen += 1L
        val anchorLoc = IntArray(2)
        val rootLoc = IntArray(2)
        anchor.getLocationInWindow(anchorLoc)
        outerRoot.getLocationInWindow(rootLoc)
        val anchorTop = anchorLoc[1] - rootLoc[1]
        val popW = (anchor.width * 1.72f).toInt().coerceIn(dp(58), dp(84))
        val popH = if (anchorTop >= dp(62)) dp(64) else maxOf(dp(46), anchorTop + dp(4))
        val cx = (anchorLoc[0] - rootLoc[0]) + anchor.width / 2
        val minLeft = dp(4)
        val maxLeft = (outerRoot.width - popW - minLeft).coerceAtLeast(minLeft)
        val left = (cx - popW / 2).coerceIn(minLeft, maxLeft)
        val top = (anchorTop - popH + dp(2)).coerceAtLeast(dp(2))
        val lp = (keyPopupBubble.layoutParams as? FrameLayout.LayoutParams) ?: FrameLayout.LayoutParams(popW, popH)
        lp.width = popW
        lp.height = popH
        lp.leftMargin = left
        lp.topMargin = top
        keyPopupBubble.layoutParams = lp
        keyPopupBubble.typeface = Typeface.DEFAULT
        keyPopupBubble.includeFontPadding = false
        val visualCount = label.codePointCount(0, label.length)
        keyPopupBubble.setTextSize(
            TypedValue.COMPLEX_UNIT_SP,
            when {
                visualCount >= 3 -> 19f
                visualCount == 2 -> 24f
                else -> 34f
            }
        )
        keyPopupBubble.text = label
        keyPopupBubble.setTextColor(skin.textColor)
        val rawPopFill = if (skin.isDark) ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.30f) else Color.WHITE
        val popFill = ensureKeyContrastColor(rawPopFill, skin.textColor, towardWhite = !skin.isDark)
        val popBorder = if (skin.isDark) ColorUtils.setAlphaComponent(Color.WHITE, 48) else Color.parseColor("#180F172A")
        applyRoundedBg(keyPopupBubble, popFill, popBorder, 15f)
        keyPopupBubble.elevation = dp(11).toFloat()
        keyPopupBubble.visibility = View.VISIBLE
        keyPopupBubble.bringToFront()
    }

    private fun hideKeyPopup(delayMs: Long = 0L) {
        keyPopupHideRunnable?.let { mainHandler.removeCallbacks(it) }
        keyPopupHideRunnable = null
        val gen = ++keyPopupGen
        if (!::keyPopupBubble.isInitialized) return
        if (delayMs <= 0L) {
            if (keyPopupBubble.visibility != View.GONE) {
                keyPopupBubble.visibility = View.GONE
            }
            return
        }
        val r = Runnable {
            if (gen == keyPopupGen && ::keyPopupBubble.isInitialized && keyPopupBubble.visibility != View.GONE) {
                keyPopupBubble.visibility = View.GONE
            }
        }
        keyPopupHideRunnable = r
        mainHandler.postDelayed(r, delayMs)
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
        runCatching {
            val cm = getSystemService(CLIPBOARD_SERVICE) as? ClipboardManager
            clipboardManagerRef = cm
            cm?.addPrimaryClipChangedListener(primaryClipListener)
        }
        // Stage bundled Track A built-in voice models (base_zh/base_en/base_ja) on voiceExecutor FIFO queue
        // so any subsequent voice transcription finds staged models ready on disk.
        val voiceAppCtx = applicationContext
        voiceExecutor.execute {
            if (!serviceDestroyed) {
                AndroidVoiceEngine.ensureBuiltinVoiceModelsStaged(
                    voiceAppCtx,
                    XingYuCoreHolder.dataDir(voiceAppCtx),
                )
            }
        }
        // AND26: Fast-attach if the shared core handle is already open (avoids waiting behind queued coreIo downloads!)
        val existing = XingYuCoreHolder.existingHandle()
        if (existing != 0L) {
            nativeHandle = existing
            runCatching { XingYuNative.candidateAction(existing, "set_continuous_candidates", "", "1", "", 1, "") }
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
            if (h != 0L) {
                runCatching { XingYuNative.candidateAction(h, "set_continuous_candidates", "", "1", "", 1, "") }
            }
            mainHandler.post {
                if (serviceDestroyed || initGen != coreInitGen) return@post
                nativeHandle = h
                if (h != 0L) {
                    loadRuntimeConfig()
                    // AND15: Preserve pending cross-process disk reload flag set by broadcasts received during cold start!
                    settingsDirty = settingsNeedDiskReload
                    if (::rootContainer.isInitialized) {
                        applySkinToContainers()
                        loadJaMobileLayoutPref()
                        currentInputEditorInfo?.let { info ->
                            runCatching {
                                XingYuNative.setEphemeralMode(h, noPersonalizedLearning)
                                // EN05: Sync mobile English composing flag when cold-start finishes after onStartInputView!
                                XingYuNative.setMobileEnComposing(h, canUseMobileEnComposing(info))
                                val res = XingYuCoreHolder.parseKeyResult(XingYuNative.focusApp(h, info.packageName ?: ""))
                                if (sensitiveField) XingYuNative.clearComposition(h)
                                currentSnapshot = res.snapshot
                                currentRevision = res.revision
                            }
                            if (currentSnapshot?.isComposing != true) {
                                syncContextFromEditor(updateTop = false)
                            }
                            // AND07: Recompute auto-capitalize immediately after cold-start focusApp snapshot!
                            syncAutoCapitalizeFromCursor(info, updateUi = false)
                            renderTopArea()
                        } ?: refreshSnapshotFromNative()
                        rebuildBody()
                    }
                    if (settingsDirty && isInputViewShown) {
                        reloadThemeAndSettings(rebuildNow = true)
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
        if (::outerRoot.isInitialized) {
            ViewCompat.requestApplyInsets(outerRoot)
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

    private fun computeAutofillFieldKey(info: EditorInfo?): String? {
        if (info == null) return null
        return "${info.packageName.orEmpty()}|${info.fieldId}|${info.inputType}|${isPasswordInput(info)}"
    }

    override fun onStartInput(attribute: EditorInfo?, restarting: Boolean) {
        val nextKey = computeAutofillFieldKey(attribute)
        if (!restarting || nextKey != lastAutofillFieldKey) {
            // AF02: Clear stale inline autofill suggestions whenever switching fields or sensitivity
            // even when Android sets restarting=true on a reused InputConnection!
            clearInlineAutofillSuggestions(refreshTop = false)
        }
        lastAutofillFieldKey = nextKey
        super.onStartInput(attribute, restarting)
    }

    override fun onFinishInput() {
        lastAutofillFieldKey = null
        clearInlineAutofillSuggestions(refreshTop = false)
        hideKeyPopup()
        cancelVoiceOverlay()
        stopRepeaterAndPoller()
        safeDismissCandidateDialog()
        quickMenuOpen = false
        clearInlineComposingInEditor()
        hostComposingUnfinished = false
        flushUserFreqAsync()
        super.onFinishInput()
    }

    override fun onDestroy() {
        serviceDestroyed = true
        lastAutofillFieldKey = null
        clearInlineAutofillSuggestions(refreshTop = false)
        runCatching {
            clipboardManagerRef?.removePrimaryClipChangedListener(primaryClipListener)
            clipboardManagerRef = null
        }
        coreInitGen += 1L
        voiceSessionGen += 1L
        AndroidVoiceEngine.cancelRecording()
        voiceOverlayActive = false
        voiceTranscribing = false
        voiceExecutor.shutdownNow()
        // N10: Never block the main UI thread waiting on native JNI decode lock during service destroy!
        Thread({
            AndroidVoiceEngine.unloadCachedRecognizer()
        }, "xingyu-voice-cleanup").apply { isDaemon = true }.start()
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
            // AND15: Keep settingsDirty when a pending cross-process disk reload still needs to run!
            if (!settingsNeedDiskReload) {
                settingsDirty = false
            }
        }
        candidatePool.clear()
        candidatePoolState.clear()
        currentBodyKind = ""
        lastCandScrollKey = ""
        outerRoot = FrameLayout(this).apply {
            clipChildren = false
            clipToPadding = false
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }
        rootContainer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT
            )
            setPadding(dp(4) + leftInsetPx, dp(1), dp(4) + rightInsetPx, 0)
        }
        // AND-P1-05 + AND16 + Android 15/16 HyperOS bottom IME chin fix:
        // Listen on outerRoot so edge-to-edge IME navigation bar (hide chevron ∨ + gesture pill + switcher)
        // sits cleanly inside our keyboard bottom chin with matching skin background and zero key overlap!
        ViewCompat.setOnApplyWindowInsetsListener(outerRoot) { _, insets ->
            applyWindowInsetsCompat(insets)
            insets
        }

        // Snug single-row 38dp top bar flush at top edge (matching native iOS/Gboard candidate strip: zero wasted top gap!)
        topHeaderBar = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(38)
            )
        }
        // B2: Register full edge-to-edge gesture exclusion on `outerRoot` (including outer 4dp bezel padding)
        // so Android 10-16 left/right edge Back gestures NEVER hijack candidate drag or far-right `⌄` taps!
        val syncTopGestureExclusion = View.OnLayoutChangeListener { _, _, _, _, _, _, _, _, _ ->
            if (::outerRoot.isInitialized && outerRoot.width > 0 && topHeaderBar.height > 0) {
                val exclH = (rootContainer.paddingTop + topHeaderBar.height).coerceAtLeast(dp(40))
                ViewCompat.setSystemGestureExclusionRects(
                    outerRoot,
                    listOf(android.graphics.Rect(0, 0, outerRoot.width, exclH))
                )
            }
        }
        outerRoot.addOnLayoutChangeListener(syncTopGestureExclusion)
        topHeaderBar.addOnLayoutChangeListener(syncTopGestureExclusion)

        toolbarRow = buildIdleToolbar()
        toolbarScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            visibility = View.GONE
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                dp(38),
                Gravity.CENTER_VERTICAL
            )
            addView(toolbarRow)
        }
        predictionBar = buildPredictionBar()
        composingContainer = buildComposingBar()
        enSuggestionBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            setPadding(dp(4), dp(2), dp(4), dp(2))
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }
        expandedHeaderBar = buildExpandedHeaderBar()
        accentPopupStrip = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            setPadding(dp(6), dp(2), dp(6), dp(2))
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }

        topHeaderBar.addView(toolbarScroll)
        topHeaderBar.addView(predictionBar)
        val afBar = buildInlineAutofillBar()
        inlineAutofillBar = afBar
        topHeaderBar.addView(afBar)
        syncInlineAutofillViewsIntoBar()
        topHeaderBar.addView(composingContainer)
        topHeaderBar.addView(enSuggestionBar)
        topHeaderBar.addView(expandedHeaderBar)
        topHeaderBar.addView(accentPopupStrip)
        val vBar = buildVoiceOverlayBar()
        voiceOverlayBar = vBar
        topHeaderBar.addView(vBar)
        rootContainer.addView(topHeaderBar)

        // 2. Main Keyboard / Expanded Candidate Grid / Embedded Voice Dictation Body
        keyboardBodySlot = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            )
        }
        rootContainer.addView(keyboardBodySlot)
        // Strict single-row bottom chin: integrates 🎤 (Voice) | borderless AI/⚙ directly inside
        // Android's single 44dp navigation bar row (centered safely clear of SystemUI ⌄ / ⌨)!
        val chinBar = buildBottomChinBar()
        bottomChinBar = chinBar
        rootContainer.addView(chinBar)
        outerRoot.addView(rootContainer)

        keyPopupBubble = TextView(this).apply {
            typeface = Typeface.DEFAULT
            includeFontPadding = false
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 34f)
            gravity = Gravity.CENTER
            isClickable = false
            isFocusable = false
            isSoundEffectsEnabled = false
            visibility = View.GONE
            layoutParams = FrameLayout.LayoutParams(dp(58), dp(64), Gravity.TOP or Gravity.START)
        }
        outerRoot.addView(keyPopupBubble)

        applySkinToContainers()
        refreshSnapshotFromNative()
        rebuildBody()
        syncHapticEnabledRecursive(outerRoot, !sensitiveField && hapticFeedbackEnabled)
        ViewCompat.requestApplyInsets(outerRoot)
        return outerRoot
    }

    override fun onWindowShown() {
        super.onWindowShown()
        if (::outerRoot.isInitialized) {
            applySkinToContainers()
            syncInsetsFromWindow()
        }
    }

    private fun applyWindowInsetsCompat(insets: WindowInsetsCompat) {
        val nav = insets.getInsets(WindowInsetsCompat.Type.navigationBars())
        val cutout = insets.getInsets(WindowInsetsCompat.Type.displayCutout())
        val gestures = insets.getInsets(WindowInsetsCompat.Type.mandatorySystemGestures())
        val tappable = insets.getInsets(WindowInsetsCompat.Type.tappableElement())
        val navIgnore = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) {
            insets.getInsetsIgnoringVisibility(WindowInsetsCompat.Type.navigationBars())
        } else {
            androidx.core.graphics.Insets.NONE
        }
        val nextLeft = maxOf(nav.left, cutout.left)
        val nextRight = maxOf(nav.right, cutout.right)
        val rawBottom = maxOf(nav.bottom, gestures.bottom, tappable.bottom, navIgnore.bottom)
        // On Android 10-16 gesture-navigation phones (notably Xiaomi HyperOS / MIUI), navigationBars().bottom
        // may report only the thin ~16-24dp gesture pill while SystemUI still draws the ∨ hide-IME and
        // keyboard-switcher buttons in a ~44dp bottom chin. Reserve at least 44dp whenever a bottom system
        // navigation bar is present in portrait so keys never overlap ∨ / switcher and outerRoot's kbBg
        // seamlessly encloses the bottom system bar inside the keyboard chin.
        val imeChinFloor = if (rawBottom > 0 && !isLandscape && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            dp(44)
        } else {
            0
        }
        val nextBottom = maxOf(rawBottom, imeChinFloor)
        if (nextLeft != leftInsetPx || nextRight != rightInsetPx || nextBottom != bottomInsetPx) {
            leftInsetPx = nextLeft
            rightInsetPx = nextRight
            bottomInsetPx = nextBottom
            if (::rootContainer.isInitialized) {
                rootContainer.setPadding(dp(4) + leftInsetPx, dp(1), dp(4) + rightInsetPx, 0)
            }
            applyBottomChinGeometry()
        }
    }

    private fun applyBottomChinGeometry() {
        val bar = bottomChinBar ?: return
        val hasSysChin = bottomInsetPx > 0 && !isLandscape && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q
        val targetH = when {
            hasSysChin -> maxOf(bottomInsetPx, dp(44))
            isLandscape -> dp(32)
            else -> dp(38)
        }
        val lp = bar.layoutParams
        if (lp != null && lp.height != targetH) {
            lp.height = targetH
            bar.layoutParams = lp
        }
        // Keep generous 52dp horizontal clearance when Android SystemUI renders ⌄ (left) & ⌨ (right),
        // and lift icons 6dp above the bottom gesture indicator pill!
        val sidePad = if (hasSysChin) dp(52) else dp(12)
        val bottomPad = if (hasSysChin) dp(6) else dp(2)
        bar.setPadding(sidePad, dp(2), sidePad, bottomPad)
    }

    private fun syncInsetsFromWindow() {
        if (!::outerRoot.isInitialized) return
        val w = window?.window
        val rootInsets = ViewCompat.getRootWindowInsets(outerRoot)
            ?: w?.decorView?.let { ViewCompat.getRootWindowInsets(it) }
        if (rootInsets != null) {
            applyWindowInsetsCompat(rootInsets)
        }
        ViewCompat.requestApplyInsets(outerRoot)
    }

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        inputSessionGen += 1L
        if (extraDictsDroppedByTrim && nativeHandle != 0L) {
            val h = nativeHandle
            extraDictsDroppedByTrim = false
            XingYuCoreHolder.coreIo.execute {
                runCatching { XingYuNative.reloadSettings(h) }
            }
        }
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
            if (voiceOverlayActive || voiceTranscribing) {
                cancelVoiceOverlay()
            }
            stopRepeaterAndPoller()
            quickMenuOpen = false
            if (!sameField) {
                activeInlineComposing = ""
                activeInlineComposingStart = -1
                inlineComposingRejected = false
                hostComposingUnfinished = false
            } else if (nextSensitive) {
                clearInlineComposingInEditor()
            }
            if (!sameField || nextSensitive) {
                shiftState = 0
                shiftIsAuto = false
                lastEnSpaceMs = 0L
                lastEnSpacePos = -1
                lastEnSpaceContext = null
                expectedSelfSpaceSel = -1
                expectedSelfCommitSels.clear()
                lastKnownSelStart = info?.initialSelStart ?: -1
                lastKnownSelEnd = info?.initialSelEnd ?: -1
            }
        }
        val didReloadSettings = settingsDirty && nativeHandle != 0L
        if (didReloadSettings) {
            reloadThemeAndSettings(rebuildNow = false)
        }
        val wasExpanded = candidateGridExpanded
        sensitiveField = nextSensitive
        noPersonalizedLearning = nextNoLearn
        lastSensitiveField = nextSensitive
        lastNoPersonalizedLearning = nextNoLearn
        if (::rootContainer.isInitialized) {
            syncHapticEnabledRecursive(rootContainer, !sensitiveField && hapticFeedbackEnabled)
        }
        candidateGridExpanded = false
        inlineAccentTarget = null
        if (!sameField) {
            numbersAsciiSubPage = false
            panelMode = if (isNumericOnlyInput(info)) PanelMode.NUMBERS else PanelMode.LETTERS
        }
        captureSystemClipboard(markFresh = false)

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
            if (!sensitiveField) {
                XingYuCoreHolder.maybeTriggerImeScheduledAutoUpdates(applicationContext, nativeHandle)
            }
            loadJaMobileLayoutPref()
            clearEnSmartTrailingSpace()
            clearEnUndoEligibility()
            jaFlickLastKeyIdx = -1
            runCatching {
                XingYuNative.setEphemeralMode(nativeHandle, noPersonalizedLearning)
                XingYuNative.setMobileEnComposing(nativeHandle, canUseMobileEnComposing(info))
                if (!sameField || sensitiveField || privacyChanged) {
                    XingYuNative.clearComposition(nativeHandle)
                }
                val pkg = info?.packageName ?: ""
                val res = XingYuCoreHolder.parseKeyResult(XingYuNative.focusApp(nativeHandle, pkg))
                currentSnapshot = res.snapshot
                currentRevision = res.revision
            }
            refreshNextKeyWeights()
        }
        if (::outerRoot.isInitialized) {
            applySkinToContainers()
            syncInsetsFromWindow()
        }
        if (currentSnapshot?.isComposing != true) {
            syncContextFromEditor(updateTop = false)
        }
        renderTopArea()
        if (sensitiveField) {
            hideKeyPopup()
        }
        val isEn = sensitiveField || (currentSnapshot?.isAsciiMode == true)
        // AND07 / AND07b / AND08: Recompute auto-capitalize uniformly from cursor caps mode on every start/restart
        // (syncAutoCapitalizeFromCursor already preserves manual Shift and Caps Lock while recomputing auto-Shift).
        syncAutoCapitalizeFromCursor(info, updateUi = false)
        val wantBodyKind = resolveExpectedBodyKind()
        val numbersStale = currentBodyKind == PanelMode.NUMBERS.name &&
            (numbersBuiltAsciiSubPage != numbersAsciiSubPage || numbersBuiltIsEn != isEn)
        val clipboardStale = currentBodyKind == PanelMode.CLIPBOARD.name
        if (didReloadSettings || wasExpanded || currentBodyKind != wantBodyKind || numbersStale || clipboardStale) {
            rebuildBody()
        } else if (currentBodyKind == PanelMode.LETTERS.name) {
            updateLettersKeyboardDynamicLabels()
        } else if (currentBodyKind == "T9") {
            updateT9DynamicState()
        } else if (currentBodyKind == PanelMode.NUMBERS.name) {
            enterKeyBtn?.let { btn ->
                setAdaptiveKeyLabel(btn, resolveEnterLabel())
            }
        }
    }

    override fun onUpdateSelection(
        oldSelStart: Int,
        oldSelEnd: Int,
        newSelStart: Int,
        newSelEnd: Int,
        candidatesStart: Int,
        candidatesEnd: Int,
    ) {
        super.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesStart, candidatesEnd)
        lastKnownSelStart = newSelStart
        lastKnownSelEnd = newSelEnd
        if (activeInlineComposing.isNotEmpty()) {
            val withinGrace = SystemClock.elapsedRealtime() < suppressComposingSelectionUntilMs
            val collapsed = newSelStart == newSelEnd
            // R03: Consume delayed commitText echo from a segmented selection (e.g. partial word commit +
            // new composing tail) BEFORE evaluating composing bounds so the remaining composition isn't wiped!
            if (withinGrace && collapsed && expectedSelfCommitSels.isNotEmpty()) {
                val matchIdx = expectedSelfCommitSels.indexOf(newSelStart)
                if (matchIdx >= 0) {
                    repeat(matchIdx + 1) { expectedSelfCommitSels.removeFirst() }
                    return
                }
            }
            val expectedEnd = if (candidatesStart >= 0 && candidatesEnd >= 0) {
                candidatesEnd
            } else if (withinGrace && activeInlineComposingStart >= 0) {
                activeInlineComposingStart + activeInlineComposing.length
            } else {
                -1
            }
            // R03 + R03a: Exempt ONLY collapsed cursor at exact expected composing end so mid-span taps or selections cancel cleanly;
            // prune stale expectedSelfCommitSels <= newSelStart when host coalesced commit + new composing into one callback!
            val atExpectedComposingEnd = collapsed && expectedEnd >= 0 && newSelStart == expectedEnd
            if (atExpectedComposingEnd) {
                if (candidatesStart >= 0) {
                    activeInlineComposingStart = candidatesStart
                }
                while (expectedSelfCommitSels.isNotEmpty() && expectedSelfCommitSels.first() <= newSelStart) {
                    expectedSelfCommitSels.removeFirst()
                }
                return
            }
            // F10 + R03 + R04: Call finishComposingText() FIRST and verify success before releasing tracking;
            // if host rejects finishComposingText(), mark hostComposingUnfinished so next setComposingText never overwrites it!
            val finished = safeIc { it.finishComposingText() } == true
            activeInlineComposing = ""
            activeInlineComposingStart = -1
            hostComposingUnfinished = !finished
            if (currentSnapshot?.isComposing == true && nativeHandle != 0L) {
                runCatching { XingYuNative.clearComposition(nativeHandle) }
                refreshSnapshotFromNative()
            }
            return
        }
        if (oldSelStart == newSelStart && oldSelEnd == newSelEnd) return
        // AND01: Exempt ONLY the exact expected selection position from Space #1 so double-space works reliably
        // without depending on fragile alphanumeric flags cleared by normal English typing callbacks!
        if (expectedSelfSpaceSel >= 0 && newSelStart == expectedSelfSpaceSel && newSelEnd == newSelStart) {
            expectedSelfSpaceSel = -1
            syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
            return
        }
        expectedSelfSpaceSel = -1
        lastEnSpaceMs = 0L
        lastEnSpacePos = -1
        lastEnSpaceContext = null
        // AND10: Match exact expected selection from single or consecutive commits (including selection replacement!)
        if (newSelStart == newSelEnd && expectedSelfCommitSels.isNotEmpty()) {
            val matchIdx = expectedSelfCommitSels.indexOf(newSelStart)
            if (matchIdx >= 0) {
                repeat(matchIdx + 1) { expectedSelfCommitSels.removeFirst() }
                return
            }
        }
        expectedSelfCommitSels.clear()
        // EN01 + EN10A: Any external cursor jump or selection change immediately invalidates autocorrect undo AND smart trailing space!
        clearEnUndoEligibility()
        clearEnSmartTrailingSpace()
        // AND10: External cursor jump/selection change resyncs preceding context for contextual prediction (or clears on selection/non-text)
        if (!sensitiveField && currentSnapshot?.isComposing != true) {
            if (newSelStart == newSelEnd) {
                syncContextFromEditor(updateTop = true)
            } else if (currentSnapshot?.nextWordPredictions?.isNotEmpty() == true) {
                clearPredictionsAction()
            }
        }
        // AND07: Recompute auto-Shift uniformly after cursor movement while preserving manual Shift
        syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        inputSessionGen += 1L
        clearEnUndoEligibility()
        clearEnSmartTrailingSpace()
        lastEnSpaceMs = 0L
        lastEnSpacePos = -1
        lastEnSpaceContext = null
        expectedSelfSpaceSel = -1
        expectedSelfCommitSels.clear()
        lastKnownSelStart = -1
        lastKnownSelEnd = -1
        // AND07b: Clear auto-generated shiftState along with shiftIsAuto so restarting the same field
        // never misclassifies stale auto-Shift as explicit manual Shift!
        if (shiftIsAuto && shiftState == 1) {
            shiftState = 0
        }
        shiftIsAuto = false
        if (finishingInput) {
            clearInlineAutofillSuggestions(refreshTop = false)
        }
        if (voiceOverlayActive || voiceTranscribing) {
            cancelVoiceOverlay()
        }
        stopRepeaterAndPoller()
        safeDismissCandidateDialog()
        quickMenuOpen = false
        // EN12A: Preserve unspaced Mobile English word cleanly via finishComposingText() instead of wiping it!
        if (currentSnapshot?.isEnComposing == true) {
            finishInlineComposingKeepingText()
        } else {
            clearInlineComposingInEditor()
        }
        hostComposingUnfinished = false
        if (nativeHandle != 0L) {
            runCatching { XingYuNative.clearComposition(nativeHandle) }
            flushUserFreqAsync()
        }
        super.onFinishInputView(finishingInput)
    }

    private fun finishInlineComposingKeepingText() {
        inlineComposingRejected = false
        hasPartialCommitInSession = false
        if (activeInlineComposing.isEmpty()) return
        suppressComposingSelectionUntilMs = SystemClock.elapsedRealtime() + 260L
        val finished = safeIc { it.finishComposingText() } == true
        activeInlineComposing = ""
        activeInlineComposingStart = -1
        hostComposingUnfinished = !finished
    }

    private fun clearInlineComposingInEditor() {
        inlineComposingRejected = false
        hasPartialCommitInSession = false
        if (activeInlineComposing.isEmpty()) return
        suppressComposingSelectionUntilMs = SystemClock.elapsedRealtime() + 260L
        val finished = safeIc { ic ->
            ic.setComposingText("", 1)
            ic.finishComposingText()
        } == true
        activeInlineComposing = ""
        activeInlineComposingStart = -1
        hostComposingUnfinished = !finished
    }

    private fun inlinePreeditForEditor(snap: CompositionSnapshot?): String {
        if (sensitiveField || snap == null || !snap.isComposing) return ""
        if (snap.rawInput == "/ac" ||
            snap.preedit.startsWith("变音字母") ||
            snap.preedit.startsWith("〔人名模式〕")
        ) return ""
        // EN12A: Mobile English inline preedit MUST preserve literal apostrophes (`don't`, `I'm`), never replacing `'` with space!
        if (snap.isEnComposing) return snap.rawInput
        var s = snap.preedit.ifEmpty { snap.rawInput }
        if (s.startsWith("〔人名〕 ")) {
            s = s.substring(5)
        } else if (s.startsWith("〔人名〕")) {
            s = s.substring(4)
        }
        val bIdx = s.indexOf("  [")
        if (bIdx >= 0) s = s.substring(0, bIdx)
        val pIdx = s.indexOf('〔')
        if (pIdx >= 0) s = s.substring(0, pIdx)
        s = s.trim()
        // System-native mobile inline preedit: clean space-separated syllables (`bc er ke ia jb`),
        // keeping literal apostrophes/punctuation intact only for URL/email passthrough!
        val isRawUrl = snap.isRawPassthrough || snap.candidates.firstOrNull()?.kind == "raw_url"
        if (!isRawUrl && s.contains('\'')) {
            s = s.replace('\'', ' ').replace(Regex(" {2,}"), " ").trim()
        }
        return if (hasPartialCommitInSession && s.isNotEmpty()) " $s" else s
    }

    private fun allowsEditorContextSync(info: EditorInfo?): Boolean {
        if (sensitiveField || noPersonalizedLearning || !nextWordPredictionEnabled || nativeHandle == 0L) return false
        if (currentSnapshot?.isComposing == true) return false
        if (currentSnapshot?.isAsciiMode == true && !canUseMobileEnComposing(info)) return false
        if (!isPlainTextAutoAssistAllowed(info)) return false
        if (lastKnownSelStart >= 0 && lastKnownSelEnd >= 0 && lastKnownSelStart != lastKnownSelEnd) return false
        return true
    }

    /** Read-only in-memory sync of preceding chars from plain-text fields for contextual prediction. */
    private fun syncContextFromEditor(updateTop: Boolean = true) {
        val h = nativeHandle
        if (h == 0L || currentSnapshot?.isComposing == true) return
        if (!allowsEditorContextSync(currentInputEditorInfo)) {
            if (currentSnapshot?.nextWordPredictions?.isNotEmpty() == true) {
                clearPredictionsAction()
            }
            return
        }
        val maxLen = if (currentSnapshot?.isAsciiMode == true) 64 else 32
        val before = safeIc { it.getTextBeforeCursor(maxLen, 0)?.toString() } ?: ""
        val tail = if (before.length > maxLen) before.takeLast(maxLen) else before
        val raw = runCatching {
            // F01: xingyu-ffi sync_context reads `word` (5th arg), NOT `code` (4th arg)!
            XingYuNative.candidateAction(h, "sync_context", "", "", tail, 1, "")
        }.getOrNull() ?: return
        val res = XingYuCoreHolder.parseKeyResult(raw)
        if (res.snapshot != null) {
            currentSnapshot = res.snapshot
            if (res.revision > 0L) currentRevision = res.revision
            if (updateTop) renderTopArea()
        }
    }

    /** R04a: Unified choke-point before ANY host setComposingText / commitText so an earlier failed finishComposingText() never lets subsequent writes overwrite unreleased host text! */
    private fun ensureHostComposingReleased(): Boolean {
        if (!hostComposingUnfinished) return true
        if (safeIc { it.finishComposingText() } == true) {
            hostComposingUnfinished = false
            return true
        }
        return false
    }

    private fun syncInlineComposingText(snap: CompositionSnapshot?) {
        val want = inlinePreeditForEditor(snap)
        if (want.isEmpty()) {
            inlineComposingRejected = false
            clearInlineComposingInEditor()
            return
        }
        if (want == activeInlineComposing) {
            inlineComposingRejected = false
            return
        }
        if (!ensureHostComposingReleased()) {
            inlineComposingRejected = true
            return
        }
        if (activeInlineComposing.isEmpty()) {
            activeInlineComposingStart = if (lastKnownSelStart >= 0 && lastKnownSelEnd >= 0) {
                minOf(lastKnownSelStart, lastKnownSelEnd)
            } else {
                -1
            }
        }
        suppressComposingSelectionUntilMs = SystemClock.elapsedRealtime() + 260L
        if (safeIc { it.setComposingText(want, 1) } == true) {
            activeInlineComposing = want
            inlineComposingRejected = false
        } else {
            inlineComposingRejected = true
        }
    }

    // AND07: Unified auto-capitalization driven strictly by InputConnection.getCursorCapsMode,
    // preserving explicit manual Shift (`shiftState == 1 && !shiftIsAuto`) and Caps Lock (`shiftState == 2`).
    private fun syncAutoCapitalizeFromCursor(info: EditorInfo?, updateUi: Boolean) {
        if (shiftState == 2 || (shiftState == 1 && !shiftIsAuto)) return
        val isEn = sensitiveField || (currentSnapshot?.isAsciiMode == true)
        val allow = isEn && isPlainTextAutoAssistAllowed(info) && autoCapitalizeEnabled && !sensitiveField
        val nextShift = if (allow) {
            val it = info?.inputType ?: 0
            val capsMode = safeIc { ic -> ic.getCursorCapsMode(it) } ?: (info?.initialCapsMode ?: 0)
            if (capsMode != 0) 1 else 0
        } else {
            0
        }
        val nextAuto = (nextShift == 1)
        if (shiftState != nextShift || shiftIsAuto != nextAuto) {
            shiftState = nextShift
            shiftIsAuto = nextAuto
            if (updateUi && currentBodyKind == PanelMode.LETTERS.name) {
                updateLettersKeyboardDynamicLabels()
            }
        }
    }

    private fun isPlainTextAutoAssistAllowed(info: EditorInfo?): Boolean {
        if (sensitiveField || info == null) return false
        val it = info.inputType
        val cls = it and InputType.TYPE_MASK_CLASS
        if (cls != InputType.TYPE_CLASS_TEXT) return false
        val variation = it and InputType.TYPE_MASK_VARIATION
        return variation != InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS &&
            variation != InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS &&
            variation != InputType.TYPE_TEXT_VARIATION_URI &&
            variation != InputType.TYPE_TEXT_VARIATION_PASSWORD &&
            variation != InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD &&
            variation != InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD &&
            variation != InputType.TYPE_TEXT_VARIATION_FILTER
    }

    private fun isPasswordInput(info: EditorInfo?): Boolean {
        val it = info?.inputType ?: return false
        val cls = it and InputType.TYPE_MASK_CLASS
        val variation = it and InputType.TYPE_MASK_VARIATION
        val isPassType = (cls == InputType.TYPE_CLASS_TEXT && (
            variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD ||
                variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
            )) || (cls == InputType.TYPE_CLASS_NUMBER && variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD)
        if (isPassType) return true
        // EN04: Detect text-based OTP / 2FA verification code fields across String, String[], Collection, privateImeOptions, SC/TC/EN/JA
        val rawHintBlob = buildString {
            info.hintText?.let { append(it).append(' ') }
            info.label?.let { append(it).append(' ') }
            info.privateImeOptions?.let { append(it).append(' ') }
            info.extras?.let { ex ->
                @Suppress("DEPRECATION")
                when (val rawHints = ex.get("autofillHints")) {
                    is String -> append(rawHints).append(' ')
                    is Array<*> -> rawHints.forEach { if (it != null) append(it.toString()).append(' ') }
                    is Collection<*> -> rawHints.forEach { if (it != null) append(it.toString()).append(' ') }
                }
            }
            info.contentMimeTypes?.forEach { append(it).append(' ') }
        }
        if (rawHintBlob.isNotBlank()) {
            val normalized = rawHintBlob.lowercase()
                .replace('-', ' ')
                .replace('_', ' ')
                .replace(Regex("\\s+"), " ")
            val compact = normalized.replace(" ", "")
            val otpKeywords = listOf(
                "otp", "onetime", "one time", "2fa", "totp", "mfa",
                "verification code", "verify code", "passcode", "security code", "sms code", "auth code", "login code",
                "验证码", "驗證碼", "一次性密码", "一次性密碼", "动态码", "動態碼", "动态密码", "動態密碼",
                "校验码", "校驗碼", "认证码", "認證碼", "短信码", "簡訊碼", "安全码", "安全碼",
                "ワンタイム", "認証コード", "確認コード",
            )
            if (otpKeywords.any { normalized.contains(it) || compact.contains(it.replace(" ", "")) }) return true
        }
        return false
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
        val voiceObj = settingsObj?.optJSONObject("voice")
        voiceBaseEnabled = voiceObj?.optBoolean("base_enabled", true) ?: true
        voiceAiMixedEnabled = voiceObj?.optBoolean("ai_mixed_enabled", false) == true
        val nextPersistedVar = voiceObj?.optString("mandarin_variant", "auto")
            ?.takeIf { it == "zh_cn" || it == "zh_tw" } ?: "auto"
        // R205 + R308 + R409: Synchronize directly against Rust's monotonic `variant_settings_gen`!
        // On initial service creation, clear any stale process-wide HUD override synchronously; on resume/reload,
        // adopt Rust's authoritative effective variant whenever `settings_gen` advanced (even across auto->zh_tw->auto).
        if (!voiceVariantSyncedOnce) {
            val clearObj = runCatching { JSONObject(XingYuNative.voiceSetVariantOverrideJson("")) }.getOrNull()
            voiceLastSettingsGen = clearObj?.optLong("settings_gen", 0L) ?: 0L
            voiceMandarinVariant = nextPersistedVar
            voiceVariantSyncedOnce = true
        } else {
            val qObj = runCatching { JSONObject(XingYuNative.voiceSetVariantOverrideJson("?")) }.getOrNull()
            val curGen = qObj?.optLong("settings_gen", voiceLastSettingsGen) ?: voiceLastSettingsGen
            if (curGen != voiceLastSettingsGen) {
                voiceLastSettingsGen = curGen
                voiceMandarinVariant = qObj?.optString("variant", nextPersistedVar)
                    ?.takeIf { it == "zh_cn" || it == "zh_tw" || it == "auto" } ?: nextPersistedVar
            }
        }
        if (voicePreferredTrack == "ai" && !voiceAiMixedEnabled && voiceBaseEnabled) {
            voicePreferredTrack = "base"
        } else if (voicePreferredTrack == "base" && !voiceBaseEnabled && voiceAiMixedEnabled) {
            voicePreferredTrack = "ai"
        } else if (!voiceBaseEnabled && voiceAiMixedEnabled) {
            voicePreferredTrack = "ai"
        }
        voiceAiModelId = voiceObj?.optString("ai_model_id", "ai_custom_api")
            ?.takeIf { it.isNotBlank() } ?: "ai_custom_api"
        voiceCustomApiUrl = voiceObj?.optString("custom_api_url", "")?.trim() ?: ""
        // N04: Cancel active voice dictation immediately if its track was disabled OR its bound AI model/API URL changed!
        if (voiceOverlayActive || voiceTranscribing) {
            val activeTrackStillEnabled = if (voiceActiveTrack == "ai") voiceAiMixedEnabled else voiceBaseEnabled
            val aiTargetChanged = (voiceActiveTrack == "ai") && (
                voiceAiModelId != voiceBoundAiModelId ||
                    (voiceBoundAiModelId == "ai_custom_api" && voiceCustomApiUrl != voiceBoundCustomApiUrl)
                )
            if (!activeTrackStillEnabled || aiTargetChanged) {
                cancelVoiceOverlay()
            }
        }
        // AND24: shift_commit_ascii lives under settings.hotkeys!
        val hotkeysObj = settingsObj?.optJSONObject("hotkeys")
        shiftCommitAscii = hotkeysObj?.optBoolean("shift_commit_ascii", true) ?: true
        val apObj = settingsObj?.optJSONObject("appearance")
        showCommentBadges = apObj?.optBoolean("show_comment_badges", false) ?: false
        val inpObj = settingsObj?.optJSONObject("input")
        symbolPairCompletion = inpObj?.optBoolean("symbol_pair_completion", false) ?: false
        mobileLayout = inpObj?.optString("mobile_layout", "qwerty") ?: "qwerty"
        keyboardHeightMode = inpObj?.optString("keyboard_height", "normal") ?: "normal"
        oneHandedMode = inpObj?.optString("one_handed_mode", "off") ?: "off"
        hapticFeedbackEnabled = inpObj?.optBoolean("haptic_feedback", false) ?: false
        adaptiveTouchHitboxEnabled = inpObj?.optBoolean("adaptive_touch_hitbox", true) ?: true
        keyPopupPreviewEnabled = inpObj?.optBoolean("key_popup_preview", true) ?: true
        refreshNextKeyWeights()
        autoCapitalizeEnabled = inpObj?.optBoolean("auto_capitalize", true) ?: true
        doubleSpacePeriodEnabled = inpObj?.optBoolean("double_space_period", true) ?: true
        nextWordPredictionEnabled = inpObj?.optBoolean("next_word_prediction", true) ?: true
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

    // AND04: Propagate haptic feedback setting & ALWAYS keep Android touch click sound OFF across ALL keyboard views!
    private fun syncHapticEnabledRecursive(v: View, enabled: Boolean) {
        if (v.isHapticFeedbackEnabled != enabled) {
            v.isHapticFeedbackEnabled = enabled
        }
        if (v.isSoundEffectsEnabled) {
            v.isSoundEffectsEnabled = false
        }
        if (v is ViewGroup) {
            for (i in 0 until v.childCount) {
                syncHapticEnabledRecursive(v.getChildAt(i), enabled)
            }
        }
    }

    private fun reloadThemeAndSettings(rebuildNow: Boolean = true) {
        val h = nativeHandle
        if (h != 0L && settingsNeedDiskReload) {
            // AND15 + AND15b: Offload cross-process disk/dictionary reload onto coreIo; verify reloadSettings() == 1
            // and keep dirty/disk-reload flags set on failure so the next input session retries!
            settingsNeedDiskReload = false
            val gen = ++diskReloadGen
            XingYuCoreHolder.coreIo.execute {
                val reloadedOk = runCatching { XingYuNative.reloadSettings(h) == 1 }.getOrDefault(false)
                mainHandler.post {
                    if (serviceDestroyed || nativeHandle != h || diskReloadGen != gen) return@post
                    if (!reloadedOk) {
                        settingsNeedDiskReload = true
                        settingsDirty = true
                        return@post
                    }
                    loadRuntimeConfig()
                    if (::rootContainer.isInitialized) {
                        applySkinToContainers()
                        syncHapticEnabledRecursive(rootContainer, !sensitiveField && hapticFeedbackEnabled)
                        refreshSnapshotFromNative()
                        // AND07b: Recompute auto-Shift after reloaded autoCapitalizeEnabled / mode settings!
                        syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = false)
                        rebuildBody()
                        settingsDirty = settingsNeedDiskReload
                    } else {
                        settingsDirty = true
                    }
                }
            }
            return
        }
        loadRuntimeConfig()
        if (::rootContainer.isInitialized) {
            applySkinToContainers()
            syncHapticEnabledRecursive(rootContainer, !sensitiveField && hapticFeedbackEnabled)
            if (rebuildNow) {
                refreshSnapshotFromNative()
                syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = false)
                rebuildBody()
            } else {
                syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
            }
            settingsDirty = settingsNeedDiskReload
        }
    }

    private fun applySkinToContainers() {
        val kbBg = if (skin.isDark) {
            ColorUtils.blendARGB(skin.panelBg, Color.BLACK, 0.25f)
        } else {
            ColorUtils.blendARGB(skin.panelBg, Color.parseColor("#CBD5E1"), 0.24f)
        }
        if (::outerRoot.isInitialized) {
            outerRoot.setBackgroundColor(kbBg)
        }
        rootContainer.setBackgroundColor(kbBg)
        topHeaderBar.setBackgroundColor(Color.TRANSPARENT)
        val hairlineColor = ColorUtils.setAlphaComponent(skin.dividerColor, 150)
        predictionHairline?.setBackgroundColor(hairlineColor)
        inlineAutofillHairline?.setBackgroundColor(hairlineColor)
        composingHairline?.setBackgroundColor(hairlineColor)
        expandedHeaderHairline?.setBackgroundColor(hairlineColor)
        val chevronColor = ColorUtils.setAlphaComponent(skin.textColor, 200)
        predictionHideBtn?.let {
            it.setTextColor(chevronColor)
            applyCandidatePressBg(it, normalFill = Color.TRANSPARENT, fgColor = chevronColor, radiusDp = 8f)
        }
        inlineAutofillHideBtn?.let {
            it.setTextColor(chevronColor)
            applyCandidatePressBg(it, normalFill = Color.TRANSPARENT, fgColor = chevronColor, radiusDp = 8f)
        }
        expandedCollapseBtn?.let {
            val c = ColorUtils.setAlphaComponent(skin.textColor, 210)
            it.setTextColor(c)
            applyCandidatePressBg(it, normalFill = Color.TRANSPARENT, fgColor = c, radiusDp = 8f)
        }
        if (::expandGridBtn.isInitialized) {
            expandGridBtn.setTextColor(chevronColor)
            applyCandidatePressBg(expandGridBtn, normalFill = Color.TRANSPARENT, fgColor = chevronColor, radiusDp = 8f)
        }
        styleExpandedHeaderTabs()
        updateTopVoiceMicStyle()
        styleVoiceDictationHeader()
        window?.window?.let { w ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                WindowCompat.setDecorFitsSystemWindows(w, false)
                @Suppress("DEPRECATION")
                if (Build.VERSION.SDK_INT < Build.VERSION_CODES.VANILLA_ICE_CREAM) {
                    w.navigationBarColor = Color.TRANSPARENT
                }
            } else {
                @Suppress("DEPRECATION")
                w.navigationBarColor = kbBg
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                w.isNavigationBarContrastEnforced = false
            }
            WindowInsetsControllerCompat(w, w.decorView).isAppearanceLightNavigationBars = !skin.isDark
        }
        updateQuickMenuToggleStyle()
    }

    private fun buildIdleToolbar(): LinearLayout {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                dp(38)
            )
            setPadding(dp(6), dp(2), dp(6), dp(2))
        }

        fun makeMenuChip(label: String, onClick: () -> Unit): TextView = TextView(this).apply {
            text = label
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
            gravity = Gravity.CENTER
            setPadding(dp(10), dp(3), dp(10), dp(3))
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(32)
            ).apply {
                marginEnd = dp(5)
            }
            setOnClickListener {
                performHaptic(it)
                onClick()
            }
        }

        // Quick settings menu keeps ONLY tools not already present in the bottom status bar or keyboard row.
        val schemeBtn = makeMenuChip(inputModeLabel) {
            if (!sensitiveField) cycleInputSchemeInKeyboard()
        }
        schemeCycleBadgeBtn = schemeBtn
        val nmBtn = makeMenuChip("人名") {
            if (!sensitiveField) {
                quickMenuOpen = false
                toggleModeCmd(6)
            }
        }
        nameBadgeBtn = nmBtn
        val radBtn = makeMenuChip("U拆") {
            if (!sensitiveField) {
                quickMenuOpen = false
                toggleModeCmd(7)
            }
        }
        radicalBadgeBtn = radBtn
        val layBtn = makeMenuChip(if (mobileLayout == "t9") "26键" else "九宫格") {
            if (!sensitiveField) {
                if (currentSnapshot?.isJaMode == true && currentSnapshot?.isAsciiMode != true) {
                    val nextJa = if (jaMobileLayout == "flick12") "romaji" else "flick12"
                    switchJaMobileLayout(nextJa)
                } else {
                    val next = if (mobileLayout == "t9") "qwerty" else "t9"
                    switchMobileLayout(next)
                }
            }
        }
        layoutTogglePill = layBtn
        val handBtn = makeMenuChip("单手") {
            if (!isLandscape) {
                val next = when (oneHandedMode) {
                    "off" -> "right"
                    "right" -> "left"
                    else -> "off"
                }
                switchOneHandedMode(next)
            }
        }
        oneHandTogglePill = handBtn
        val symBtn = makeMenuChip("符号") {
            quickMenuOpen = false
            panelMode = if (panelMode == PanelMode.SYMBOLS) PanelMode.LETTERS else PanelMode.SYMBOLS
            candidateGridExpanded = false
            renderTopArea()
            rebuildBody()
        }.apply {
            setOnLongClickListener {
                if (!sensitiveField) {
                    performHaptic(it)
                    toggleModeCmd(4)
                }
                true
            }
        }
        val punctBtn = makeMenuChip("中标") { if (!sensitiveField) toggleModeCmd(3) }
        punctBadgeBtn = punctBtn
        val fullBtn = makeMenuChip("半角") { if (!sensitiveField) toggleModeCmd(5) }
        fullShapeBadgeBtn = fullBtn
        val settingsBtn = makeMenuChip("完整设置") {
            quickMenuOpen = false
            renderTopArea()
            runCatching {
                val i = Intent(this, MainActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                startActivity(i)
            }
        }

        val closeMenuBtn = makeMenuChip("✕") {
            quickMenuOpen = false
            renderTopArea()
        }

        listOf(
            schemeBtn, punctBtn, fullBtn,
            nmBtn, radBtn, layBtn, handBtn, symBtn, settingsBtn, closeMenuBtn
        ).forEach { row.addView(it) }
        return row
    }

    private fun cycleInputSchemeInKeyboard() {
        val h = nativeHandle
        if (h == 0L) return
        val expectedAcct = activeAccountKey ?: run {
            loadRuntimeConfig()
            return
        }
        val cycle = listOf(
            Triple("quanpin", "xiaohe", "全拼"),
            Triple("shuangpin", "xiaohe", "小鹤"),
            Triple("shuangpin", "ziranma", "自然码"),
            Triple("shuangpin", "sogou", "搜狗双拼"),
            Triple("shuangpin", "ms", "微软双拼"),
            Triple("shuangpin", "abc", "智能ABC"),
            Triple("shuangpin", "ziguang", "紫光"),
            Triple("shuangpin", "pyjj", "拼音加加"),
            Triple("shuangpin", "gb", "国标"),
        )
        XingYuCoreHolder.coreIo.execute {
            if (XingYuCoreHolder.accountSessionKey(h) != expectedAcct) return@execute
            val obj = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrNull() ?: return@execute
            val inp = obj.optJSONObject("input") ?: JSONObject().also { obj.put("input", it) }
            val curMode = inp.optString("input_mode", "quanpin")
            val curSp = inp.optString("shuangpin_scheme", "xiaohe")
            val idx = cycle.indexOfFirst { it.first == curMode && (curMode == "quanpin" || it.second == curSp) }.coerceAtLeast(0)
            val next = cycle[(idx + 1) % cycle.size]
            inp.put("input_mode", next.first)
            inp.put("shuangpin_scheme", next.second)
            if (runCatching { XingYuNative.updateSettingsJson(h, obj.toString()) == 1 }.getOrDefault(false)) {
                mainHandler.post {
                    if (serviceDestroyed || nativeHandle != h) return@post
                    loadRuntimeConfig()
                    refreshSnapshotFromNative()
                    if (currentBodyKind == PanelMode.LETTERS.name) updateLettersKeyboardDynamicLabels()
                    android.widget.Toast.makeText(this, "已切换为：${next.third}", android.widget.Toast.LENGTH_SHORT).show()
                }
            }
        }
    }

    private fun buildExpandedHeaderBar(): LinearLayout {
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            setPadding(dp(8), dp(2), dp(2), dp(2))
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }
        val seg = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(2), dp(2), dp(2), dp(2))
            layoutParams = LinearLayout.LayoutParams(0, dp(32), 1f).apply {
                marginEnd = dp(8)
            }
        }
        expandedSegContainer = seg
        expandedTabBtns.clear()
        listOf("词频", "词组", "单字").forEachIndexed { tabIdx, title ->
            val tabBtn = TextView(this).apply {
                text = title
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                gravity = Gravity.CENTER
                isSingleLine = true
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
                setOnClickListener {
                    performHaptic(it)
                    if (expandedFilterTab != tabIdx) {
                        expandedFilterTab = tabIdx
                        styleExpandedHeaderTabs()
                        rebuildBody()
                    }
                }
            }
            expandedTabBtns.add(tabBtn)
            seg.addView(tabBtn)
        }
        bar.addView(seg)

        val hairline = View(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(0.5f).coerceAtLeast(1), dp(20))
        }
        expandedHeaderHairline = hairline
        bar.addView(hairline)

        val collapseBtn = TextView(this).apply {
            text = "⌃"
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            gravity = Gravity.CENTER
            includeFontPadding = false
            setPadding(0, dp(4), 0, 0)
            layoutParams = LinearLayout.LayoutParams(dp(44), LinearLayout.LayoutParams.MATCH_PARENT)
            setOnClickListener {
                performHaptic(it)
                candidateGridExpanded = false
                renderTopArea()
                rebuildBody()
            }
        }
        expandedCollapseBtn = collapseBtn
        bar.addView(collapseBtn)
        styleExpandedHeaderTabs()
        return bar
    }

    private fun styleExpandedHeaderTabs() {
        val seg = expandedSegContainer ?: return
        val pillTrackBg = if (skin.isDark) {
            ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.12f)
        } else {
            ColorUtils.blendARGB(skin.panelBg, Color.parseColor("#94A3B8"), 0.22f)
        }
        applyRoundedBg(seg, pillTrackBg, Color.TRANSPARENT, 17f)
        val activeFill = if (skin.isDark) ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.26f) else Color.WHITE
        expandedTabBtns.forEachIndexed { idx, tv ->
            val sel = idx == expandedFilterTab
            tv.typeface = if (sel) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            tv.setTextColor(skin.textColor)
            applyRoundedBg(tv, if (sel) activeFill else Color.TRANSPARENT, Color.TRANSPARENT, 15f)
        }
    }

    private fun buildPredictionBar(): LinearLayout {
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
            setPadding(dp(4), 0, dp(2), 0)
        }
        val scroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            isFillViewport = true
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
        }
        predictionStrip = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        scroll.addView(predictionStrip)
        bar.addView(scroll)

        val pHairline = View(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(0.5f).coerceAtLeast(1), dp(22))
        }
        predictionHairline = pHairline
        bar.addView(pHairline)

        // Subtle borderless chevron-down hide button on top-right of prediction bar
        val hideBtn = TextView(this).apply {
            text = "⌄"
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            gravity = Gravity.CENTER
            includeFontPadding = false
            setPadding(0, 0, 0, dp(4))
            layoutParams = LinearLayout.LayoutParams(dp(44), LinearLayout.LayoutParams.MATCH_PARENT)
            setOnClickListener {
                performHaptic(it)
                requestHideSelf(0)
            }
        }
        predictionHideBtn = hideBtn
        bar.addView(hideBtn)
        return bar
    }

    private fun buildInlineAutofillBar(): LinearLayout {
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }
        val scroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            isHorizontalFadingEdgeEnabled = true
            setFadingEdgeLength(dp(14))
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
        }
        val strip = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(4), 0, dp(4), 0)
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        scroll.addView(strip)
        inlineAutofillScroll = scroll
        inlineAutofillStrip = strip
        bar.addView(scroll)

        val pinned = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            setPadding(dp(2), 0, dp(2), 0)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.MATCH_PARENT
            )
        }
        inlineAutofillPinnedSlot = pinned
        bar.addView(pinned)

        val hairline = View(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(0.5f).coerceAtLeast(1), dp(22))
        }
        inlineAutofillHairline = hairline
        bar.addView(hairline)

        val hideBtn = TextView(this).apply {
            text = "⌄"
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            gravity = Gravity.CENTER
            includeFontPadding = false
            contentDescription = "收起键盘"
            layoutParams = LinearLayout.LayoutParams(dp(44), LinearLayout.LayoutParams.MATCH_PARENT)
            setOnClickListener {
                performHaptic(it)
                requestHideSelf(0)
            }
        }
        inlineAutofillHideBtn = hideBtn
        bar.addView(hideBtn)
        return bar
    }

    private fun clearInlineAutofillSuggestions(refreshTop: Boolean) {
        inlineAutofillGen += 1L
        hasActiveInlineSuggestions = false
        inflatedInlineAutofillSlots.clear()
        inlineAutofillStrip?.removeAllViews()
        inlineAutofillPinnedSlot?.let {
            it.removeAllViews()
            it.visibility = View.GONE
        }
        inlineAutofillBar?.visibility = View.GONE
        if (refreshTop && ::topHeaderBar.isInitialized) {
            renderTopArea()
        }
    }

    private fun syncInlineAutofillViewsIntoBar() {
        val strip = inlineAutofillStrip ?: return
        val pinned = inlineAutofillPinnedSlot ?: return
        strip.removeAllViews()
        pinned.removeAllViews()
        var pinnedCount = 0
        var totalCount = 0
        for (entry in inflatedInlineAutofillSlots) {
            if (entry == null) continue
            val (isPinned, view) = entry
            (view.parent as? ViewGroup)?.removeView(view)
            // AF01: Preserve exact pixel dimensions supplied by InlineSuggestion.inflate() on the SurfaceView!
            // Overwriting width with WRAP_CONTENT can collapse InlineContentView to 0px inside HorizontalScrollView.
            val prevLp = view.layoutParams
            val w = prevLp?.width?.takeIf { it > 0 } ?: ViewGroup.LayoutParams.WRAP_CONTENT
            val h = prevLp?.height?.takeIf { it > 0 } ?: dp(36)
            val lp = LinearLayout.LayoutParams(w, h).apply {
                gravity = Gravity.CENTER_VERTICAL
                setMargins(dp(4), 0, dp(4), 0)
            }
            view.layoutParams = lp
            if (isPinned) {
                pinned.addView(view)
                pinnedCount += 1
            } else {
                strip.addView(view)
            }
            totalCount += 1
        }
        pinned.visibility = if (pinnedCount > 0) View.VISIBLE else View.GONE
        hasActiveInlineSuggestions = totalCount > 0
        inlineAutofillScroll?.scrollTo(0, 0)
    }

    @RequiresApi(Build.VERSION_CODES.R)
    override fun onCreateInlineSuggestionsRequest(uiExtras: Bundle): InlineSuggestionsRequest? {
        if (serviceDestroyed) return null
        return runCatching {
            val chipBg = if (skin.isDark) {
                ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.16f)
            } else {
                Color.WHITE
            }
            // AF04: Guarantee >= 4.5:1 WCAG AA contrast for BOTH title and subtitle against actual chipBg across all 13 skins!
            val titleColor = if (ColorUtils.calculateContrast(skin.textColor, chipBg) >= 4.5) {
                skin.textColor
            } else if (skin.isDark) {
                Color.WHITE
            } else {
                Color.parseColor("#0F172A")
            }
            val blendedSub = ColorUtils.blendARGB(skin.labelColor, titleColor, 0.55f)
            val subtitleColor = when {
                ColorUtils.calculateContrast(skin.labelColor, chipBg) >= 4.5 -> skin.labelColor
                ColorUtils.calculateContrast(blendedSub, chipBg) >= 4.5 -> blendedSub
                else -> titleColor
            }
            val chipIcon = Icon.createWithResource(this, R.drawable.bg_inline_autofill_chip)
                .setTint(chipBg)
            val stylesBuilder = UiVersions.newStylesBuilder()
            val chipStyle = InlineSuggestionUi.newStyleBuilder()
                .setSingleIconChipStyle(
                    ViewStyle.Builder()
                        .setBackground(chipIcon)
                        .setPadding(dp(8), dp(2), dp(8), dp(2))
                        .build()
                )
                .setChipStyle(
                    ViewStyle.Builder()
                        .setBackground(chipIcon)
                        .setPadding(dp(10), dp(2), dp(10), dp(2))
                        .build()
                )
                .setStartIconStyle(
                    ImageViewStyle.Builder()
                        .setLayoutMargin(0, 0, dp(4), 0)
                        .build()
                )
                .setTitleStyle(
                    TextViewStyle.Builder()
                        .setTextColor(titleColor)
                        .setTextSize(13.5f)
                        .build()
                )
                .setSubtitleStyle(
                    TextViewStyle.Builder()
                        .setTextColor(subtitleColor)
                        .setTextSize(11.5f)
                        .build()
                )
                .setEndIconStyle(
                    ImageViewStyle.Builder()
                        .setLayoutMargin(dp(4), 0, 0, 0)
                        .build()
                )
                .build()
            stylesBuilder.addStyle(chipStyle)
            val spec = InlinePresentationSpec.Builder(
                Size(dp(44), dp(32)),
                Size(dp(260), dp(38)),
            )
                .setStyle(stylesBuilder.build())
                .build()
            InlineSuggestionsRequest.Builder(listOf(spec))
                .setMaxSuggestionCount(6)
                .build()
        }.getOrNull()
    }

    @RequiresApi(Build.VERSION_CODES.R)
    override fun onInlineSuggestionsResponse(response: InlineSuggestionsResponse): Boolean {
        if (serviceDestroyed) return false
        val suggestions = response.inlineSuggestions.take(6)
        inlineAutofillGen += 1L
        val reqGen = inlineAutofillGen
        inflatedInlineAutofillSlots = MutableList(suggestions.size) { null }
        hasActiveInlineSuggestions = false
        inlineAutofillStrip?.removeAllViews()
        inlineAutofillPinnedSlot?.let {
            it.removeAllViews()
            it.visibility = View.GONE
        }
        // AF03: Always hide inlineAutofillBar & restore default top bar immediately on clearing,
        // so if every async inflate() fails or returns null the top bar never remains blank!
        inlineAutofillBar?.visibility = View.GONE
        if (::topHeaderBar.isInitialized) {
            renderTopArea()
        }
        if (suggestions.isEmpty()) {
            return true
        }
        val inflateSize = Size(ViewGroup.LayoutParams.WRAP_CONTENT, dp(36))
        suggestions.forEachIndexed { idx, suggestion ->
            val isPinned = runCatching { suggestion.info.isPinned }.getOrDefault(false)
            runCatching {
                suggestion.inflate(this, inflateSize, mainExecutor) { contentView ->
                    if (serviceDestroyed || reqGen != inlineAutofillGen) return@inflate
                    if (contentView != null && idx < inflatedInlineAutofillSlots.size) {
                        inflatedInlineAutofillSlots[idx] = isPinned to contentView
                        hasActiveInlineSuggestions = true
                        if (inlineAutofillBar != null) {
                            syncInlineAutofillViewsIntoBar()
                            if (::topHeaderBar.isInitialized) {
                                renderTopArea()
                            }
                        }
                    }
                }
            }
        }
        return true
    }

    private fun isClipSensitive(clip: android.content.ClipData?): Boolean {
        val extras = runCatching { clip?.description?.extras }.getOrNull() ?: return false
        // Support Android 8–12L official compat extra AND Android 13+ ClipDescription.EXTRA_IS_SENSITIVE
        if (runCatching { extras.getBoolean("android.content.extra.IS_SENSITIVE", false) }.getOrDefault(false)) {
            return true
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (runCatching { extras.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE, false) }.getOrDefault(false)) {
                return true
            }
        }
        return false
    }

    private fun sha256Text(raw: String): String {
        return runCatching {
            val md = java.security.MessageDigest.getInstance("SHA-256")
            md.update(raw.toByteArray(Charsets.UTF_8))
            md.digest().joinToString("") { "%02x".format(it) }
        }.getOrElse { "${raw.length}:${raw.hashCode()}" }
    }

    private fun computeClipKey(clip: android.content.ClipData, raw: String): String {
        val ts = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            runCatching { clip.description?.timestamp ?: 0L }.getOrDefault(0L)
        } else {
            0L
        }
        return "$ts:${raw.length}:${sha256Text(raw)}"
    }

    private fun readLiveSystemClipboard(): LiveClipSnapshot? {
        val cm = clipboardManagerRef ?: (getSystemService(CLIPBOARD_SERVICE) as? ClipboardManager).also {
            clipboardManagerRef = it
        } ?: return null
        val hasClip = runCatching { cm.hasPrimaryClip() }.getOrDefault(false)
        if (!hasClip) return null
        val clip = runCatching { cm.primaryClip }.getOrNull() ?: return null
        if (clip.itemCount <= 0) return null
        val raw = runCatching { clip.getItemAt(0)?.coerceToText(this)?.toString() }.getOrNull()
        if (raw.isNullOrEmpty()) return null
        val isSensitive = isClipSensitive(clip)
        return LiveClipSnapshot(
            text = raw,
            isSensitive = isSensitive,
            key = computeClipKey(clip, raw),
        )
    }

    private fun clearLiveClipboardCache() {
        freshClipPreview = null
        freshClipHasLiveSensitive = false
        freshClipSensitive = false
        freshClipKey = null
        freshClipRawHash = null
        freshClipTimeMs = 0L
        freshClipDismissed = true
        lastObservedPrimaryClipKey = null
        lastObservedPrimarySensitive = false
        // Preserve lastIngestedHistoryKey across transient empty/background reads so deleted items never resurrect.
    }

    private fun activeFreshClip(): ActiveFreshClip? {
        val key = freshClipKey ?: return null
        if (freshClipDismissed) return null
        if (SystemClock.uptimeMillis() - freshClipTimeMs > 180_000L) return null
        if (freshClipSensitive) {
            if (!freshClipHasLiveSensitive) return null
            return ActiveFreshClip(previewText = null, isSensitive = true, key = key)
        }
        val preview = freshClipPreview ?: return null
        if (preview.isEmpty()) return null
        return ActiveFreshClip(previewText = preview, isSensitive = false, key = key)
    }

    private fun safePrefixUtf16(s: String, maxUnits: Int): String {
        if (maxUnits <= 0 || s.isEmpty()) return ""
        if (s.length <= maxUnits) return s
        var end = maxUnits
        if (end > 0 && Character.isHighSurrogate(s[end - 1])) {
            end -= 1
        }
        return s.substring(0, end)
    }

    private fun singleLineClipPreview(raw: String, maxChars: Int = 14): String {
        val compact = raw.replace('\n', ' ').replace('\r', ' ').replace(Regex("\\s+"), " ").trim()
        if (compact.isEmpty()) return "(空白字符 ×${raw.length})"
        return if (compact.length <= maxChars) compact else safePrefixUtf16(compact, maxChars) + "…"
    }

    private fun recordClipboardHistoryIfAllowed(raw: String) {
        // Never silently truncate a pasted entry; bound in-memory history separately by entry/total size.
        val maxHistoryItemChars = 32_768
        val maxHistoryTotalChars = 131_072
        if (raw.length > maxHistoryItemChars) return
        clipboardHistory.remove(raw)
        clipboardHistory.addFirst(raw)
        while (clipboardHistory.size > 15) {
            clipboardHistory.removeLast()
        }
        var totalChars = clipboardHistory.sumOf { it.length }
        while (clipboardHistory.size > 1 && totalChars > maxHistoryTotalChars) {
            totalChars -= clipboardHistory.removeLast().length
        }
    }

    private fun captureSystemClipboard(markFresh: Boolean) {
        val live = readLiveSystemClipboard()
        if (live == null) {
            clearLiveClipboardCache()
            updateTopVoiceMicStyle()
            return
        }
        val keyChanged = live.key != lastObservedPrimaryClipKey
        val sensitiveChanged = live.isSensitive != lastObservedPrimarySensitive
        if (live.isSensitive) {
            // Purge matching plaintext from history immediately if marked sensitive
            clipboardHistory.removeAll { it == live.text }
            freshClipPreview = null
            freshClipRawHash = null
            freshClipHasLiveSensitive = true
            freshClipSensitive = true
            freshClipKey = live.key
            if (keyChanged || sensitiveChanged || markFresh) {
                freshClipTimeMs = SystemClock.uptimeMillis()
                freshClipDismissed = false
            }
        } else {
            freshClipHasLiveSensitive = false
            freshClipSensitive = false
            freshClipKey = live.key
            freshClipRawHash = sha256Text(live.text)
            // Keep only a tiny UTF-16-safe preview string for the chip; direct paste re-reads full verbatim clip
            freshClipPreview = singleLineClipPreview(live.text, 14)
            if (keyChanged || sensitiveChanged || markFresh) {
                freshClipTimeMs = SystemClock.uptimeMillis()
                freshClipDismissed = false
            }
            // AND-CLIP03: Only ingest on an actual new copy event (`markFresh`) or never-before-seen clip key.
            // User deleting/clearing history keeps `lastIngestedHistoryKey` so unchanged OS clips are never resurrected.
            if (markFresh || live.key != lastIngestedHistoryKey) {
                recordClipboardHistoryIfAllowed(live.text)
                lastIngestedHistoryKey = live.key
            }
        }
        lastObservedPrimaryClipKey = live.key
        lastObservedPrimarySensitive = live.isSensitive
        updateTopVoiceMicStyle()
    }

    private fun pasteVerifiedLiveClipboard(expectedKey: String? = null, fallbackToHistory: Boolean = false) {
        val live = readLiveSystemClipboard()
        if (live == null) {
            clearLiveClipboardCache()
            updateTopVoiceMicStyle()
            renderTopArea()
            if (panelMode == PanelMode.CLIPBOARD) rebuildBody()
            if (fallbackToHistory) {
                val hist = clipboardHistory.firstOrNull()
                if (!hist.isNullOrEmpty()) {
                    pasteClipboardText(hist)
                    return
                }
            }
            Toast.makeText(this, "系统剪贴板为空", Toast.LENGTH_SHORT).show()
            return
        }
        if (live.isSensitive) {
            clipboardHistory.removeAll { it == live.text }
            freshClipPreview = null
            freshClipRawHash = null
            freshClipHasLiveSensitive = true
            freshClipSensitive = true
            freshClipKey = live.key
            lastObservedPrimaryClipKey = live.key
            lastObservedPrimarySensitive = true
        }
        if (expectedKey != null && live.key != expectedKey) {
            captureSystemClipboard(markFresh = false)
            renderTopArea()
            if (panelMode == PanelMode.CLIPBOARD) rebuildBody()
            Toast.makeText(this, "系统剪贴板已变更", Toast.LENGTH_SHORT).show()
            return
        }
        pasteClipboardText(live.text)
    }

    private fun pasteClipboardText(text: String) {
        if (text.isEmpty()) return
        freshClipDismissed = true
        if (panelMode == PanelMode.CLIPBOARD) {
            panelMode = PanelMode.LETTERS
            rebuildBody()
        }
        commitDirectText(text)
        updateTopVoiceMicStyle()
        renderTopArea()
    }

    /** Single integrated bottom navigation chin bar packed cleanly between SystemUI ⌄ and ⌨:
     *  [ 中/英 | 繁 | 日 | 📋 | 🎤 | AI/⚙ ] — all borderless, zero extra row! */
    private fun buildBottomChinBar(): LinearLayout {
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(44),
            )
        }

        fun makeChinModeBtn(label: String, desc: String, onLongPress: (() -> Unit)? = null, onClick: () -> Unit): TextView {
            return TextView(this).apply {
                text = label
                contentDescription = desc
                gravity = Gravity.CENTER
                isClickable = true
                isFocusable = false
                background = null
                maxLines = 1
                includeFontPadding = false
                setPadding(dp(2), dp(2), dp(2), dp(2))
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
                setOnClickListener {
                    performHaptic(it)
                    onClick()
                }
                if (onLongPress != null) {
                    setOnLongClickListener {
                        performHaptic(it)
                        onLongPress()
                        true
                    }
                }
            }
        }

        val langBtn = makeChinModeBtn("中", "中英切换", onLongPress = {
            runCatching {
                (getSystemService(INPUT_METHOD_SERVICE) as? InputMethodManager)?.showInputMethodPicker()
            }
        }) {
            tapStatusLangBtn()
        }
        bottomLangModeBtn = langBtn
        bar.addView(langBtn)

        val twBtn = makeChinModeBtn("繁", "简繁切换") {
            tapStatusTwBtn()
        }
        bottomTwModeBtn = twBtn
        bar.addView(twBtn)

        val jaBtn = makeChinModeBtn("日", "日语切换", onLongPress = {
            if (!sensitiveField && currentSnapshot?.isJaMode == true && currentSnapshot?.isAsciiMode != true) {
                val nextJa = if (jaMobileLayout == "flick12") "romaji" else "flick12"
                switchJaMobileLayout(nextJa)
            }
        }) {
            tapStatusJaBtn()
        }
        bottomJaModeBtn = jaBtn
        bar.addView(jaBtn)

        val clipBtn = ImageView(this).apply {
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(6), dp(6), dp(6), dp(6))
            contentDescription = "剪贴板"
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
            setOnClickListener {
                performHaptic(it)
                quickMenuOpen = false
                candidateGridExpanded = false
                if (panelMode == PanelMode.CLIPBOARD) {
                    panelMode = PanelMode.LETTERS
                } else {
                    captureSystemClipboard(markFresh = false)
                    panelMode = PanelMode.CLIPBOARD
                }
                updateTopVoiceMicStyle()
                renderTopArea()
                rebuildBody()
            }
            setOnLongClickListener {
                performHaptic(it)
                pasteVerifiedLiveClipboard(expectedKey = null, fallbackToHistory = true)
                true
            }
        }
        bottomClipboardBtn = clipBtn
        bar.addView(clipBtn)

        val mic = ImageView(this).apply {
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(6), dp(6), dp(6), dp(6))
            contentDescription = "语音听写"
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
            setOnClickListener {
                if (!sensitiveField) {
                    performHaptic(it)
                    triggerVoiceDictationFromKeyboard()
                }
            }
            setOnLongClickListener {
                if (!sensitiveField && voiceBaseEnabled && voiceAiMixedEnabled) {
                    performHaptic(it)
                    voicePreferredTrack = if (voicePreferredTrack == "ai") "base" else "ai"
                    updateTopVoiceMicStyle()
                    val label = if (voicePreferredTrack == "ai") "AI 语音" else "基础离线"
                    Toast.makeText(this@XingYuImeService, "默认语音模式已切换：$label", Toast.LENGTH_SHORT).show()
                }
                true
            }
        }
        bottomVoiceMicBtn = mic
        bar.addView(mic)

        val aiOrCfg = KeyCapView(this).apply {
            centerIconSizeDp = 21.5f
            gravity = Gravity.CENTER
            isClickable = true
            isFocusable = false
            background = null
            maxLines = 1
            includeFontPadding = false
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
            setOnClickListener {
                performHaptic(it)
                if (isBottomKeyAiMode()) {
                    triggerAiMixedInput()
                } else {
                    if (inlineAccentTarget != null) {
                        inlineAccentTarget = null
                        accentPopupStrip.visibility = View.GONE
                    }
                    quickMenuOpen = !quickMenuOpen
                    renderTopArea()
                }
            }
            setOnLongClickListener {
                performHaptic(it)
                runCatching {
                    startActivity(Intent(this@XingYuImeService, MainActivity::class.java).apply {
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    })
                }
                true
            }
        }
        settingsToggleKeyBtn = aiOrCfg
        bar.addView(aiOrCfg)

        applyBottomChinGeometry()
        updateTopVoiceMicStyle()
        updateQuickMenuToggleStyle()
        return bar
    }

    private fun updateTopVoiceMicStyle() {
        applyBottomChinGeometry()
        val hideInner = voiceOverlayActive && !sensitiveField
        val iconTint = ColorUtils.setAlphaComponent(skin.textColor, if (skin.isDark) 205 else 185)
        val mutedTint = ColorUtils.setAlphaComponent(skin.textColor, if (skin.isDark) 135 else 125)
        val snap = currentSnapshot
        val isEn = sensitiveField || (snap?.isAsciiMode == true)
        val isJa = !isEn && (snap?.isJaMode == true)
        val isTw = !isEn && !isJa && (snap?.isTraditional == true)
        val isCn = !isEn && !isJa

        bottomLangModeBtn?.let { btn ->
            btn.visibility = when {
                sensitiveField -> View.GONE
                hideInner -> View.INVISIBLE
                else -> View.VISIBLE
            }
            val want = when {
                isEn -> "英"
                snap?.modeBadge == "名" -> "名"
                snap?.modeBadge == "拆" -> "拆"
                else -> "中"
            }
            if (!btn.text.contentEquals(want)) btn.text = want
            btn.typeface = if (isCn || isEn) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            btn.setTextColor(if (isCn) skin.accentColor else iconTint)
        }
        bottomTwModeBtn?.let { btn ->
            btn.visibility = when {
                sensitiveField -> View.GONE
                hideInner -> View.INVISIBLE
                else -> View.VISIBLE
            }
            btn.typeface = if (isTw) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            btn.setTextColor(if (isTw) skin.accentColor else mutedTint)
        }
        bottomJaModeBtn?.let { btn ->
            btn.visibility = when {
                sensitiveField -> View.GONE
                hideInner -> View.INVISIBLE
                else -> View.VISIBLE
            }
            btn.typeface = if (isJa) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            btn.setTextColor(if (isJa) skin.accentColor else mutedTint)
        }
        bottomClipboardBtn?.let { btn ->
            btn.visibility = if (hideInner) View.INVISIBLE else View.VISIBLE
            val activeClip = panelMode == PanelMode.CLIPBOARD
            val hasFresh = activeFreshClip() != null
            btn.setImageDrawable(
                ClipboardIconDrawable(
                    strokeColor = if (activeClip) skin.accentColor else iconTint,
                    dotColor = if (hasFresh && !activeClip) skin.accentColor else null,
                )
            )
        }
        val showMic = !sensitiveField && (voiceBaseEnabled || voiceAiMixedEnabled)
        bottomVoiceMicBtn?.let { mic ->
            mic.visibility = when {
                !showMic -> View.GONE
                hideInner -> View.INVISIBLE
                else -> View.VISIBLE
            }
            val showAiDot = voiceAiMixedEnabled && (voicePreferredTrack == "ai" || !voiceBaseEnabled)
            mic.setImageDrawable(MicIconDrawable(iconTint, if (showAiDot) skin.accentColor else null))
        }
        settingsToggleKeyBtn?.visibility = if (hideInner) View.INVISIBLE else View.VISIBLE
        predictionHideBtn?.visibility = View.VISIBLE
    }

    /** Embedded Dictation Top Header Bar (replaces topHeaderBar in-place during dictation — ZERO floating capsule!). */
    private fun buildVoiceOverlayBar(): LinearLayout {
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            setPadding(dp(10), dp(2), dp(8), dp(2))
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            )
        }

        val seg = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(2), dp(2), dp(2), dp(2))
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(30),
            )
        }
        voiceSegContainer = seg

        val baseBtn = TextView(this).apply {
            text = "基础·中"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            gravity = Gravity.CENTER
            isSingleLine = true
            setPadding(dp(10), 0, dp(10), 0)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.MATCH_PARENT,
            )
            setOnClickListener {
                if (!voiceTranscribing && voiceBaseEnabled && voiceActiveTrack != "base") {
                    performHaptic(it)
                    switchAndroidVoiceTrackInSession("base")
                }
            }
        }
        voiceBaseSegBtn = baseBtn
        seg.addView(baseBtn)

        val aiBtn = TextView(this).apply {
            text = "AI 语音"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            gravity = Gravity.CENTER
            isSingleLine = true
            setPadding(dp(10), 0, dp(10), 0)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.MATCH_PARENT,
            )
            setOnClickListener {
                if (!voiceTranscribing && voiceAiMixedEnabled && voiceActiveTrack != "ai") {
                    if (voiceAiModelId == "ai_custom_api" && XingYuCoreHolder.voiceRemoteRevokedPending) {
                        Toast.makeText(this@XingYuImeService, "语音配置正在保存，请稍候", Toast.LENGTH_SHORT).show()
                        return@setOnClickListener
                    }
                    performHaptic(it)
                    switchAndroidVoiceTrackInSession("ai")
                }
            }
        }
        voiceAiSegBtn = aiBtn
        seg.addView(aiBtn)
        bar.addView(seg)

        bar.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(0, 1, 1f)
        })

        val varBtn = TextView(this).apply {
            text = "自动 ▾"
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            gravity = Gravity.CENTER
            isSingleLine = true
            setPadding(dp(9), 0, dp(9), 0)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(28),
            ).apply { marginEnd = dp(6) }
            setOnClickListener {
                if (!voiceTranscribing) {
                    performHaptic(it)
                    val next = when (voiceMandarinVariant) {
                        "auto" -> "zh_cn"
                        "zh_cn" -> "zh_tw"
                        else -> "auto"
                    }
                    voiceMandarinVariant = next
                    // R409: Pure in-memory JNI update synchronously eliminates stale queued executor tasks!
                    runCatching {
                        val resp = JSONObject(XingYuNative.voiceSetVariantOverrideJson(next))
                        voiceLastSettingsGen = resp.optLong("settings_gen", voiceLastSettingsGen)
                    }
                    styleVoiceDictationHeader()
                }
            }
        }
        voiceVariantBtn = varBtn
        bar.addView(varBtn)

        val cancelBtn = ImageView(this).apply {
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(5), dp(5), dp(5), dp(5))
            contentDescription = "取消语音听写"
            layoutParams = LinearLayout.LayoutParams(dp(30), dp(30))
            setOnClickListener {
                performHaptic(it)
                cancelVoiceOverlay()
            }
        }
        voiceCancelTopBtn = cancelBtn
        bar.addView(cancelBtn)
        styleVoiceDictationHeader()
        return bar
    }

    private fun styleVoiceDictationHeader() {
        val seg = voiceSegContainer ?: return
        val trackBg = if (skin.isDark) {
            ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.12f)
        } else {
            ColorUtils.blendARGB(skin.panelBg, Color.parseColor("#94A3B8"), 0.24f)
        }
        val activeFill = if (skin.isDark) ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.24f) else Color.WHITE
        applyRoundedBg(seg, trackBg, Color.TRANSPARENT, 10f)

        val snap = currentSnapshot
        val baseLabel = when {
            snap?.isJaMode == true -> "基础·日"
            snap?.isAsciiMode == true -> "基础·EN"
            snap?.isTraditional == true -> "基础·臺"
            else -> "基础·中"
        }
        voiceBaseSegBtn?.let { b ->
            b.text = baseLabel
            b.visibility = if (voiceBaseEnabled) View.VISIBLE else View.GONE
            val sel = voiceActiveTrack != "ai"
            b.typeface = if (sel) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            b.setTextColor(if (sel) skin.accentColor else ColorUtils.setAlphaComponent(skin.textColor, 185))
            applyRoundedBg(b, if (sel) activeFill else Color.TRANSPARENT, Color.TRANSPARENT, 8f)
        }
        voiceAiSegBtn?.let { b ->
            b.visibility = if (voiceAiMixedEnabled) View.VISIBLE else View.GONE
            val sel = voiceActiveTrack == "ai"
            b.typeface = if (sel) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            b.setTextColor(if (sel) skin.accentColor else ColorUtils.setAlphaComponent(skin.textColor, 185))
            applyRoundedBg(b, if (sel) activeFill else Color.TRANSPARENT, Color.TRANSPARENT, 8f)
        }
        voiceVariantBtn?.let { vb ->
            vb.text = when (voiceMandarinVariant) {
                "zh_cn" -> "简 ▾"
                "zh_tw" -> "臺 ▾"
                else -> "自动 ▾"
            }
            vb.setTextColor(skin.textColor)
            val vFill = if (skin.isDark) ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.14f) else Color.WHITE
            val vStroke = ColorUtils.setAlphaComponent(skin.panelBorder, 180)
            applyRoundedBg(vb, vFill, vStroke, 8f)
        }
        voiceCancelTopBtn?.setImageDrawable(
            CloseIconDrawable(ColorUtils.setAlphaComponent(skin.textColor, 200))
        )
    }

    /** Embedded Native Dictation Body (replaces key grid seamlessly in-place — ZERO floating capsule, ZERO height jump!). */
    private fun buildVoiceDictationBody(): View {
        // V20: Preserve exact measured landscape/portrait keyboard height (compact layout when < 215dp avoids 22dp jump!).
        val targetH = (if (lastKeyboardTotalHeightPx > 0) lastKeyboardTotalHeightPx else dp(248))
            .coerceAtLeast(dp(168))
        val compact = targetH < dp(215)
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(dp(16), if (compact) dp(8) else dp(14), dp(16), if (compact) dp(8) else dp(12))
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                targetH,
            )
        }

        // Top flexible spacer
        root.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(1, 0, if (compact) 0.5f else 1f)
        })

        // Centered waveform stage card
        val stageBg = if (skin.isDark) ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.08f) else Color.WHITE
        val stageStroke = ColorUtils.setAlphaComponent(skin.accentColor, if (skin.isDark) 95 else 68)
        val waveStage = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(258), if (compact) dp(42) else dp(58)).apply {
                bottomMargin = if (compact) dp(6) else dp(12)
            }
            applyRoundedBg(this, stageBg, stageStroke, if (compact) 12f else 16f)
            setPadding(dp(14), if (compact) dp(5) else dp(8), dp(14), if (compact) dp(5) else dp(8))
        }
        val wave = VoiceWaveView(this).apply {
            setAccentColor(skin.accentColor)
            setTranscribing(voiceTranscribing)
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            )
        }
        voiceWaveView = wave
        waveStage.addView(wave)
        root.addView(waveStage)

        // Status row (live blue dot / spinner + timer/status)
        val statusRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply { bottomMargin = if (compact) dp(2) else dp(5) }
        }
        val liveDot = View(this).apply {
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(skin.accentColor)
            }
            visibility = if (voiceTranscribing) View.GONE else View.VISIBLE
            layoutParams = LinearLayout.LayoutParams(dp(8), dp(8)).apply { marginEnd = dp(7) }
        }
        voiceLiveDot = liveDot
        statusRow.addView(liveDot)

        val spin = ProgressBar(this).apply {
            isIndeterminate = true
            indeterminateTintList = ColorStateList.valueOf(skin.accentColor)
            visibility = if (voiceTranscribing) View.VISIBLE else View.GONE
            layoutParams = LinearLayout.LayoutParams(dp(16), dp(16)).apply { marginEnd = dp(7) }
        }
        voiceSpinner = spin
        statusRow.addView(spin)

        val statusTv = TextView(this).apply {
            text = if (voiceTranscribing) "正在识别转写…" else "正在聆听 · 0.0s"
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (compact) 13f else 14f)
            setTextColor(skin.textColor)
        }
        voiceStatusLabel = statusTv
        statusRow.addView(statusTv)
        root.addView(statusRow)

        val subTv = TextView(this).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (compact) 11f else 12f)
            setTextColor(ColorUtils.setAlphaComponent(skin.textColor, 155))
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
        }
        voiceSubLabel = subTv
        root.addView(subTv)

        // Bottom flexible spacer
        root.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(1, 0, if (compact) 0.55f else 1.15f)
        })

        // Bottom action row: [ ⌨ 返回键盘 ]   [ ✓ 完成并上屏 ]   [ ⌫ 退格 ]
        val btnH = if (compact) dp(36) else dp(42)
        val commitH = if (compact) dp(38) else dp(44)
        val actionRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                commitH + dp(2),
            )
        }
        val specialBg = if (skin.isDark) {
            ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.16f)
        } else {
            ColorUtils.blendARGB(skin.panelBg, Color.parseColor("#94A3B8"), 0.28f)
        }
        val iconColor = skin.textColor

        val kbBackBtn = ImageView(this).apply {
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(10), if (compact) dp(7) else dp(9), dp(10), if (compact) dp(7) else dp(9))
            setImageDrawable(KeyboardIconDrawable(iconColor))
            contentDescription = "返回键盘"
            applyRoundedBg(this, specialBg, Color.TRANSPARENT, 11f)
            layoutParams = LinearLayout.LayoutParams(dp(46), btnH)
            setOnClickListener {
                performHaptic(it)
                cancelVoiceOverlay()
            }
        }
        actionRow.addView(kbBackBtn)

        actionRow.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(0, 1, 1f)
        })

        val commitBtn = TextView(this).apply {
            text = if (voiceTranscribing) "识别中…" else "✓ 完成并上屏"
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (compact) 13.5f else 14.5f)
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
            setPadding(dp(26), 0, dp(26), 0)
            applyRoundedBg(this, skin.accentColor, Color.TRANSPARENT, if (compact) 19f else 22f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                commitH,
            )
            isEnabled = !voiceTranscribing
            alpha = if (voiceTranscribing) 0.65f else 1.0f
            setOnClickListener {
                performHaptic(it)
                stopVoiceAndCommit()
            }
        }
        voiceCommitBtn = commitBtn
        actionRow.addView(commitBtn)

        actionRow.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(0, 1, 1f)
        })

        val bsBtn = TextView(this).apply {
            text = "⌫"
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (compact) 16.5f else 18f)
            setTextColor(iconColor)
            gravity = Gravity.CENTER
            applyRoundedBg(this, specialBg, Color.TRANSPARENT, 11f)
            layoutParams = LinearLayout.LayoutParams(dp(46), btnH)
            setOnClickListener {
                performHaptic(it)
                performBackspace(isRepeat = false)
            }
        }
        actionRow.addView(bsBtn)

        root.addView(actionRow)
        updateVoiceBodyLabels()
        return root
    }

    private fun updateVoiceBodyLabels() {
        val isAi = voiceActiveTrack == "ai"
        voiceSubLabel?.text = if (isAi) {
            "局域网中继 / 远程语音接口"
        } else {
            "内置中、英、日离线识别"
        }
    }

    /** R203: When switching across local <-> remote boundary during active recording, discard old audio & restart capture cleanly! */
    private fun switchAndroidVoiceTrackInSession(nextTrack: String) {
        if (nextTrack == "ai") {
            if (voiceAiModelId != "ai_custom_api") {
                Toast.makeText(
                    this,
                    "请先在「设置 → AI 与语音」中配置局域网中继或远程语音接口",
                    Toast.LENGTH_SHORT,
                ).show()
                return
            }
            if (XingYuCoreHolder.voiceRemoteRevokedPending) {
                Toast.makeText(this, "语音配置正在保存，请稍候", Toast.LENGTH_SHORT).show()
                return
            }
        }
        val wasRemote = (voiceActiveTrack == "ai" && voiceBoundAiModelId == "ai_custom_api")
        val willBeRemote = (nextTrack == "ai" && voiceAiModelId == "ai_custom_api")
        voiceActiveTrack = nextTrack
        voicePreferredTrack = nextTrack
        voiceBoundAiModelId = voiceAiModelId
        voiceBoundCustomApiUrl = voiceCustomApiUrl
        if (voiceOverlayActive && !voiceTranscribing && wasRemote != willBeRemote) {
            val myVoiceGen = ++voiceSessionGen
            AndroidVoiceEngine.cancelRecording()
            voiceWaveView?.resetIdle()
            voiceStatusLabel?.text = "正在聆听 · 0.0s"
            val res = AndroidVoiceEngine.startRecording(
                onLevel = { level, durMs ->
                    mainHandler.post {
                        if (serviceDestroyed || voiceSessionGen != myVoiceGen || !voiceOverlayActive || voiceTranscribing) return@post
                        voiceWaveView?.pushLevel(level)
                        voiceStatusLabel?.text = String.format("正在聆听 · %.1fs", durMs / 1000.0)
                    }
                },
                onAutoStop = { reason, reachedLimit ->
                    mainHandler.post {
                        if (serviceDestroyed || voiceSessionGen != myVoiceGen || !voiceOverlayActive) return@post
                        if (reachedLimit) {
                            stopVoiceAndCommit()
                        } else {
                            cancelVoiceOverlay()
                            Toast.makeText(this, reason, Toast.LENGTH_SHORT).show()
                        }
                    }
                },
            )
            if (res.isFailure) {
                cancelVoiceOverlay()
                Toast.makeText(this, "切换语音模式失败：${res.exceptionOrNull()?.message ?: "请检查麦克风权限"}", Toast.LENGTH_SHORT).show()
                return
            }
        }
        styleVoiceDictationHeader()
        updateVoiceBodyLabels()
    }

    private fun triggerVoiceDictationFromKeyboard() {
        if (sensitiveField || voiceTranscribing) return
        if (voiceOverlayActive) {
            stopVoiceAndCommit()
            return
        }
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            Toast.makeText(this, "请先在「设置 → AI 与语音」中授予麦克风权限", Toast.LENGTH_SHORT).show()
            runCatching {
                startActivity(Intent(this, MainActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                })
            }
            return
        }
        if (!voiceBaseEnabled && !voiceAiMixedEnabled) {
            Toast.makeText(this, "请先在「设置 → AI 与语音」中启用语音听写", Toast.LENGTH_SHORT).show()
            runCatching {
                startActivity(Intent(this, MainActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                })
            }
            return
        }
        voiceActiveTrack = when {
            voicePreferredTrack == "ai" && voiceAiMixedEnabled -> "ai"
            voicePreferredTrack == "base" && voiceBaseEnabled -> "base"
            voiceAiMixedEnabled -> "ai"
            else -> "base"
        }
        // Mobile Voice Policy: Track B on Android exclusively uses LAN Relay / Remote ASR API (`ai_custom_api`).
        if (voiceActiveTrack == "ai" && voiceAiModelId != "ai_custom_api") {
            Toast.makeText(
                this,
                "请先在「设置 → AI 与语音」中配置局域网中继或远程语音接口",
                Toast.LENGTH_SHORT,
            ).show()
            return
        }
        // R304: Immediately block remote AI voice start while a revocation/URL-change save is queued!
        if (voiceActiveTrack == "ai" && voiceAiModelId == "ai_custom_api" && XingYuCoreHolder.voiceRemoteRevokedPending) {
            Toast.makeText(this, "语音配置正在保存，请稍后再试", Toast.LENGTH_SHORT).show()
            return
        }
        // Capture current keyboard body height before swapping in-place for ZERO layout jump!
        val curBodyH = if (::keyboardBodySlot.isInitialized) keyboardBodySlot.height else 0
        if (curBodyH > dp(120)) {
            lastKeyboardTotalHeightPx = curBodyH
        }
        // N04: Bind target AI model + custom API URL snapshot AT RECORDING START!
        voiceBoundAiModelId = voiceAiModelId
        voiceBoundCustomApiUrl = voiceCustomApiUrl
        val myVoiceGen = ++voiceSessionGen
        val res = AndroidVoiceEngine.startRecording(
            onLevel = { level, durMs ->
                mainHandler.post {
                    if (serviceDestroyed || voiceSessionGen != myVoiceGen || !voiceOverlayActive || voiceTranscribing) return@post
                    voiceWaveView?.pushLevel(level)
                    voiceStatusLabel?.text = String.format("正在聆听 · %.1fs", durMs / 1000.0)
                }
            },
            onAutoStop = { reason, reachedLimit ->
                mainHandler.post {
                    if (serviceDestroyed || voiceSessionGen != myVoiceGen || !voiceOverlayActive) return@post
                    if (reachedLimit) {
                        stopVoiceAndCommit()
                    } else {
                        cancelVoiceOverlay()
                        Toast.makeText(this, reason, Toast.LENGTH_SHORT).show()
                    }
                }
            },
        )
        if (res.isFailure) {
            voiceSessionGen += 1L
            Toast.makeText(this, "启动麦克风失败：${res.exceptionOrNull()?.message ?: "请检查权限"}", Toast.LENGTH_SHORT).show()
            return
        }
        voiceOverlayActive = true
        updateTopVoiceMicStyle()
        styleVoiceDictationHeader()
        renderTopArea()
        rebuildBody()
    }

    private fun cancelVoiceOverlay() {
        val wasActive = voiceOverlayActive || voiceTranscribing
        voiceSessionGen += 1L
        AndroidVoiceEngine.cancelRecording()
        voiceOverlayActive = false
        voiceTranscribing = false
        voiceWaveView?.resetIdle()
        updateTopVoiceMicStyle()
        renderTopArea()
        if (wasActive || currentBodyKind == "VOICE_DICTATION") {
            rebuildBody()
        }
    }

    private fun stopVoiceAndCommit() {
        if (!voiceOverlayActive || voiceTranscribing) return
        val h = nativeHandle
        if (h == 0L) {
            cancelVoiceOverlay()
            return
        }
        voiceTranscribing = true
        voiceWaveView?.setTranscribing(true)
        voiceLiveDot?.visibility = View.GONE
        voiceSpinner?.visibility = View.VISIBLE
        val isRemote = voiceActiveTrack == "ai" && voiceBoundAiModelId == "ai_custom_api"
        voiceStatusLabel?.text = if (isRemote) "正在通过远程接口识别…" else "正在本地识别…"
        voiceCommitBtn?.let { btn ->
            btn.text = "识别中…"
            btn.isEnabled = false
            btn.alpha = 0.65f
        }
        val pcm16 = AndroidVoiceEngine.stopAndCollectPcm16()
        val track = voiceActiveTrack
        val snap = currentSnapshot
        val langHint = when {
            snap?.isJaMode == true -> "ja"
            snap?.isAsciiMode == true -> "en"
            else -> "zh"
        }
        val isTw = snap?.isTraditional == true
        // N04 + R304: Use the target snapshot bound at recording start, never post-start live settings!
        val aiMid = voiceBoundAiModelId
        val boundApiUrl = voiceBoundCustomApiUrl
        if (track == "ai" && aiMid == "ai_custom_api" && XingYuCoreHolder.voiceRemoteRevokedPending) {
            cancelVoiceOverlay()
            Toast.makeText(this, "语音配置已变更，已取消上传旧录音", Toast.LENGTH_SHORT).show()
            return
        }
        val dataDir = XingYuCoreHolder.dataDir(this)
        val boundSessionGen = inputSessionGen
        val boundVoiceGen = voiceSessionGen

        voiceExecutor.execute {
            // N04: Check cancellation BEFORE starting inference or network upload!
            if (serviceDestroyed || voiceSessionGen != boundVoiceGen) return@execute
            val res = AndroidVoiceEngine.transcribe(
                dataDir = dataDir,
                nativeHandle = h,
                pcm16 = pcm16,
                track = track,
                activeLangHint = langHint,
                isTraditional = isTw,
                aiModelId = aiMid,
                expectedCustomApiUrl = boundApiUrl,
                isCancelled = { serviceDestroyed || voiceSessionGen != boundVoiceGen },
            )
            mainHandler.post {
                // A05: Verify BOTH service lifecycle AND voiceSessionGen BEFORE mutating overlay UI or committing!
                if (serviceDestroyed || voiceSessionGen != boundVoiceGen) return@post
                voiceOverlayActive = false
                voiceTranscribing = false
                updateTopVoiceMicStyle()
                renderTopArea()
                rebuildBody()
                if (inputSessionGen != boundSessionGen || sensitiveField) return@post
                if (res.ok && res.text.isNotEmpty()) {
                    // N06: Reuse commitDirectText so any active composing preedit & core state are flushed cleanly first!
                    commitDirectText(res.text)
                } else {
                    Toast.makeText(
                        this,
                        res.error.ifBlank { "未识别到清晰语音" },
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            }
        }
    }

    private fun switchMobileLayout(nextLayout: String) {
        if (mobileLayout == nextLayout) return
        val h = nativeHandle
        if (h == 0L) return
        // AND02 / AND03 / AND13b: Capture non-null activeAccountKey before enqueuing and re-verify on coreIo!
        val expectedAcct = activeAccountKey
        if (expectedAcct == null) {
            loadRuntimeConfig()
            return
        }
        val reqGen = ++mobileLayoutGen
        val boundSessionGen = inputSessionGen
        XingYuCoreHolder.coreIo.execute {
            val liveAcct = XingYuCoreHolder.accountSessionKey(h)
            if (liveAcct == null || liveAcct != expectedAcct) {
                mainHandler.post {
                    if (serviceDestroyed || nativeHandle != h) return@post
                    loadRuntimeConfig()
                    refreshSnapshotFromNative()
                    rebuildBody()
                }
                return@execute
            }
            val ok = runCatching {
                val obj = JSONObject(XingYuNative.getSettingsJson(h))
                val inp = obj.optJSONObject("input") ?: JSONObject().also { obj.put("input", it) }
                inp.put("mobile_layout", nextLayout)
                XingYuNative.updateSettingsJson(h, obj.toString()) == 1
            }.getOrDefault(false)
            val freshSettings = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrNull()
            val snapRaw = runCatching { XingYuNative.getSnapshotJson(h) }.getOrNull()
            mainHandler.post {
                if (serviceDestroyed || nativeHandle != h || mobileLayoutGen != reqGen) return@post
                if (inputSessionGen != boundSessionGen) {
                    // AND02/03: Session changed while async toggle ran — resync current session config, toolbar & body cleanly!
                    loadRuntimeConfig()
                    refreshSnapshotFromNative()
                    rebuildBody()
                    return@post
                }
                freshSettings?.optJSONObject("input")?.let { inp ->
                    mobileLayout = inp.optString("mobile_layout", mobileLayout)
                    oneHandedMode = inp.optString("one_handed_mode", oneHandedMode)
                }
                if (ok && mobileLayout == nextLayout) {
                    panelMode = PanelMode.LETTERS
                    candidateGridExpanded = false
                }
                if (snapRaw != null) {
                    val res = XingYuCoreHolder.parseKeyResult(snapRaw)
                    if (res.snapshot != null && (res.revision == 0L || res.revision >= currentRevision)) {
                        currentSnapshot = res.snapshot
                        if (res.revision > 0L) currentRevision = res.revision
                    }
                }
                renderTopArea()
                rebuildBody()
            }
        }
    }

    private fun switchOneHandedMode(nextMode: String) {
        if (oneHandedMode == nextMode) return
        val h = nativeHandle
        if (h == 0L) return
        // AND02 / AND03 / AND13b: Capture non-null activeAccountKey before enqueuing and re-verify on coreIo!
        val expectedAcct = activeAccountKey
        if (expectedAcct == null) {
            loadRuntimeConfig()
            return
        }
        val reqGen = ++oneHandedGen
        val boundSessionGen = inputSessionGen
        XingYuCoreHolder.coreIo.execute {
            val liveAcct = XingYuCoreHolder.accountSessionKey(h)
            if (liveAcct == null || liveAcct != expectedAcct) {
                mainHandler.post {
                    if (serviceDestroyed || nativeHandle != h) return@post
                    loadRuntimeConfig()
                    refreshSnapshotFromNative()
                    rebuildBody()
                }
                return@execute
            }
            val ok = runCatching {
                val obj = JSONObject(XingYuNative.getSettingsJson(h))
                val inp = obj.optJSONObject("input") ?: JSONObject().also { obj.put("input", it) }
                inp.put("one_handed_mode", nextMode)
                XingYuNative.updateSettingsJson(h, obj.toString()) == 1
            }.getOrDefault(false)
            val freshSettings = runCatching { JSONObject(XingYuNative.getSettingsJson(h)) }.getOrNull()
            val snapRaw = runCatching { XingYuNative.getSnapshotJson(h) }.getOrNull()
            mainHandler.post {
                if (serviceDestroyed || nativeHandle != h || oneHandedGen != reqGen) return@post
                if (inputSessionGen != boundSessionGen) {
                    // AND02/03: Session changed while async toggle ran — resync current session config, toolbar & body cleanly!
                    loadRuntimeConfig()
                    refreshSnapshotFromNative()
                    rebuildBody()
                    return@post
                }
                freshSettings?.optJSONObject("input")?.let { inp ->
                    mobileLayout = inp.optString("mobile_layout", mobileLayout)
                    oneHandedMode = inp.optString("one_handed_mode", oneHandedMode)
                }
                if (snapRaw != null) {
                    val res = XingYuCoreHolder.parseKeyResult(snapRaw)
                    if (res.snapshot != null && (res.revision == 0L || res.revision >= currentRevision)) {
                        currentSnapshot = res.snapshot
                        if (res.revision > 0L) currentRevision = res.revision
                    }
                }
                renderTopArea()
                rebuildBody()
            }
        }
    }

    private fun clearPredictionsAction() {
        val h = nativeHandle
        if (h == 0L) return
        val expectedAcct = activeAccountKey
        if (expectedAcct == null) {
            loadRuntimeConfig()
            return
        }
        // AND13b: Pass "acct:<expected>" so Rust core atomically verifies active account inside core lock!
        val raw = runCatching {
            XingYuNative.candidateAction(h, "clear_predictions", "", "", "", 1, "acct:$expectedAcct")
        }.getOrNull() ?: return
        val replyObj = runCatching { JSONObject(raw) }.getOrNull()
        if (replyObj?.optBoolean("ok", false) != true) {
            if (replyObj?.optString("error") == "account_mismatch") loadRuntimeConfig()
            return
        }
        val res = XingYuCoreHolder.parseKeyResult(raw)
        if (res.snapshot != null) {
            currentSnapshot = res.snapshot
            if (res.revision > 0L) currentRevision = res.revision
            renderTopArea()
        }
    }

    // AND10: Track expected selection after commit across both collapsed cursors and selection replacements,
    // supporting queued consecutive commits cleanly!
    private fun enqueueExpectedCommitSel(commitLen: Int): Boolean {
        val baseSel = if (expectedSelfCommitSels.isNotEmpty()) {
            expectedSelfCommitSels.last()
        } else if (activeInlineComposing.isNotEmpty() && activeInlineComposingStart >= 0) {
            activeInlineComposingStart
        } else if (lastKnownSelStart >= 0 && lastKnownSelEnd >= 0) {
            (minOf(lastKnownSelStart, lastKnownSelEnd) - activeInlineComposing.length).coerceAtLeast(0)
        } else {
            -1
        }
        if (baseSel < 0) return false
        // AND10: Retain all unconfirmed commit positions in this burst until matched or cleared by session reset!
        expectedSelfCommitSels.addLast(baseSel + commitLen)
        return true
    }

    private fun commitPredictionWord(
        word: String,
        boundSessionGen: Long,
        boundRev: Long,
        isStarter: Boolean = false
    ) {
        // AND05 + F02: Validate in Rust core FIRST (atomic expected_rev + idle + active/starter allowlist) BEFORE committing!
        val h = nativeHandle
        val snap = currentSnapshot
        val predAllowed = if (snap == null) {
            false
        } else if (isStarter) {
            snap.nextWordPredictions.isEmpty() && !snap.isAsciiMode
        } else {
            snap.nextWordPredictions.contains(word)
        }
        if (h == 0L ||
            word.isEmpty() ||
            sensitiveField ||
            inputSessionGen != boundSessionGen ||
            currentRevision != boundRev ||
            snap == null ||
            snap.isComposing ||
            !predAllowed
        ) {
            return
        }
        val expectedAcct = activeAccountKey
        if (expectedAcct == null) {
            loadRuntimeConfig()
            return
        }
        val schemaId = snap.schemaId
        // AND13b: Pass "acct:<expected>" so Rust core atomically verifies active account inside core lock!
        val raw = runCatching {
            XingYuNative.candidateAction(h, "predict_commit", schemaId, "rev:$boundRev", word, 1, "acct:$expectedAcct")
        }.getOrNull() ?: return
        val replyObj = runCatching { JSONObject(raw) }.getOrNull()
        val ok = replyObj?.optBoolean("ok", false) == true
        val res = XingYuCoreHolder.parseKeyResult(raw)
        if (!ok || inputSessionGen != boundSessionGen) {
            if (replyObj?.optString("error") == "account_mismatch") {
                loadRuntimeConfig()
                refreshSnapshotFromNative()
                return
            }
            if (res.snapshot != null && (res.revision == 0L || res.revision >= currentRevision)) {
                currentSnapshot = res.snapshot
                if (res.revision > 0L) currentRevision = res.revision
                renderTopArea()
            }
            return
        }
        lastEnSpaceMs = 0L
        lastEnSpacePos = -1
        lastEnSpaceContext = null
        expectedSelfSpaceSel = -1
        if (!ensureHostComposingReleased()) {
            clearPredictionsAction()
            refreshSnapshotFromNative()
            return
        }
        val outText = if (snap.isAsciiMode) "$word " else word
        val pushed = enqueueExpectedCommitSel(outText.length)
        val committed = safeIc { it.commitText(outText, 1) } == true
        if (!committed) {
            if (pushed && expectedSelfCommitSels.isNotEmpty()) expectedSelfCommitSels.removeLast()
            // AND05: Editor rejected commitText after Rust advanced — clear stale predictions & resync UI snapshot!
            clearPredictionsAction()
            refreshSnapshotFromNative()
            return
        }
        if (snap.isAsciiMode) armEnSmartTrailingSpace() else clearEnSmartTrailingSpace()
        activeInlineComposing = ""
        activeInlineComposingStart = -1
        commitsSinceFlush += 1
        if (commitsSinceFlush >= 16) flushUserFreqAsync()
        if (res.snapshot != null) {
            currentSnapshot = res.snapshot
            if (res.revision > 0L) currentRevision = res.revision
            renderTopArea()
        }
    }

    private fun pickT9SyllableAction(syllable: String) {
        val h = nativeHandle
        if (h == 0L || syllable.isEmpty()) return
        val expectedAcct = activeAccountKey
        if (expectedAcct == null) {
            loadRuntimeConfig()
            return
        }
        // AND06: Stop active AI polling immediately before locking T9 syllable (native clears AI state atomically)
        mainHandler.removeCallbacks(aiPoller)
        val schemaId = currentSnapshot?.schemaId ?: "wanxiang_pro"
        // AND13b: Pass "acct:<expected>" so Rust core atomically verifies active account inside core lock!
        val raw = runCatching {
            XingYuNative.candidateAction(h, "t9_pick", schemaId, syllable, "", 1, "acct:$expectedAcct")
        }.getOrNull() ?: return
        val replyObj = runCatching { JSONObject(raw) }.getOrNull()
        if (replyObj?.optBoolean("ok", false) != true) {
            if (replyObj?.optString("error") == "account_mismatch") loadRuntimeConfig()
            return
        }
        applyKeyResult(XingYuCoreHolder.parseKeyResult(raw))
    }

    // Single-row native candidate bar (no second preedit input box — pending letters live in the App's input field!)
    private fun buildComposingBar(): LinearLayout {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
            setPadding(dp(4), 0, dp(2), 0)
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }

        composingModeBadge = TextView(this).apply {
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
            gravity = Gravity.CENTER
            isSingleLine = true
            ellipsize = android.text.TextUtils.TruncateAt.START
            maxWidth = dp(112)
            visibility = View.GONE
            setPadding(dp(7), dp(3), dp(7), dp(3))
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply {
                marginStart = dp(4)
                marginEnd = dp(4)
            }
        }

        candidateScrollView = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            isFillViewport = true
            isHorizontalFadingEdgeEnabled = false
            minimumWidth = dp(120)
            layoutParams = LinearLayout.LayoutParams(
                0,
                LinearLayout.LayoutParams.MATCH_PARENT,
                1f
            )
        }
        val scrollInnerRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        candidateStrip = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(4), 0, dp(4), 0)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.MATCH_PARENT
            )
        }

        jaHiraBtn = makeMiniActionChip("ひら") { sendNativeKey(0xFFC3, 0) }
        jaKataBtn = makeMiniActionChip("カタ") { sendNativeKey(0xFFC4, 0) }
        jaHalfKataBtn = makeMiniActionChip("半ｶﾀ") { sendNativeKey(0xFFC5, 0) }
        jaAsciiBtn = makeMiniActionChip("英") { sendNativeKey(0xFFC7, 0) }
        // U02: Place JA conversion chips inside the horizontal scroll container right after candidates
        // so narrow 320dp screens NEVER crush the candidate strip to zero width when badge + JA chips are active!
        scrollInnerRow.addView(candidateStrip)
        scrollInnerRow.addView(jaHiraBtn)
        scrollInnerRow.addView(jaKataBtn)
        scrollInnerRow.addView(jaHalfKataBtn)
        scrollInnerRow.addView(jaAsciiBtn)
        candidateScrollView.addView(scrollInnerRow)

        val cHairline = View(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(0.5f).coerceAtLeast(1), dp(22))
        }
        composingHairline = cHairline

        expandGridBtn = TextView(this).apply {
            text = "⌄"
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            gravity = Gravity.CENTER
            includeFontPadding = false
            setPadding(0, 0, 0, dp(4))
            layoutParams = LinearLayout.LayoutParams(dp(44), LinearLayout.LayoutParams.MATCH_PARENT)
            setOnClickListener {
                performHaptic(it)
                candidateGridExpanded = !candidateGridExpanded
                if (candidateGridExpanded) expandedFilterTab = 0
                renderTopArea()
                rebuildBody()
            }
        }

        box.addView(composingModeBadge)
        box.addView(candidateScrollView)
        box.addView(cHairline)
        box.addView(expandGridBtn)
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
        val raw = runCatching { XingYuNative.getSnapshotJson(nativeHandle) }.getOrNull() ?: return
        val res = XingYuCoreHolder.parseKeyResult(raw)
        currentSnapshot = res.snapshot
        currentRevision = res.revision
        renderTopArea()
        // AND12 + AND25: Rebuild keyboard if body kind changed (e.g. exiting /ac back to T9); otherwise sync labels!
        val wantKind = resolveExpectedBodyKind()
        if (currentBodyKind != wantKind) {
            rebuildBody()
        } else if (currentBodyKind == PanelMode.LETTERS.name) {
            updateLettersKeyboardDynamicLabels()
        } else if (currentBodyKind == "T9") {
            updateT9DynamicState()
        } else if (currentBodyKind == PanelMode.NUMBERS.name) {
            enterKeyBtn?.let { btn ->
                setAdaptiveKeyLabel(btn, resolveEnterLabel())
            }
        }
    }

    private fun renderTopArea() {
        if (!::toolbarRow.isInitialized) return
        if (voiceOverlayActive && !sensitiveField) {
            // V19: Sync host inline preedit even during embedded dictation so pressing Backspace updates host field immediately!
            syncInlineComposingText(currentSnapshot)
            toolbarScroll.visibility = View.GONE
            predictionBar.visibility = View.GONE
            composingContainer.visibility = View.GONE
            enSuggestionBar.visibility = View.GONE
            expandedHeaderBar.visibility = View.GONE
            accentPopupStrip.visibility = View.GONE
            inlineAutofillBar?.visibility = View.GONE
            voiceOverlayBar?.visibility = View.VISIBLE
            styleVoiceDictationHeader()
            updateTopVoiceMicStyle()
            return
        }
        voiceOverlayBar?.visibility = View.GONE
        updateTopVoiceMicStyle()
        val snap = currentSnapshot
        val activeComposing = !sensitiveField && snap != null && snap.isComposing

        // Sync inline preedit text into the host app's input field alongside the IME top bar
        syncInlineComposingText(snap)

        // Refresh inline accent popup if active
        renderInlineAccentStrip()

        if (!activeComposing) {
            if (candidateGridExpanded) {
                candidateGridExpanded = false
                expandedFilterTab = 0
                rebuildBody()
            }
            if (composingContainer.visibility != View.GONE) composingContainer.visibility = View.GONE
            if (expandedHeaderBar.visibility != View.GONE) expandedHeaderBar.visibility = View.GONE
            lastCandScrollKey = ""

            if (quickMenuOpen && inlineAccentTarget == null) {
                if (predictionBar.visibility != View.GONE) predictionBar.visibility = View.GONE
                if (enSuggestionBar.visibility != View.GONE) enSuggestionBar.visibility = View.GONE
                if (inlineAutofillBar?.visibility != View.GONE) inlineAutofillBar?.visibility = View.GONE
                if (toolbarScroll.visibility != View.VISIBLE) toolbarScroll.visibility = View.VISIBLE
                styleToolbarBadges(snap)
            } else {
                if (toolbarScroll.visibility != View.GONE) toolbarScroll.visibility = View.GONE
                if (inlineAccentTarget != null) {
                    if (predictionBar.visibility != View.GONE) predictionBar.visibility = View.GONE
                    if (enSuggestionBar.visibility != View.GONE) enSuggestionBar.visibility = View.GONE
                    if (inlineAutofillBar?.visibility != View.GONE) inlineAutofillBar?.visibility = View.GONE
                } else if (hasActiveInlineSuggestions && inlineAutofillBar != null) {
                    // Android 11+ Inline Autofill (Bitwarden / password managers / system SMS OTP)
                    // Takes priority in the top bar — including inside password fields (`sensitiveField == true`)!
                    if (predictionBar.visibility != View.GONE) predictionBar.visibility = View.GONE
                    if (enSuggestionBar.visibility != View.GONE) enSuggestionBar.visibility = View.GONE
                    if (inlineAutofillBar?.visibility != View.VISIBLE) inlineAutofillBar?.visibility = View.VISIBLE
                    inlineAutofillHideBtn?.setTextColor(ColorUtils.setAlphaComponent(skin.textColor, 200))
                } else if (!sensitiveField && snap?.isAsciiMode == true && canUseMobileEnComposing() && nextWordPredictionEnabled) {
                    // iOS-native 3-slot English contextual next-word prediction bar (`you | we | they`)
                    if (inlineAutofillBar?.visibility != View.GONE) inlineAutofillBar?.visibility = View.GONE
                    if (predictionBar.visibility != View.GONE) predictionBar.visibility = View.GONE
                    if (enSuggestionBar.visibility != View.VISIBLE) enSuggestionBar.visibility = View.VISIBLE
                    val enPreds = snap.nextWordPredictions.take(3).ifEmpty { listOf("I", "The", "Hi") }
                    renderEnThreeSlotBar(
                        slots = enPreds.map { it to false },
                        isComposingBar = false,
                        isDynamicPred = snap.nextWordPredictions.isNotEmpty(),
                        boundRev = currentRevision,
                    )
                } else {
                    if (inlineAutofillBar?.visibility != View.GONE) inlineAutofillBar?.visibility = View.GONE
                    if (enSuggestionBar.visibility != View.GONE) enSuggestionBar.visibility = View.GONE
                    if (predictionBar.visibility != View.VISIBLE) predictionBar.visibility = View.VISIBLE
                    val dynamicPreds = if (!sensitiveField && nextWordPredictionEnabled && snap != null) {
                        snap.nextWordPredictions
                    } else {
                        emptyList()
                    }
                    if (dynamicPreds.isNotEmpty()) {
                        renderPredictionStrip(dynamicPreds, isDynamic = true)
                    } else if (!sensitiveField && nextWordPredictionEnabled) {
                        renderPredictionStrip(defaultStarterPredictions(snap), isDynamic = false)
                    } else {
                        renderPredictionStrip(emptyList(), isDynamic = false)
                    }
                }
            }
            updateQuickMenuToggleStyle()
            if (currentBodyKind == "T9") updateT9DynamicState()
            if (currentBodyKind == "JA_FLICK12") updateJaFlick12DynamicState()
            return
        }

        // N03: If the user explicitly tapped bottom-row ⚙ while composing (when AI is disabled),
        // show the secondary quick settings strip cleanly instead of silently ignoring the tap!
        if (quickMenuOpen && inlineAccentTarget == null) {
            if (composingContainer.visibility != View.GONE) composingContainer.visibility = View.GONE
            if (enSuggestionBar.visibility != View.GONE) enSuggestionBar.visibility = View.GONE
            if (expandedHeaderBar.visibility != View.GONE) expandedHeaderBar.visibility = View.GONE
            if (predictionBar.visibility != View.GONE) predictionBar.visibility = View.GONE
            if (inlineAutofillBar?.visibility != View.GONE) inlineAutofillBar?.visibility = View.GONE
            if (toolbarScroll.visibility != View.VISIBLE) toolbarScroll.visibility = View.VISIBLE
            styleToolbarBadges(snap)
            updateQuickMenuToggleStyle()
            return
        }
        if (toolbarScroll.visibility != View.GONE) toolbarScroll.visibility = View.GONE
        if (predictionBar.visibility != View.GONE) predictionBar.visibility = View.GONE
        if (inlineAutofillBar?.visibility != View.GONE) inlineAutofillBar?.visibility = View.GONE

        // iOS-Native 3-Slot Mobile English Composing Bar (`"literal"` | primary autocorrect/completion | secondary)
        val s = snap ?: return
        if (s.isEnComposing && !sensitiveField) {
            if (composingContainer.visibility != View.GONE) composingContainer.visibility = View.GONE
            if (expandedHeaderBar.visibility != View.GONE) expandedHeaderBar.visibility = View.GONE
            if (enSuggestionBar.visibility != View.VISIBLE) enSuggestionBar.visibility = View.VISIBLE
            val slots = s.candidates.take(3).mapIndexed { idx, c ->
                val display = if (idx == 0 && s.enAutocorrectArmed) "\"${c.text}\"" else c.text
                val hi = (idx == 1 && s.enAutocorrectArmed)
                display to hi
            }
            renderEnThreeSlotBar(
                slots = slots,
                isComposingBar = true,
                isDynamicPred = false,
                boundRev = currentRevision,
            )
            updateQuickMenuToggleStyle()
            return
        }
        if (enSuggestionBar.visibility != View.GONE) enSuggestionBar.visibility = View.GONE
        if (candidateGridExpanded) {
            if (composingContainer.visibility != View.GONE) composingContainer.visibility = View.GONE
            if (expandedHeaderBar.visibility != View.VISIBLE) expandedHeaderBar.visibility = View.VISIBLE
            styleExpandedHeaderTabs()
            updateQuickMenuToggleStyle()
            return
        }
        if (expandedHeaderBar.visibility != View.GONE) expandedHeaderBar.visibility = View.GONE
        if (composingContainer.visibility != View.VISIBLE) composingContainer.visibility = View.VISIBLE
        // F01: Core clears aiStatus on success and sets aiStatus with aiLoading=false exclusively on errors;
        // surface any AI error structurally once via Toast so HTTP 500 / Cooldown / NoAlternative are never missed.
        if (!s.aiLoading && s.aiStatus.isNotBlank()) {
            if (s.aiStatus != lastShownAiStatus) {
                lastShownAiStatus = s.aiStatus
                android.widget.Toast.makeText(this, s.aiStatus, android.widget.Toast.LENGTH_SHORT).show()
            }
        } else if (s.aiLoading || s.aiStatus.isBlank()) {
            lastShownAiStatus = ""
        }

        // A01: Only if the host editor rejected setComposingText(), show compact pending letters in the badge
        // inside the single 44dp candidate row so the user is never typing blind.
        val fallbackPreedit = if (inlineComposingRejected) inlinePreeditForEditor(s) else ""
        val badgeLabel = when {
            s.aiLoading -> if (fallbackPreedit.isEmpty()) "AI…" else "AI $fallbackPreedit"
            s.modeBadge == "名" -> if (fallbackPreedit.isEmpty()) "人名" else "人名 $fallbackPreedit"
            s.modeBadge == "拆" -> if (fallbackPreedit.isEmpty()) "拆字" else "拆字 $fallbackPreedit"
            s.rawInput == "/ac" -> "变音"
            else -> fallbackPreedit
        }
        if (badgeLabel.isNotEmpty()) {
            if (!composingModeBadge.text.contentEquals(badgeLabel)) composingModeBadge.text = badgeLabel
            if (composingModeBadge.visibility != View.VISIBLE) composingModeBadge.visibility = View.VISIBLE
            styleMiniChip(composingModeBadge, true)
        } else if (composingModeBadge.visibility != View.GONE) {
            composingModeBadge.visibility = View.GONE
        }

        val isJa = s.isJaMode
        val jaChipVis = if (isJa) View.VISIBLE else View.GONE
        if (jaHiraBtn.visibility != jaChipVis) jaHiraBtn.visibility = jaChipVis
        if (jaKataBtn.visibility != jaChipVis) jaKataBtn.visibility = jaChipVis
        if (jaHalfKataBtn.visibility != jaChipVis) jaHalfKataBtn.visibility = jaChipVis
        if (jaAsciiBtn.visibility != jaChipVis) jaAsciiBtn.visibility = jaChipVis
        if (isJa) {
            val activeTag = s.candidates.firstOrNull()?.takeIf { it.kind == "ja_convert" }?.comment ?: ""
            styleMiniChip(jaHiraBtn, activeTag == "ひら")
            styleMiniChip(jaKataBtn, activeTag == "カタ")
            styleMiniChip(jaHalfKataBtn, activeTag == "半ｶﾀ")
            styleMiniChip(jaAsciiBtn, activeTag == "半英" || activeTag == "全英")
        }
        if (currentBodyKind == "T9") updateT9DynamicState()
        if (currentBodyKind == "JA_FLICK12") updateJaFlick12DynamicState()
        updateQuickMenuToggleStyle()
        val wantExpLbl = if (candidateGridExpanded) "⌃" else "⌄"
        if (!expandGridBtn.text.contentEquals(wantExpLbl)) expandGridBtn.text = wantExpLbl

        val prevRev = candidateBindRev
        candidateBindRev = currentRevision
        candidateBindSnap = s
        val scrollKey = "${s.selectedPrefix}#${s.rawInput}#${s.pageNo}"
        if (scrollKey != lastCandScrollKey) {
            lastCandScrollKey = scrollKey
            candidateScrollView.scrollTo(0, 0)
        }
        val cands = s.candidates.take(36)
        while (candidatePool.size < cands.size) {
            val slotIdx = candidatePool.size
            val slotState = CandSlotState()
            val tv = TextView(this).apply {
                typeface = Typeface.DEFAULT
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
                gravity = Gravity.CENTER
                isSoundEffectsEnabled = false
                isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
                setPadding(dp(11), 0, dp(11), 0)
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    LinearLayout.LayoutParams.MATCH_PARENT
                ).apply {
                    topMargin = dp(3)
                    bottomMargin = dp(3)
                    marginEnd = dp(2)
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
                        it.isPressed = false
                        it.jumpDrawablesToCurrentState()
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
                val showComment = cand.comment.isNotBlank() && (
                    showCommentBadges || snap.chaifenActive || cand.kind == "ai_mixed" || cand.kind == "radical" || cand.kind == "ja_convert"
                )
                val label = if (showComment) "${cand.text} ${cand.comment}" else cand.text
                if (revChanged || st.lastText != label) {
                    st.downValid = false
                    if (tv.isPressed) tv.isPressed = false
                    tv.jumpDrawablesToCurrentState()
                }
                if (tv.visibility != View.VISIBLE) tv.visibility = View.VISIBLE
                if (st.lastText != label) {
                    tv.text = label
                    st.lastText = label
                }
                if (st.lastHi != isHi || st.lastThemeId != skin.id) {
                    val isHc = skin.id == "high_contrast"
                    val hiFill = when {
                        isHc -> skin.hiliteBg
                        skin.isDark -> ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.22f)
                        else -> Color.WHITE
                    }
                    val hiText = if (isHc) skin.hiliteText else skin.textColor
                    val curFg = if (isHi) hiText else skin.textColor
                    tv.typeface = if (isHi) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                    tv.setTextColor(curFg)
                    applyCandidatePressBg(
                        tv,
                        normalFill = if (isHi) hiFill else Color.TRANSPARENT,
                        stroke = Color.TRANSPARENT,
                        fgColor = curFg,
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

    private fun defaultStarterPredictions(snap: CompositionSnapshot?): List<String> = when {
        snap?.isAsciiMode == true -> listOf("I", "The", "OK", "Thanks", "Yes", "Please", "Good", "Hi")
        snap?.isJaMode == true -> listOf("私", "今", "は", "い", "あ", "お", "の", "で")
        snap?.isTraditional == true -> listOf("我", "你", "那", "這", "小", "不", "是", "好", "但", "現", "在", "有", "一", "個", "他", "她")
        else -> listOf("我", "你", "那", "这", "小", "不", "是", "好", "但", "现", "在", "有", "一", "个", "他", "她")
    }

    private fun accentTextColor(): Int {
        // R16: Composite accentColor over opaque panelBg BEFORE ColorUtils.calculateContrast so custom
        // translucent #RRGGBBAA accent skins NEVER throw IllegalArgumentException!
        val opaquePanel = ColorUtils.setAlphaComponent(skin.panelBg, 255)
        val opaqueAccent = if (Color.alpha(skin.accentColor) < 255) {
            ColorUtils.compositeColors(skin.accentColor, opaquePanel)
        } else {
            skin.accentColor
        }
        val darkFg = Color.parseColor("#0F172A")
        val darkContrast = ColorUtils.calculateContrast(darkFg, opaqueAccent)
        val lightContrast = ColorUtils.calculateContrast(Color.WHITE, opaqueAccent)
        return if (darkContrast >= lightContrast) darkFg else Color.WHITE
    }

    private fun isBottomKeyAiMode(): Boolean {
        val snap = currentSnapshot ?: return false
        return !sensitiveField && !noPersonalizedLearning && aiEnabledInSettings &&
            snap.isComposing && snap.rawInput.toByteArray(Charsets.UTF_8).size >= 2 && snap.rawInput != "/ac" &&
            snap.modeBadge != "名" && snap.modeBadge != "拆" && snap.modeBadge != "V" && snap.modeBadge != "颜"
    }

    private fun dismissQuickMenuIfOpen() {
        if (quickMenuOpen) {
            quickMenuOpen = false
            renderTopArea()
        }
    }

    private fun updateQuickMenuToggleStyle() {
        predictionHideBtn?.setTextColor(ColorUtils.setAlphaComponent(skin.textColor, 200))
        val btn = settingsToggleKeyBtn ?: return
        val aiMode = isBottomKeyAiMode()
        btn.background = null
        btn.foreground = null
        btn.setCompoundDrawables(null, null, null, null)
        val mutedTint = ColorUtils.setAlphaComponent(skin.textColor, if (skin.isDark) 205 else 185)
        if (aiMode) {
            (btn as? KeyCapView)?.centerIcon = null
            btn.contentDescription = "AI 混输"
            val wantText = if (currentSnapshot?.aiLoading == true) "…" else "AI"
            btn.typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            btn.letterSpacing = 0.04f
            btn.maxLines = 1
            btn.includeFontPadding = false
            btn.setTextColor(skin.accentColor)
            btn.setPadding(dp(4), dp(2), dp(4), dp(2))
            btn.setAutoSizeTextTypeUniformWithConfiguration(13, 18, 1, TypedValue.COMPLEX_UNIT_SP)
            if (!btn.text.contentEquals(wantText)) {
                btn.text = wantText
            }
            btn.invalidate()
        } else {
            btn.setAutoSizeTextTypeWithDefaults(TextView.AUTO_SIZE_TEXT_TYPE_NONE)
            btn.letterSpacing = 0f
            btn.typeface = Typeface.DEFAULT
            btn.setPadding(0, 0, 0, 0)
            if (btn.text.isNotEmpty()) {
                btn.text = ""
            }
            (btn as? KeyCapView)?.let { cap ->
                cap.centerIconSizeDp = 21.5f
                cap.centerIcon = GearIconDrawable(if (quickMenuOpen) skin.accentColor else mutedTint)
                cap.invalidate()
            }
            btn.contentDescription = "快捷设置"
        }
    }

    private fun makeInstantPasteChip(clip: ActiveFreshClip): TextView {
        val label = if (clip.isSensitive) "📋 粘贴敏感内容" else "📋 ${clip.previewText.orEmpty()}"
        return TextView(this).apply {
            text = label
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
            isSingleLine = true
            ellipsize = TextUtils.TruncateAt.END
            gravity = Gravity.CENTER_VERTICAL
            isSoundEffectsEnabled = false
            isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
            setTextColor(skin.hiliteText)
            setPadding(dp(10), dp(3), dp(10), dp(3))
            applyCandidatePressBg(this, normalFill = skin.hiliteBg, stroke = skin.hiliteBorder, fgColor = skin.hiliteText, radiusDp = 14f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(30),
            ).apply {
                gravity = Gravity.CENTER_VERTICAL
                setMargins(dp(4), 0, dp(6), 0)
            }
            setOnClickListener {
                performHaptic(it)
                pasteVerifiedLiveClipboard(expectedKey = clip.key, fallbackToHistory = false)
            }
            setOnLongClickListener {
                performHaptic(it)
                freshClipDismissed = true
                updateTopVoiceMicStyle()
                renderTopArea()
                true
            }
        }
    }

    /** iOS-native equally-spaced 3-slot Mobile English Suggestion / Next-Word Prediction bar. */
    private fun renderEnThreeSlotBar(
        slots: List<Pair<String, Boolean>>,
        isComposingBar: Boolean,
        isDynamicPred: Boolean,
        boundRev: Long,
    ) {
        enSuggestionBar.removeAllViews()
        if (!isComposingBar) {
            activeFreshClip()?.let { fresh ->
                enSuggestionBar.addView(makeInstantPasteChip(fresh))
            }
        }
        val boundSessionGen = inputSessionGen
        val count = slots.size.coerceAtMost(3)
        for (i in 0 until 3) {
            if (i > 0) {
                enSuggestionBar.addView(View(this).apply {
                    setBackgroundColor(ColorUtils.setAlphaComponent(skin.dividerColor, 165))
                    layoutParams = LinearLayout.LayoutParams(dp(1).coerceAtLeast(1), dp(20)).apply {
                        gravity = Gravity.CENTER_VERTICAL
                    }
                })
            }
            val pair = slots.getOrNull(i)
            val label = pair?.first ?: ""
            val isHighlighted = pair?.second == true
            val tv = TextView(this).apply {
                text = label
                typeface = if (isHighlighted) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16.5f)
                isSingleLine = true
                ellipsize = android.text.TextUtils.TruncateAt.END
                gravity = Gravity.CENTER
                isSoundEffectsEnabled = false
                isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
                setPadding(dp(6), dp(2), dp(6), dp(2))
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f).apply {
                    setMargins(dp(3), 0, dp(3), 0)
                }
                if (isHighlighted && label.isNotEmpty()) {
                    setTextColor(skin.hiliteText)
                    applyCandidatePressBg(this, normalFill = skin.hiliteBg, stroke = skin.hiliteBorder, fgColor = skin.hiliteText, radiusDp = 8f)
                } else {
                    setTextColor(skin.textColor)
                    if (label.isNotEmpty()) {
                        applyCandidatePressBg(this, normalFill = Color.TRANSPARENT, stroke = Color.TRANSPARENT, fgColor = skin.textColor, radiusDp = 8f)
                    } else {
                        background = null
                    }
                }
                if (label.isNotEmpty()) {
                    setOnClickListener {
                        performHaptic(it)
                        if (isComposingBar) {
                            if (commitCandidateAt(i, boundRev)) {
                                // EN10A: Enqueue expected selection before appending smart space so normal onUpdateSelection echo preserves state!
                                val pushed = enqueueExpectedCommitSel(1)
                                val okSp = ensureHostComposingReleased() && safeIc { ic -> ic.commitText(" ", 1) } == true
                                if (okSp) {
                                    armEnSmartTrailingSpace()
                                } else {
                                    if (pushed && expectedSelfCommitSels.isNotEmpty()) expectedSelfCommitSels.removeLast()
                                    clearEnSmartTrailingSpace()
                                }
                                syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
                                mainHandler.post { syncContextFromEditor(updateTop = true) }
                            }
                        } else if (isDynamicPred) {
                            commitPredictionWord(label, boundSessionGen, boundRev, isStarter = false)
                            syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
                        } else {
                            // EN10A-1: Enqueue expected selection before committing starter word + space so onUpdateSelection keeps smart space!
                            val outText = "$label "
                            val pushed = enqueueExpectedCommitSel(outText.length)
                            val okCommit = ensureHostComposingReleased() && safeIc { ic -> ic.commitText(outText, 1) } == true
                            if (okCommit) {
                                activeInlineComposing = ""
                                activeInlineComposingStart = -1
                                armEnSmartTrailingSpace()
                            } else {
                                if (pushed && expectedSelfCommitSels.isNotEmpty()) expectedSelfCommitSels.removeLast()
                                clearEnSmartTrailingSpace()
                            }
                            syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
                            mainHandler.post { syncContextFromEditor(updateTop = true) }
                        }
                    }
                }
            }
            enSuggestionBar.addView(tv)
        }
        // Keep trailing dismiss chevron aligned with prediction bar (voice mic lives in the single bottom chin bar)
        enSuggestionBar.addView(View(this).apply {
            setBackgroundColor(ColorUtils.setAlphaComponent(skin.dividerColor, 145))
            layoutParams = LinearLayout.LayoutParams(dp(1).coerceAtLeast(1), dp(20)).apply {
                gravity = Gravity.CENTER_VERTICAL
            }
        })
        enSuggestionBar.addView(TextView(this).apply {
            text = "⌄"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            setTextColor(ColorUtils.setAlphaComponent(skin.textColor, 200))
            gravity = Gravity.CENTER
            applyCandidatePressBg(this, normalFill = Color.TRANSPARENT, fgColor = skin.textColor, radiusDp = 8f)
            layoutParams = LinearLayout.LayoutParams(dp(36), LinearLayout.LayoutParams.MATCH_PARENT)
            setOnClickListener {
                performHaptic(it)
                requestHideSelf(0)
            }
        })
    }

    private fun renderPredictionStrip(preds: List<String>, isDynamic: Boolean) {
        predictionStrip.removeAllViews()
        predictionHideBtn?.setTextColor(ColorUtils.setAlphaComponent(skin.textColor, 200))
        val freshClip = activeFreshClip()
        if (freshClip != null) {
            predictionStrip.addView(makeInstantPasteChip(freshClip))
        }
        if (preds.isEmpty()) {
            if (freshClip == null) {
                val hint = TextView(this).apply {
                    text = if (sensitiveField) "密码安全直输" else ""
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                    setTextColor(skin.labelColor)
                    gravity = Gravity.CENTER_VERTICAL
                    setPadding(dp(10), 0, dp(8), 0)
                }
                predictionStrip.addView(hint)
            }
            return
        }
        val boundSessionGen = inputSessionGen
        val boundRev = currentRevision
        // Borderless native-style single-char prediction bar matching normal candidates & iOS native UX (zero blue pills)
        preds.forEach { word ->
            val item = TextView(this).apply {
                text = word
                typeface = Typeface.DEFAULT
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
                isSoundEffectsEnabled = false
                isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
                setTextColor(skin.textColor)
                gravity = Gravity.CENTER
                applyCandidatePressBg(this, normalFill = Color.TRANSPARENT, fgColor = skin.textColor, radiusDp = 8f)
                setPadding(dp(11), 0, dp(11), 0)
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                    LinearLayout.LayoutParams.MATCH_PARENT
                )
                setOnClickListener {
                    performHaptic(it)
                    if (isDynamic) {
                        commitPredictionWord(word, boundSessionGen, boundRev, isStarter = false)
                    } else if (!sensitiveField && nativeHandle != 0L && currentSnapshot?.isAsciiMode != true) {
                        commitPredictionWord(word, boundSessionGen, boundRev, isStarter = true)
                    } else {
                        commitDirectText(word)
                    }
                }
            }
            predictionStrip.addView(item)
        }
    }

    private fun styleToolbarBadges(snap: CompositionSnapshot?) {
        val isEn = sensitiveField || (snap?.isAsciiMode == true)
        val isJa = !isEn && (snap?.isJaMode == true)
        val isAsciiPunct = isEn || (snap?.isAsciiPunct == true)
        val isFullShape = !isEn && (snap?.isFullShape == true)
        val showLayoutToggle = !sensitiveField && !isEn &&
            ((isJa && jaMobileLayout != "flick12") || (!isJa && mobileLayout != "t9"))
        schemeCycleBadgeBtn?.visibility = if (sensitiveField) View.GONE else View.VISIBLE
        punctBadgeBtn?.visibility = if (sensitiveField) View.GONE else View.VISIBLE
        fullShapeBadgeBtn?.visibility = if (sensitiveField) View.GONE else View.VISIBLE
        nameBadgeBtn?.visibility = if (sensitiveField) View.GONE else View.VISIBLE
        radicalBadgeBtn?.visibility = if (sensitiveField) View.GONE else View.VISIBLE
        layoutTogglePill?.visibility = if (showLayoutToggle) View.VISIBLE else View.GONE
        oneHandTogglePill?.visibility = if (isLandscape) View.GONE else View.VISIBLE
        schemeCycleBadgeBtn?.text = inputModeLabel
        punctBadgeBtn?.text = if (isAsciiPunct) "英标" else "中标"
        fullShapeBadgeBtn?.text = if (isFullShape) "全角" else "半角"
        layoutTogglePill?.text = if (isJa) "12キー" else "九宫格"
        oneHandTogglePill?.text = when {
            isLandscape -> "单手"
            oneHandedMode == "left" -> "⇤左"
            oneHandedMode == "right" -> "右⇥"
            else -> "单手"
        }

        for (i in 0 until toolbarRow.childCount) {
            val tv = toolbarRow.getChildAt(i) as? TextView ?: continue
            val active = when (tv) {
                punctBadgeBtn -> !isAsciiPunct
                fullShapeBadgeBtn -> isFullShape
                nameBadgeBtn -> snap?.modeBadge == "名"
                radicalBadgeBtn -> snap?.modeBadge == "拆"
                layoutTogglePill -> false
                oneHandTogglePill -> !isLandscape && oneHandedMode != "off"
                else -> false
            }
            val fg = if (active) skin.hiliteText else skin.textColor
            tv.setTextColor(fg)
            applyCandidatePressBg(
                tv,
                normalFill = if (active) skin.hiliteBg else ColorUtils.setAlphaComponent(skin.dividerColor, 95),
                stroke = if (active) skin.hiliteBorder else Color.TRANSPARENT,
                fgColor = fg,
                radiusDp = 8f
            )
        }
    }

    private fun styleMiniChip(tv: TextView, highlighted: Boolean) {
        val fg = if (highlighted) skin.hiliteText else skin.labelColor
        tv.setTextColor(fg)
        applyCandidatePressBg(
            tv,
            normalFill = if (highlighted) skin.hiliteBg else ColorUtils.setAlphaComponent(skin.dividerColor, 140),
            stroke = if (highlighted) skin.hiliteBorder else Color.TRANSPARENT,
            fgColor = fg,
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
                applyCandidatePressBg(this, normalFill = Color.TRANSPARENT, fgColor = skin.hiliteText, radiusDp = 7f)
                layoutParams = LinearLayout.LayoutParams(0, dp(32), 1f)
                setOnClickListener {
                    performHaptic(it)
                    commitDirectText(acc)
                    if (shiftState == 1) {
                        shiftState = 0
                        shiftIsAuto = false
                        updateLettersKeyboardDynamicLabels()
                    }
                    inlineAccentTarget = null
                    renderTopArea()
                }
            }
            accentPopupStrip.addView(btn)
        }
        val closeBtn = TextView(this).apply {
            text = "✕"
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setTextColor(skin.hiliteText)
            gravity = Gravity.CENTER
            applyCandidatePressBg(this, normalFill = Color.TRANSPARENT, fgColor = skin.hiliteText, radiusDp = 7f)
            layoutParams = LinearLayout.LayoutParams(dp(32), dp(32))
            setOnClickListener {
                inlineAccentTarget = null
                renderTopArea()
            }
        }
        accentPopupStrip.addView(closeBtn)
    }

    private fun isT9ModeActive(): Boolean {
        val snap = currentSnapshot
        val isEn = sensitiveField || (snap?.isAsciiMode == true)
        val isJa = !isEn && (snap?.isJaMode == true)
        // AND12 + R11: Force QWERTY letter layout whenever accent picker (`/ac`), Name mode (`名`),
        // or Radical U-mode (`拆`) is active so users can type letters cleanly and return to T9 on exit!
        val isSpecialNonT9 = snap?.rawInput == "/ac" ||
            snap?.modeBadge == "名" ||
            snap?.modeBadge == "拆"
        return panelMode == PanelMode.LETTERS && !sensitiveField && !isEn && !isJa && !isSpecialNonT9 && mobileLayout == "t9"
    }

    private fun isJaFlick12Active(): Boolean {
        val snap = currentSnapshot
        val isEn = sensitiveField || (snap?.isAsciiMode == true)
        val isJa = !isEn && (snap?.isJaMode == true)
        val isSpecial = snap?.rawInput == "/ac" ||
            snap?.modeBadge == "名" ||
            snap?.modeBadge == "拆"
        return panelMode == PanelMode.LETTERS && !sensitiveField && isJa && !isSpecial && jaMobileLayout == "flick12"
    }

    private fun resolveExpectedBodyKind(): String {
        return when {
            voiceOverlayActive && !sensitiveField -> "VOICE_DICTATION"
            candidateGridExpanded && currentSnapshot?.isComposing == true -> "GRID"
            isJaFlick12Active() -> "JA_FLICK12"
            isT9ModeActive() -> "T9"
            else -> panelMode.name
        }
    }

    private fun rebuildBody() {
        if (!::keyboardBodySlot.isInitialized) return
        hideKeyPopup()
        dismissFlickCrossPopup()
        letterKeyViews.clear()
        shiftKeyBtn = null
        emojiKeyBtn = null
        commaKeyBtn = null
        spaceKeyBtn = null
        punctKeyBtn = null
        enterKeyBtn = null
        t9SidebarList = null
        t9Key1Btn = null
        t9ClearBtn = null
        t9EnterBtn = null
        jaFlickEnterBtn = null
        voiceWaveView = null
        voiceLiveDot = null
        voiceSpinner = null
        voiceStatusLabel = null
        voiceSubLabel = null
        voiceCommitBtn = null
        keyboardBodySlot.removeAllViews()
        val (kind, rawView) = when {
            voiceOverlayActive && !sensitiveField -> "VOICE_DICTATION" to buildVoiceDictationBody()
            candidateGridExpanded && currentSnapshot?.isComposing == true -> "GRID" to buildExpandedCandidateGrid()
            isJaFlick12Active() -> "JA_FLICK12" to buildJaFlick12Keyboard()
            isT9ModeActive() -> "T9" to buildT9Keyboard()
            panelMode == PanelMode.LETTERS -> PanelMode.LETTERS.name to buildLettersKeyboard()
            panelMode == PanelMode.NUMBERS -> PanelMode.NUMBERS.name to buildNumbersKeyboard()
            panelMode == PanelMode.SYMBOLS -> PanelMode.SYMBOLS.name to buildSymbolsPanel()
            panelMode == PanelMode.EMOJI -> PanelMode.EMOJI.name to buildEmojiPanel()
            panelMode == PanelMode.CLIPBOARD -> PanelMode.CLIPBOARD.name to buildClipboardPanel()
            else -> PanelMode.LETTERS.name to buildLettersKeyboard()
        }
        currentBodyKind = kind
        val finalView = if (!isLandscape && oneHandedMode != "off" && kind != "GRID" && kind != "VOICE_DICTATION") {
            wrapOneHanded(rawView)
        } else {
            rawView
        }
        keyboardBodySlot.addView(finalView)
        syncHapticEnabledRecursive(finalView, !sensitiveField && hapticFeedbackEnabled)
    }

    private fun wrapOneHanded(content: View): View {
        val container = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }
        val dock = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 0.17f)
            setPadding(dp(2), dp(8), dp(2), dp(8))
        }
        val swapBtn = TextView(this).apply {
            text = if (oneHandedMode == "right") "⬅" else "➡"
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
            gravity = Gravity.CENTER
            styleKeyButton(this, isSpecial = true)
            layoutParams = LinearLayout.LayoutParams(dp(42), dp(42)).apply { bottomMargin = dp(10) }
            setOnClickListener {
                performHaptic(it)
                switchOneHandedMode(if (oneHandedMode == "right") "left" else "right")
            }
        }
        val expandBtn = TextView(this).apply {
            text = "⤢"
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
            gravity = Gravity.CENTER
            styleKeyButton(this, isSpecial = true)
            layoutParams = LinearLayout.LayoutParams(dp(42), dp(42))
            setOnClickListener {
                performHaptic(it)
                switchOneHandedMode("off")
            }
        }
        dock.addView(swapBtn)
        dock.addView(expandBtn)

        content.layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.83f)
        if (oneHandedMode == "right") {
            container.addView(dock)
            container.addView(content)
        } else {
            container.addView(content)
            container.addView(dock)
        }
        return container
    }

    private data class JaFlickKeySpec(
        val keyIdx: Int,
        val center: String,
        val left: String,
        val up: String,
        val right: String,
        val down: String,
        val subHint: String,
    ) {
        val cycleOrder: List<String>
            get() = listOf(center, left, up, right, down).filter { it.isNotEmpty() }
    }

    private fun buildJaFlick12Keyboard(): View {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }
        val rowH = resolvedRowHeightDp()
        val gridHeightPx = dp(rowH * 4 + 16)
        val grid = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                gridHeightPx
            ).apply {
                topMargin = dp(3)
            }
        }

        // Left action column (☆123 | ← | 😊 | 英/あ)
        val leftCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1.05f)
        }
        leftCol.addView(makeKeyButton("☆123", 1f, isSpecial = true) {
            jaFlickLastKeyIdx = -1
            panelMode = PanelMode.NUMBERS
            rebuildBody()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                setMargins(dp(2), dp(2), dp(3), dp(2))
            }
        })
        leftCol.addView(makeKeyButton("←", 1f, isSpecial = true) {
            jaFlickLastKeyIdx = -1
            if (currentSnapshot?.isComposing == true) {
                sendNativeKey(0xFF51, 0)
            } else {
                clearEnUndoEligibility()
                clearEnSmartTrailingSpace()
                safeIc {
                    it.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_LEFT))
                    it.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_LEFT))
                }
            }
        }.apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                setMargins(dp(2), dp(2), dp(3), dp(2))
            }
        })
        leftCol.addView(makeKeyButton("", 1f, isSpecial = true) {
            jaFlickLastKeyIdx = -1
            quickMenuOpen = false
            candidateGridExpanded = false
            panelMode = PanelMode.EMOJI
            renderTopArea()
            rebuildBody()
        }.apply {
            contentDescription = "表情"
            (this as? KeyCapView)?.let { cap ->
                cap.centerIconSizeDp = 20.5f
                cap.centerIcon = EmojiIconDrawable(skin.textColor)
            }
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                setMargins(dp(2), dp(2), dp(3), dp(2))
            }
        })
        leftCol.addView(makeKeyButton("ローマ字", 1f, isSpecial = true) {
            jaFlickLastKeyIdx = -1
            switchJaMobileLayout("romaji")
        }.apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                setMargins(dp(2), dp(2), dp(3), dp(2))
            }
        })
        grid.addView(leftCol)

        // Center 3x4 Authentic Apple/Gboard 12-Key Japanese Kana Flick Matrix
        val centerPad = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 3.6f)
        }
        val flickRows = listOf(
            listOf(
                JaFlickKeySpec(0, "あ", "い", "う", "え", "お", "いうえお"),
                JaFlickKeySpec(1, "か", "き", "く", "け", "こ", "きくけこ"),
                JaFlickKeySpec(2, "さ", "し", "す", "せ", "そ", "しすせそ"),
            ),
            listOf(
                JaFlickKeySpec(3, "た", "ち", "つ", "て", "と", "ちつてと"),
                JaFlickKeySpec(4, "な", "に", "ぬ", "ね", "の", "にぬねの"),
                JaFlickKeySpec(5, "は", "ひ", "ふ", "へ", "ほ", "ひふへほ"),
            ),
            listOf(
                JaFlickKeySpec(6, "ま", "み", "む", "め", "も", "みむめも"),
                JaFlickKeySpec(7, "や", "「", "ゆ", "」", "よ", "「ゆ」よ"),
                JaFlickKeySpec(8, "ら", "り", "る", "れ", "ろ", "りるれろ"),
            ),
            listOf(
                JaFlickKeySpec(-1, "゛゜小", "", "", "", "", "濁音/小"),
                JaFlickKeySpec(10, "わ", "を", "ん", "ー", "〜", "をんー"),
                JaFlickKeySpec(11, "、", "。", "？", "！", "…", "。？！"),
            ),
        )
        flickRows.forEach { rowSpecs ->
            val r = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f)
            }
            rowSpecs.forEach { spec ->
                val tv = if (spec.keyIdx == -1) {
                    makeKeyButton("゛゜小", 1f, isSpecial = true) {
                        handleJaDakuten()
                    }.apply {
                        setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
                        layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f).apply {
                            setMargins(dp(2), dp(2), dp(2), dp(2))
                        }
                    }
                } else {
                    makeJaFlickButton(spec)
                }
                r.addView(tv)
            }
            centerPad.addView(r)
        }
        grid.addView(centerPad)

        // Right action column (⌫ | 空白 | 確定/改行 2x tall; 🌐/🎤/AI/⚙ live cleanly in the single bottom chin bar!)
        val rightCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1.15f)
        }
        val bs = makeBackspaceButton(1f).apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                setMargins(dp(3), dp(2), dp(2), dp(2))
            }
        }
        val sp = makeSpaceKeyButton("空白", 1f, "12キー").apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                setMargins(dp(3), dp(2), dp(2), dp(2))
            }
        }
        spaceKeyBtn = sp
        val ent = makeKeyButton(if (currentSnapshot?.isComposing == true) "確定" else resolveEnterLabel(), 1f, isPrimary = true) {
            jaFlickLastKeyIdx = -1
            handleEnterKey()
        }.apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 2f).apply {
                setMargins(dp(3), dp(2), dp(2), dp(2))
            }
        }
        jaFlickEnterBtn = ent
        enterKeyBtn = ent
        rightCol.addView(bs)
        rightCol.addView(sp)
        rightCol.addView(ent)
        grid.addView(rightCol)

        box.addView(grid)
        updateJaFlick12DynamicState()
        return box
    }

    private fun makeJaFlickButton(spec: JaFlickKeySpec): View {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            isClickable = true
            isFocusable = false
            isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f).apply {
                setMargins(dp(2), dp(2), dp(2), dp(2))
            }
            applyRoundedBg(
                this,
                fill = if (skin.isDark) ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.14f) else Color.WHITE,
                stroke = ColorUtils.setAlphaComponent(skin.panelBorder, 150),
                radiusDp = 6f,
            )
        }
        val mainTv = TextView(this).apply {
            text = spec.center
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            setTextColor(skin.textColor)
            gravity = Gravity.CENTER
            includeFontPadding = false
        }
        val subTv = TextView(this).apply {
            text = spec.subHint
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 8.5f)
            setTextColor(ColorUtils.setAlphaComponent(skin.labelColor, 185))
            gravity = Gravity.CENTER
            includeFontPadding = false
        }
        box.addView(mainTv)
        box.addView(subTv)

        val flickThreshold = dp(20).toFloat()
        var downX = 0f
        var downY = 0f
        var activeDir = 0 // 0=center, 1=left, 2=up, 3=right, 4=down
        var pressed = false

        fun charForDir(dir: Int): String = when (dir) {
            1 -> spec.left.ifEmpty { spec.center }
            2 -> spec.up.ifEmpty { spec.center }
            3 -> spec.right.ifEmpty { spec.center }
            4 -> spec.down.ifEmpty { spec.center }
            else -> spec.center
        }

        box.setOnTouchListener { v, ev ->
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downX = ev.rawX
                    downY = ev.rawY
                    activeDir = 0
                    pressed = true
                    v.alpha = 0.85f
                    showFlickCrossPopup(v, spec, 0)
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    if (!pressed) return@setOnTouchListener true
                    val dx = ev.rawX - downX
                    val dy = ev.rawY - downY
                    val nextDir = if (kotlin.math.hypot(dx.toDouble(), dy.toDouble()) < flickThreshold) {
                        0
                    } else if (kotlin.math.abs(dx) >= kotlin.math.abs(dy)) {
                        if (dx < 0) 1 else 3
                    } else {
                        if (dy < 0) 2 else 4
                    }
                    if (nextDir != activeDir) {
                        activeDir = nextDir
                        performHaptic(v)
                        showFlickCrossPopup(v, spec, activeDir)
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    v.alpha = 1f
                    dismissFlickCrossPopup()
                    if (pressed) {
                        pressed = false
                        performHaptic(v)
                        val chosen = charForDir(activeDir)
                        handleJaFlickKana(spec, activeDir, chosen)
                    }
                    true
                }
                MotionEvent.ACTION_CANCEL -> {
                    v.alpha = 1f
                    pressed = false
                    dismissFlickCrossPopup()
                    true
                }
                else -> false
            }
        }
        return box
    }

    private fun showFlickCrossPopup(anchor: View, spec: JaFlickKeySpec, activeDir: Int) {
        if (sensitiveField || !keyPopupPreviewEnabled || !::outerRoot.isInitialized) return
        val cell = dp(42)
        val cross = FrameLayout(this).apply {
            layoutParams = ViewGroup.LayoutParams(cell * 3, cell * 3)
        }
        fun addPetal(ch: String, col: Int, row: Int, dir: Int) {
            if (ch.isEmpty()) return
            val isHi = (dir == activeDir)
            val tv = TextView(this).apply {
                text = ch
                typeface = if (isHi) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                setTextSize(TypedValue.COMPLEX_UNIT_SP, if (isHi) 21f else 16f)
                setTextColor(if (isHi) skin.hiliteText else skin.textColor)
                gravity = Gravity.CENTER
                applyRoundedBg(
                    this,
                    fill = if (isHi) skin.hiliteBg else skin.panelBg,
                    stroke = if (isHi) skin.hiliteBorder else skin.panelBorder,
                    radiusDp = 9f,
                )
                elevation = if (isHi) dp(6).toFloat() else dp(2).toFloat()
            }
            val lp = FrameLayout.LayoutParams(cell - dp(2), cell - dp(2)).apply {
                leftMargin = col * cell + dp(1)
                topMargin = row * cell + dp(1)
            }
            cross.addView(tv, lp)
        }
        addPetal(spec.up, 1, 0, 2)
        addPetal(spec.left, 0, 1, 1)
        addPetal(spec.center, 1, 1, 0)
        addPetal(spec.right, 2, 1, 3)
        addPetal(spec.down, 1, 2, 4)

        val pop = flickCrossPopup ?: android.widget.PopupWindow(this).apply {
            isTouchable = false
            isFocusable = false
            isClippingEnabled = false
            setBackgroundDrawable(android.graphics.drawable.ColorDrawable(Color.TRANSPARENT))
            flickCrossPopup = this
        }
        pop.contentView = cross
        pop.width = cell * 3
        pop.height = cell * 3
        val loc = IntArray(2)
        anchor.getLocationInWindow(loc)
        val x = loc[0] + (anchor.width - cell * 3) / 2
        val y = loc[1] + (anchor.height - cell * 3) / 2 - dp(12)
        runCatching {
            if (pop.isShowing) {
                pop.update(x, y, cell * 3, cell * 3)
            } else {
                pop.showAtLocation(outerRoot, Gravity.NO_GRAVITY, x, y)
            }
        }
    }

    private fun handleJaFlickKana(spec: JaFlickKeySpec, dir: Int, chosen: String) {
        if (nativeHandle == 0L || sensitiveField) return
        mainHandler.removeCallbacks(aiPoller)
        dismissQuickMenuIfOpen()
        val now = SystemClock.elapsedRealtime()
        // Punctuation key (`、。?!`): commit composing first if needed, then emit Japanese punct cleanly!
        if (spec.keyIdx == 11) {
            jaFlickLastKeyIdx = -1
            if (currentSnapshot?.isComposing == true) {
                if (!flushComposingBeforeDirect()) return
            }
            commitDirectText(chosen)
            return
        }
        // Center tap on same key within 750ms -> Apple/Gboard tap-cycling (`あ→い→う→え→お→あ`)!
        if (dir == 0 && spec.keyIdx == jaFlickLastKeyIdx &&
            (now - jaFlickLastTapMs) <= 750L &&
            currentSnapshot?.isComposing == true
        ) {
            val cycle = spec.cycleOrder
            if (cycle.size > 1) {
                jaFlickTapCycleIdx = (jaFlickTapCycleIdx + 1) % cycle.size
                jaFlickLastTapMs = now
                // Delete previous kana and replace with next kana in cycle
                runCatching { XingYuNative.processKey(nativeHandle, 0xFF08, 0, false) }
                val raw = runCatching { XingYuNative.jaInputKana(nativeHandle, cycle[jaFlickTapCycleIdx]) }.getOrNull() ?: return
                val res = XingYuCoreHolder.parseKeyResult(raw)
                applyKeyResult(res)
                if (!res.handled) jaFlickLastKeyIdx = -1
                return
            }
        }
        jaFlickTapCycleIdx = 0
        jaFlickLastTapMs = now
        val raw = runCatching { XingYuNative.jaInputKana(nativeHandle, chosen) }.getOrNull() ?: return
        var res = XingYuCoreHolder.parseKeyResult(raw)
        // JA06: When 64-kana cap is reached, safely commit active Japanese composing first and retry the new kana!
        if (!res.handled && currentSnapshot?.isComposing == true) {
            if (flushComposingBeforeDirect()) {
                val retryRaw = runCatching { XingYuNative.jaInputKana(nativeHandle, chosen) }.getOrNull() ?: return
                res = XingYuCoreHolder.parseKeyResult(retryRaw)
            }
        }
        jaFlickLastKeyIdx = if (dir == 0 && res.handled) spec.keyIdx else -1
        applyKeyResult(res)
    }

    private fun handleJaDakuten() {
        if (nativeHandle == 0L || sensitiveField) return
        mainHandler.removeCallbacks(aiPoller)
        jaFlickLastKeyIdx = -1
        val raw = runCatching { XingYuNative.jaToggleDakuten(nativeHandle) }.getOrNull() ?: return
        applyKeyResult(XingYuCoreHolder.parseKeyResult(raw))
    }

    private fun updateJaFlick12DynamicState() {
        val composing = !sensitiveField && currentSnapshot?.isComposing == true
        jaFlickEnterBtn?.let { btn ->
            val lbl = if (composing) "確定" else resolveEnterLabel()
            if (!btn.text.contentEquals(lbl)) btn.text = lbl
        }
        updateQuickMenuToggleStyle()
    }

    private fun buildT9Keyboard(): View {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }
        val rowH = resolvedRowHeightDp()
        val gridHeightPx = dp(rowH * 3 + 12)

        // Upper 3-row T9 matrix: Left sidebar (syllables/punct) | Center 3x3 T9 | Right action column
        val upper = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                gridHeightPx
            ).apply {
                topMargin = dp(3)
            }
        }

        // Left scrollable sidebar
        val sideScroll = ScrollView(this).apply {
            isVerticalScrollBarEnabled = false
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1.15f).apply {
                setMargins(dp(2), dp(1), dp(3), dp(1))
            }
            background = roundedRect(
                fill = ColorUtils.setAlphaComponent(skin.panelBg, 225),
                stroke = ColorUtils.setAlphaComponent(skin.panelBorder, 140),
                radiusDp = 7f
            )
        }
        val sideList = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(2), dp(3), dp(2), dp(3))
        }
        t9SidebarList = sideList
        sideScroll.addView(sideList)
        upper.addView(sideScroll)

        // Center 3x3 T9 digit pad
        val centerPad = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 3.85f)
        }
        val t9Rows = listOf(
            listOf(1 to "分词", 2 to "ABC", 3 to "DEF"),
            listOf(4 to "GHI", 5 to "JKL", 6 to "MNO"),
            listOf(7 to "PQRS", 8 to "TUV", 9 to "WXYZ"),
        )
        t9Rows.forEachIndexed { rIdx, rowItems ->
            val r = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    0,
                    1f
                ).apply {
                    if (rIdx > 0) topMargin = dp(4)
                }
            }
            rowItems.forEach { (digit, letters) ->
                val isKey1 = digit == 1
                val display = if (isKey1) {
                    if (currentSnapshot?.isComposing == true) "分词" else "，"
                } else {
                    letters
                }
                val btn = makeKeyButton(
                    label = display,
                    weight = 1f,
                    isSpecial = isKey1,
                    cornerHint = digit.toString(),
                    showPopup = !isKey1,
                    onLongPress = { handleEngineDigitKey(('0'.code + digit).toChar()) }
                ) {
                    if (isKey1) {
                        if (currentSnapshot?.isComposing == true) {
                            sendNativeKey('1'.code, 0)
                        } else {
                            handlePunctKey(',')
                        }
                    } else {
                        sendNativeKey(('0'.code + digit), 0)
                    }
                }
                if (isKey1) t9Key1Btn = btn
                r.addView(btn)
            }
            centerPad.addView(r)
        }
        upper.addView(centerPad)

        // Right action column (Backspace / Clear or '？' / Enter)
        val rightCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1.15f)
        }
        val bs = makeBackspaceButton(1f).apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                setMargins(dp(3), dp(1), dp(2), dp(3))
            }
        }
        val clearOrQ = makeKeyButton(
            label = if (currentSnapshot?.isComposing == true) "重输" else "？",
            weight = 1f,
            isSpecial = true
        ) {
            if (currentSnapshot?.isComposing == true) {
                sendNativeKey(0xFF1B, 0)
            } else {
                handlePunctKey('?')
            }
        }.apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                setMargins(dp(3), dp(2), dp(2), dp(3))
            }
        }
        t9ClearBtn = clearOrQ
        val ent = makeKeyButton(resolveEnterLabel(), 1f, isPrimary = true) { handleEnterKey() }.apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f).apply {
                setMargins(dp(3), dp(2), dp(2), dp(1))
            }
        }
        t9EnterBtn = ent
        enterKeyBtn = ent
        rightCol.addView(bs)
        rightCol.addView(clearOrQ)
        rightCol.addView(ent)
        upper.addView(rightCol)
        box.addView(upper)

        // Bottom row: 123 | Emoji | 空格 (with slide cursor) | 26键
        box.addView(makeKeyRow().apply {
            addView(makeKeyButton("123", 1.25f, isSpecial = true) {
                panelMode = PanelMode.NUMBERS
                rebuildBody()
            })
            val t9Emoji = makeKeyButton("", 1.1f, isSpecial = true) {
                quickMenuOpen = false
                candidateGridExpanded = false
                panelMode = PanelMode.EMOJI
                renderTopArea()
                rebuildBody()
            }.apply {
                contentDescription = "表情"
                (this as? KeyCapView)?.let { cap ->
                    cap.centerIconSizeDp = 20.5f
                    cap.centerIcon = EmojiIconDrawable(skin.textColor)
                }
            }
            emojiKeyBtn = t9Emoji
            addView(t9Emoji)
            val t9Badge = if (currentSnapshot?.isTraditional == true) "九·繁" else "九"
            val spBtn = makeSpaceKeyButton("空格", 4.1f, t9Badge)
            spaceKeyBtn = spBtn
            addView(spBtn)
            addView(makeKeyButton("26键", 1.35f, isSpecial = true) {
                switchMobileLayout("qwerty")
            })
        })

        updateT9DynamicState()
        return box
    }

    private fun updateT9DynamicState() {
        val snap = currentSnapshot
        val composing = !sensitiveField && snap?.isComposing == true
        t9Key1Btn?.text = if (composing) "分词" else "，"
        t9ClearBtn?.text = if (composing) "重输" else "？"
        t9EnterBtn?.let { btn ->
            setAdaptiveKeyLabel(btn, resolveEnterLabel())
        }
        spaceKeyBtn?.let { btn ->
            val t9Badge = if (snap?.isTraditional == true) "九·繁" else "九"
            if (!btn.text.contentEquals("空格")) btn.text = "空格"
            if (btn is KeyCapView && btn.bottomRightBadge != t9Badge) {
                btn.bottomRightBadge = t9Badge
                btn.invalidate()
            }
        }
        updateQuickMenuToggleStyle()
        val list = t9SidebarList ?: return
        list.removeAllViews()
        val t9Syls = if (composing) snap?.t9Syllables.orEmpty() else emptyList()
        if (t9Syls.isNotEmpty()) {
            t9Syls.forEach { syl ->
                val tv = TextView(this).apply {
                    text = syl
                    typeface = Typeface.DEFAULT_BOLD
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                    setTextColor(skin.hiliteText)
                    gravity = Gravity.CENTER
                    isSoundEffectsEnabled = false
                    isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
                    setPadding(dp(2), dp(7), dp(2), dp(7))
                    layoutParams = LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT
                    ).apply { bottomMargin = dp(3) }
                    applyCandidatePressBg(
                        this,
                        normalFill = skin.hiliteBg,
                        stroke = Color.TRANSPARENT,
                        fgColor = skin.hiliteText,
                        radiusDp = 6f
                    )
                    setOnClickListener {
                        performHaptic(it)
                        pickT9SyllableAction(syl)
                    }
                }
                list.addView(tv)
            }
        } else {
            val quickPuncts = listOf("，", "。", "？", "！", "、", "：", "；", "～")
            quickPuncts.forEach { p ->
                val tv = TextView(this).apply {
                    text = p
                    typeface = Typeface.DEFAULT
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
                    setTextColor(skin.textColor)
                    gravity = Gravity.CENTER
                    applyCandidatePressBg(this, normalFill = Color.TRANSPARENT, fgColor = skin.textColor, radiusDp = 6f)
                    setPadding(dp(2), dp(6), dp(2), dp(6))
                    layoutParams = LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT
                    )
                    setOnClickListener {
                        performHaptic(it)
                        commitDirectText(p)
                    }
                }
                list.addView(tv)
            }
        }
    }

    private fun resolveSpaceTitleAndBadge(snap: CompositionSnapshot?): Pair<String, String> = when {
        sensitiveField -> "安全输入" to ""
        snap?.isAsciiMode == true -> "space" to "EN"
        snap?.isJaMode == true -> "空白" to "日"
        snap?.isTraditional == true -> "空格" to "繁"
        else -> "空格" to (if (inputModeLabel == "全拼") "拼" else "双")
    }

    private fun updateSpaceButtonDisplay(btn: TextView, title: String, badge: String) {
        if (!btn.text.contentEquals(title)) {
            btn.text = title
            btn.setTextSize(TypedValue.COMPLEX_UNIT_SP, if (title.length > 3) 13f else 16f)
        }
        if (btn is KeyCapView && btn.bottomRightBadge != badge) {
            btn.bottomRightBadge = badge
            btn.invalidate()
        }
    }

    private fun updateLettersKeyboardDynamicLabels() {
        if (currentBodyKind != PanelMode.LETTERS.name) return
        val upper = shiftState > 0
        for ((ch, tv) in letterKeyViews) {
            val want = if (upper) ch.uppercaseChar().toString() else ch.toString()
            if (!tv.text.contentEquals(want)) tv.text = want
        }
        shiftKeyBtn?.let { btn ->
            styleKeyButton(btn, isSpecial = shiftState == 0, isPrimary = shiftState > 0)
            (btn as? KeyCapView)?.let { cap ->
                cap.centerIconSizeDp = 21f
                cap.centerIcon = ShiftIconDrawable(
                    shiftState = shiftState,
                    tintColor = if (shiftState > 0) accentTextColor() else skin.textColor,
                )
                cap.invalidate()
            }
        }
        emojiKeyBtn?.let { btn ->
            (btn as? KeyCapView)?.let { cap ->
                cap.centerIconSizeDp = 20.5f
                cap.centerIcon = EmojiIconDrawable(skin.textColor)
                cap.invalidate()
            }
        }
        val snap = currentSnapshot
        val isEn = sensitiveField || (snap?.isAsciiMode == true)
        val commaLabel = when {
            isEn -> ","
            snap?.isJaMode == true -> "、"
            else -> "，"
        }
        commaKeyBtn?.let { if (!it.text.contentEquals(commaLabel)) it.text = commaLabel }
        val (spaceTitle, spaceBadge) = resolveSpaceTitleAndBadge(snap)
        spaceKeyBtn?.let { updateSpaceButtonDisplay(it, spaceTitle, spaceBadge) }
        val punctLabel = if (isEn) "." else "。"
        punctKeyBtn?.let { if (!it.text.contentEquals(punctLabel)) it.text = punctLabel }
        val enterLabel = resolveEnterLabel()
        enterKeyBtn?.let {
            setAdaptiveKeyLabel(it, enterLabel)
        }
        updateQuickMenuToggleStyle()
    }

    private fun slotWeightForCandidate(text: String, maxCols: Int): Int {
        val len = text.length
        return when {
            len <= 2 -> 1
            len <= 4 -> minOf(2, maxCols)
            len <= 7 -> minOf(3, maxCols)
            else -> minOf(4, maxCols)
        }
    }

    private fun buildExpandedCandidateGrid(): View {
        val snap = currentSnapshot ?: return buildLettersKeyboard()
        val rowH = resolvedRowHeightDp()
        val totalHeightPx = dp(rowH * 4 + 16)
        val cols = if (resources.configuration.smallestScreenWidthDp >= 600) 8 else 6
        val allIndexed = snap.candidates.mapIndexed { i, c -> i to c }
        val filtered = when (expandedFilterTab) {
            1 -> allIndexed.filter { it.second.text.length >= 2 }.ifEmpty { allIndexed }
            2 -> allIndexed.filter { it.second.text.length == 1 }.ifEmpty { allIndexed }
            else -> allIndexed
        }

        // Pack into single-line adaptive rows (1:1 system-native hairline sheet: zero cards, zero pagination footer!)
        val rows = ArrayList<List<Triple<Int, CandidateItem, Int>>>()
        var cur = ArrayList<Triple<Int, CandidateItem, Int>>()
        var used = 0
        for ((idx, cand) in filtered) {
            val w = slotWeightForCandidate(cand.text, cols)
            if (used + w > cols && cur.isNotEmpty()) {
                rows.add(cur)
                cur = ArrayList()
                used = 0
            }
            cur.add(Triple(idx, cand, w))
            used += w
            if (used >= cols) {
                rows.add(cur)
                cur = ArrayList()
                used = 0
            }
        }
        if (cur.isNotEmpty()) rows.add(cur)

        // F14: Use native Android ListView + BaseAdapter recycling so 160+ candidates render lazily at 60fps with zero jank!
        val renderedRev = currentRevision
        val isHc = skin.id == "high_contrast"
        val hiFill = when {
            isHc -> skin.hiliteBg
            skin.isDark -> ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.22f)
            else -> Color.WHITE
        }
        val hiText = if (isHc) skin.hiliteText else skin.textColor
        val hairlineColor = ColorUtils.setAlphaComponent(skin.dividerColor, 125)
        val service = this

        val listView = android.widget.ListView(this).apply {
            divider = android.graphics.drawable.ColorDrawable(hairlineColor)
            dividerHeight = dp(0.5f).coerceAtLeast(1)
            selector = android.graphics.drawable.ColorDrawable(Color.TRANSPARENT)
            isVerticalScrollBarEnabled = true
            setPadding(dp(4), 0, dp(4), dp(4))
            clipToPadding = false
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                totalHeightPx
            )
            adapter = object : android.widget.BaseAdapter() {
                override fun getCount(): Int = rows.size
                override fun getItem(position: Int): Any = rows[position]
                override fun getItemId(position: Int): Long = position.toLong()
                override fun getView(position: Int, convertView: View?, parent: ViewGroup?): View {
                    val rowItems = rows[position]
                    val rowView = (convertView as? LinearLayout) ?: LinearLayout(service).apply {
                        orientation = LinearLayout.HORIZONTAL
                        gravity = Gravity.CENTER_VERTICAL
                        weightSum = cols.toFloat()
                        layoutParams = android.widget.AbsListView.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT,
                            dp(44)
                        )
                    }
                    // Pool child TextViews across recycled rows to avoid per-scroll allocations
                    while (rowView.childCount < rowItems.size) {
                        rowView.addView(TextView(service).apply {
                            setTextSize(TypedValue.COMPLEX_UNIT_SP, 18.5f)
                            isSingleLine = true
                            ellipsize = TextUtils.TruncateAt.END
                            gravity = Gravity.CENTER
                            setPadding(dp(6), dp(4), dp(6), dp(4))
                        })
                    }
                    for (i in 0 until rowView.childCount) {
                        val cell = rowView.getChildAt(i) as TextView
                        if (i >= rowItems.size) {
                            cell.visibility = View.GONE
                            continue
                        }
                        val (origIdx, cand, span) = rowItems[i]
                        val isTopHi = expandedFilterTab == 0 && origIdx == snap.highlightedIndex
                        cell.visibility = View.VISIBLE
                        val showCmt = cand.comment.isNotEmpty() &&
                            (cand.kind == "radical" || snap.chaifenActive || showCommentBadges || cand.kind == "ai_mixed" || cand.kind == "ja_convert")
                        if (showCmt) {
                            val combined = "${cand.text} ${cand.comment}"
                            val sp = android.text.SpannableString(combined)
                            val cStart = cand.text.length + 1
                            sp.setSpan(android.text.style.RelativeSizeSpan(0.62f), cStart, combined.length, android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                            sp.setSpan(android.text.style.ForegroundColorSpan(skin.commentColor), cStart, combined.length, android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                            cell.text = sp
                        } else {
                            cell.text = cand.text
                        }
                        val curFg = if (isTopHi) hiText else skin.textColor
                        cell.typeface = if (isTopHi) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                        cell.setTextColor(curFg)
                        applyCandidatePressBg(
                            cell,
                            normalFill = if (isTopHi) hiFill else Color.TRANSPARENT,
                            stroke = Color.TRANSPARENT,
                            fgColor = curFg,
                            radiusDp = 8f
                        )
                        val lp = (cell.layoutParams as? LinearLayout.LayoutParams) ?: LinearLayout.LayoutParams(0, dp(36), span.toFloat())
                        lp.width = 0
                        lp.height = dp(36)
                        lp.weight = span.toFloat()
                        lp.setMargins(dp(2), 0, dp(2), 0)
                        cell.layoutParams = lp
                        cell.setOnClickListener {
                            performHaptic(it)
                            commitCandidateAt(origIdx, renderedRev)
                        }
                        cell.setOnLongClickListener {
                            performHaptic(it)
                            showCandidateActionMenu(snap, origIdx, cand)
                            true
                        }
                    }
                    return rowView
                }
            }
        }
        return listView
    }

    private inner class AdaptiveQwertyContainer(context: android.content.Context) : LinearLayout(context) {
        private var redirectDx: Float = 0f
        private var redirectDy: Float = 0f
        private var redirectedPointerId: Int = MotionEvent.INVALID_POINTER_ID

        private fun dispatchWithPointerOffset(ev: MotionEvent, ptrId: Int, dx: Float, dy: Float): Boolean {
            val count = ev.pointerCount
            if (count == 1 && ev.getPointerId(0) == ptrId) {
                val copy = MotionEvent.obtain(ev)
                copy.offsetLocation(dx, dy)
                val r = super.dispatchTouchEvent(copy)
                copy.recycle()
                return r
            }
            val props = Array(count) { MotionEvent.PointerProperties() }
            val coords = Array(count) { MotionEvent.PointerCoords() }
            var found = false
            for (i in 0 until count) {
                ev.getPointerProperties(i, props[i])
                ev.getPointerCoords(i, coords[i])
                if (props[i].id == ptrId) {
                    coords[i].x += dx
                    coords[i].y += dy
                    found = true
                }
            }
            if (!found) return super.dispatchTouchEvent(ev)
            val copy = MotionEvent.obtain(
                ev.downTime, ev.eventTime, ev.action, count, props, coords,
                ev.metaState, ev.buttonState, ev.xPrecision, ev.yPrecision,
                ev.deviceId, ev.edgeFlags, ev.source, ev.flags
            )
            val r = super.dispatchTouchEvent(copy)
            copy.recycle()
            return r
        }

        override fun dispatchTouchEvent(ev: MotionEvent): Boolean {
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    redirectedPointerId = MotionEvent.INVALID_POINTER_ID
                    redirectDx = 0f
                    redirectDy = 0f
                    if (adaptiveTouchHitboxEnabled && !sensitiveField && letterKeyViews.size >= 20) {
                        val shift = resolveAdaptiveTouchOffset(this, ev.x, ev.y)
                        if (shift != null) {
                            redirectDx = shift.first
                            redirectDy = shift.second
                            redirectedPointerId = ev.getPointerId(0)
                        }
                    }
                }
                MotionEvent.ACTION_POINTER_UP -> {
                    val idx = ev.actionIndex
                    if (redirectedPointerId != MotionEvent.INVALID_POINTER_ID &&
                        ev.getPointerId(idx) == redirectedPointerId
                    ) {
                        val ptrId = redirectedPointerId
                        val dx = redirectDx
                        val dy = redirectDy
                        redirectedPointerId = MotionEvent.INVALID_POINTER_ID
                        redirectDx = 0f
                        redirectDy = 0f
                        return dispatchWithPointerOffset(ev, ptrId, dx, dy)
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (redirectedPointerId != MotionEvent.INVALID_POINTER_ID) {
                        val ptrId = redirectedPointerId
                        val dx = redirectDx
                        val dy = redirectDy
                        redirectedPointerId = MotionEvent.INVALID_POINTER_ID
                        redirectDx = 0f
                        redirectDy = 0f
                        return dispatchWithPointerOffset(ev, ptrId, dx, dy)
                    }
                }
            }
            if (redirectedPointerId != MotionEvent.INVALID_POINTER_ID) {
                return dispatchWithPointerOffset(ev, redirectedPointerId, redirectDx, redirectDy)
            }
            return super.dispatchTouchEvent(ev)
        }
    }

    private fun refreshNextKeyWeights() {
        val h = nativeHandle
        if (h == 0L || sensitiveField || !adaptiveTouchHitboxEnabled) {
            nextKeyWeights = FloatArray(26) { 0.5f }
            return
        }
        val arr = runCatching { XingYuNative.getNextKeyWeights(h) }.getOrNull()
        if (arr != null && arr.size == 26) {
            nextKeyWeights = arr
        }
    }

    /// Pillar 3: Invisible Voronoi / gravity-weighted adaptive touch resolution for 26-key QWERTY.
    /// Protects the inner 52% core of every key so intentional centered taps NEVER redirect,
    /// while gently pulling ambiguous edge/inter-key taps toward high-probability next letters.
    private fun resolveAdaptiveTouchOffset(container: View, x: Float, y: Float): Pair<Float, Float>? {
        val vg = container as? ViewGroup ?: return null
        val letterSet = HashSet<View>(letterKeyViews.size)
        var geoView: TextView? = null
        var minY = Float.MAX_VALUE
        var maxY = Float.MIN_VALUE
        for ((_, tv) in letterKeyViews) {
            letterSet.add(tv)
            val row = tv.parent as? View ?: continue
            if (row.parent !== container) continue
            val l = (row.left + tv.left).toFloat()
            val t = (row.top + tv.top).toFloat()
            val w = tv.width.toFloat()
            val h = tv.height.toFloat()
            if (w <= 4f || h <= 4f) continue
            if (t < minY) minY = t
            if (t + h > maxY) maxY = t + h
            if (x >= l && x <= l + w && y >= t && y <= t + h) {
                geoView = tv
                val cx = l + w * 0.5f
                val cy = t + h * 0.5f
                // Inner 52% core dead-zone: never hijack an explicit centered tap!
                if (kotlin.math.abs(x - cx) <= w * 0.26f && kotlin.math.abs(y - cy) <= h * 0.26f) {
                    return null
                }
            }
        }
        if (y < minY - dp(2) || y > maxY + dp(2)) return null

        // Never steal taps that landed inside ANY non-letter button (Shift, Backspace, Row 4 controls)!
        if (geoView == null) {
            for (rIdx in 0 until vg.childCount) {
                val row = vg.getChildAt(rIdx) as? ViewGroup ?: continue
                if (y < row.top || y > row.bottom) continue
                for (cIdx in 0 until row.childCount) {
                    val child = row.getChildAt(cIdx)
                    if (child in letterSet) continue
                    val l = (row.left + child.left).toFloat()
                    val t = (row.top + child.top).toFloat()
                    if (x >= l && x <= l + child.width && y >= t && y <= t + child.height) {
                        return null
                    }
                }
            }
        }

        var bestView: TextView? = null
        var bestCx = 0f
        var bestCy = 0f
        var bestScore = Float.MAX_VALUE
        for ((ch, tv) in letterKeyViews) {
            val row = tv.parent as? View ?: continue
            if (row.parent !== container) continue
            val w = tv.width.toFloat()
            val h = tv.height.toFloat()
            if (w <= 4f || h <= 4f) continue
            val cx = row.left + tv.left + w * 0.5f
            val cy = row.top + tv.top + h * 0.5f
            val dx = (x - cx) / w
            val dy = (y - cy) / h
            if (kotlin.math.abs(dx) > 1.15f || kotlin.math.abs(dy) > 0.95f) continue
            val dist = kotlin.math.hypot(dx.toDouble(), dy.toDouble()).toFloat()
            val idx = ch.code - 'a'.code
            val wt = if (idx in 0..25) nextKeyWeights[idx] else 0.5f
            val eff = dist - 0.36f * (wt - 0.5f)
            if (eff < bestScore) {
                bestScore = eff
                bestView = tv
                bestCx = cx
                bestCy = cy
            }
        }
        // Only redirect when touch fell on a letter key (or inter-key gap between letters) AND winner differs!
        if (bestView == null || bestView === geoView) return null
        return (bestCx - x) to (bestCy - y)
    }

    private fun buildLettersKeyboard(): View {
        val box = AdaptiveQwertyContainer(this).apply {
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
            val sBtn = makeKeyButton(
                label = "",
                weight = 1.45f,
                isSpecial = shiftState == 0,
                isPrimary = shiftState > 0,
                isPrimaryNow = { shiftState > 0 },
            ) {
                val now = System.currentTimeMillis()
                val snap = currentSnapshot
                val allowCapsLock = sensitiveField || (snap != null && !snap.isComposing && snap.isAsciiMode) || nativeHandle == 0L
                shiftIsAuto = false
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
            }.apply {
                contentDescription = "大小写切换"
                (this as? KeyCapView)?.let { cap ->
                    cap.centerIconSizeDp = 21f
                    cap.centerIcon = ShiftIconDrawable(
                        shiftState = shiftState,
                        tintColor = if (shiftState > 0) accentTextColor() else skin.textColor,
                    )
                }
            }
            shiftKeyBtn = sBtn
            addView(sBtn)
            rows[2].forEach { k -> addView(makeLetterKey(k, upper)) }
            addView(makeBackspaceButton(1.45f))
        })

        // Row 4: 123 | Emoji | , | Space (dynamic mode label) | 。/. | Enter
        val snap = currentSnapshot
        val isEn = sensitiveField || (snap?.isAsciiMode == true)
        val (spaceLabel, spaceBadge) = resolveSpaceTitleAndBadge(snap)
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
            val eKeyBtn = makeKeyButton("", 1.05f, isSpecial = true) {
                quickMenuOpen = false
                candidateGridExpanded = false
                panelMode = PanelMode.EMOJI
                renderTopArea()
                rebuildBody()
            }.apply {
                contentDescription = "表情"
                (this as? KeyCapView)?.let { cap ->
                    cap.centerIconSizeDp = 20.5f
                    cap.centerIcon = EmojiIconDrawable(skin.textColor)
                }
            }
            emojiKeyBtn = eKeyBtn
            addView(eKeyBtn)
            val cBtn = makeKeyButton(commaKey, 0.85f, showPopup = true) {
                handlePunctKey(',')
            }
            commaKeyBtn = cBtn
            addView(cBtn)
            val spBtn = makeSpaceKeyButton(spaceLabel, 3.85f, spaceBadge)
            spaceKeyBtn = spBtn
            addView(spBtn)
            val pBtn = makeKeyButton(punctKey, 0.85f, showPopup = true) {
                handlePunctKey('.')
            }
            punctKeyBtn = pBtn
            addView(pBtn)
            val eBtn = makeKeyButton(resolveEnterLabel(), 1.85f, isPrimary = true) {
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
                    val explicitHalfWidthOnZh = numbersAsciiSubPage || (!isEn && (sym == "." || sym == ":"))
                    addView(makeKeyButton(sym, 1f, showPopup = true) {
                        handleNumbersSymbolKey(sym, explicitHalfWidthOnZh)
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
        val rowH = resolvedRowHeightDp()
        val scroll = ScrollView(this).apply {
            isVerticalScrollBarEnabled = false
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(rowH * 3 + 12)
            )
        }
        val rowsBox = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val rows = listOf(
            listOf("α", "β", "γ", "δ", "ε", "θ", "λ", "μ", "π", "σ"),
            listOf("ω", "Ω", "Δ", "∑", "∫", "∞", "√", "±", "≠", "≈"),
            listOf("≥", "≤", "×", "÷", "°", "℃", "→", "←", "↑", "↓"),
            listOf("✅", "❌", "★", "☆", "△", "▲", "¥", "$", "€", "£"),
        )
        rows.forEach { r ->
            rowsBox.addView(makeKeyRow().apply {
                r.forEach { sym ->
                    addView(makeKeyButton(sym, 1f) { commitDirectText(sym) })
                }
            })
        }
        scroll.addView(rowsBox)
        box.addView(scroll)
        box.addView(makeKeyRow().apply {
            addView(makeKeyButton("返回", 1.4f, isPrimary = true) {
                panelMode = PanelMode.LETTERS
                rebuildBody()
            })
            addView(makeKeyButton("123", 1.15f, isSpecial = true) {
                panelMode = PanelMode.NUMBERS
                rebuildBody()
            })
            // AND12: Direct entry to full native accented-letter picker (ă, ě, ı, ű, é, ö, ü, ñ, ß...)
            addView(makeKeyButton("变音é", 1.35f, isSpecial = true) {
                if (!sensitiveField) {
                    toggleModeCmd(4)
                }
            })
            val symEmoji = makeKeyButton("", 1.05f, isSpecial = true) {
                quickMenuOpen = false
                candidateGridExpanded = false
                panelMode = PanelMode.EMOJI
                renderTopArea()
                rebuildBody()
            }.apply {
                contentDescription = "表情"
                (this as? KeyCapView)?.let { cap ->
                    cap.centerIconSizeDp = 20.5f
                    cap.centerIcon = EmojiIconDrawable(skin.textColor)
                }
            }
            addView(symEmoji)
            addView(makeBackspaceButton(1.25f))
        })
        return box
    }

    private fun buildClipboardPanel(): View {
        captureSystemClipboard(markFresh = false)
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val rowH = resolvedRowHeightDp()
        val scroll = ScrollView(this).apply {
            isVerticalScrollBarEnabled = true
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(rowH * 3 + 12)
            )
        }
        val listBox = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(4), dp(4), dp(4), dp(4))
        }
        val cardBg = if (skin.isDark) {
            ColorUtils.blendARGB(skin.panelBg, Color.WHITE, 0.14f)
        } else {
            Color.WHITE
        }
        val cardStroke = ColorUtils.setAlphaComponent(skin.dividerColor, 140)

        val liveSensKey = if (freshClipSensitive && freshClipHasLiveSensitive) freshClipKey else null
        if (liveSensKey != null) {
            val sensCard = TextView(this).apply {
                text = "🔒 敏感剪贴板内容（点按实时读取粘贴，不保留历史）"
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                setTextColor(skin.hiliteText)
                setPadding(dp(12), dp(10), dp(12), dp(10))
                applyRoundedBg(this, fill = skin.hiliteBg, stroke = skin.hiliteBorder, radiusDp = 8f)
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT
                ).apply { bottomMargin = dp(6) }
                setOnClickListener {
                    performHaptic(it)
                    pasteVerifiedLiveClipboard(expectedKey = liveSensKey, fallbackToHistory = false)
                }
            }
            listBox.addView(sensCard)
        }

        if (clipboardHistory.isEmpty() && liveSensKey == null) {
            listBox.addView(TextView(this).apply {
                text = "暂无剪贴板内容\n在其他应用复制文字后，可直接点按顶栏或此处一键粘贴（纯内存暂存，不落盘、不上传）"
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                setTextColor(skin.labelColor)
                gravity = Gravity.CENTER
                setPadding(dp(16), dp(28), dp(16), dp(28))
            })
        } else {
            clipboardHistory.forEach { itemText ->
                val card = TextView(this).apply {
                    text = when {
                        itemText.isBlank() -> "(空白字符 ×${itemText.length})"
                        itemText.length > 240 -> safePrefixUtf16(itemText, 240) + "…"
                        else -> itemText
                    }
                    maxLines = 2
                    ellipsize = TextUtils.TruncateAt.END
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                    setTextColor(skin.textColor)
                    setPadding(dp(12), dp(10), dp(12), dp(10))
                    applyRoundedBg(this, fill = cardBg, stroke = cardStroke, radiusDp = 8f)
                    layoutParams = LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT,
                        LinearLayout.LayoutParams.WRAP_CONTENT
                    ).apply { bottomMargin = dp(6) }
                    setOnClickListener {
                        performHaptic(it)
                        pasteClipboardText(itemText)
                    }
                    setOnLongClickListener {
                        performHaptic(it)
                        clipboardHistory.remove(itemText)
                        if (freshClipRawHash != null && freshClipRawHash == sha256Text(itemText)) {
                            freshClipDismissed = true
                        }
                        rebuildBody()
                        updateTopVoiceMicStyle()
                        true
                    }
                }
                listBox.addView(card)
            }
        }
        scroll.addView(listBox)
        box.addView(scroll)

        box.addView(makeKeyRow().apply {
            addView(makeKeyButton("返回键盘", 2.0f, isPrimary = true) {
                panelMode = PanelMode.LETTERS
                updateTopVoiceMicStyle()
                rebuildBody()
            })
            addView(makeKeyButton("粘贴最新", 1.6f, isSpecial = true) {
                pasteVerifiedLiveClipboard(expectedKey = null, fallbackToHistory = true)
            })
            addView(makeKeyButton("清空", 1.2f, isSpecial = true) {
                clipboardHistory.clear()
                freshClipDismissed = true
                updateTopVoiceMicStyle()
                renderTopArea()
                rebuildBody()
            })
        })
        return box
    }

    private fun buildEmojiPanel(): View {
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val rowH = resolvedRowHeightDp()
        val scroll = ScrollView(this).apply {
            isVerticalScrollBarEnabled = false
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(rowH * 3 + 12)
            )
        }
        val rowsBox = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val rows = listOf(
            listOf("😀", "😄", "😁", "😆", "😅", "🤣", "😂", "🙂", "😉", "😊"),
            listOf("😍", "🥰", "😘", "😋", "😎", "🥳", "🤩", "🤔", "🤗", "🤭"),
            listOf("🥹", "😭", "😢", "😮", "😳", "🥺", "😤", "😡", "😴", "🤯"),
            listOf("👍", "👎", "👌", "✌️", "🤝", "🙏", "👏", "🙌", "💪", "🫶"),
            listOf("❤️", "🧡", "💛", "💚", "💙", "💜", "🔥", "✨", "⭐", "💯"),
            listOf("🎉", "🎊", "🎁", "🚀", "💡", "⚡", "📌", "✅", "❌", "⚠️"),
            listOf("💻", "📱", "🎧", "📷", "🎮", "🎓", "📊", "📝", "📅", "🔔"),
            listOf("☕", "🧋", "🍜", "🍣", "🍰", "🍺", "🌸", "🌙", "☀️", "🌈"),
        )
        rows.forEach { r ->
            rowsBox.addView(makeKeyRow().apply {
                r.forEach { emoji ->
                    addView(makeKeyButton(emoji, 1f) { commitDirectText(emoji) })
                }
            })
        }
        scroll.addView(rowsBox)
        box.addView(scroll)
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

    private fun resolvedRowHeightDp(): Int {
        if (isLandscape) return 38
        return when (keyboardHeightMode) {
            "compact" -> 42
            "tall" -> 54
            else -> 48
        }
    }

    private fun makeKeyRow(): LinearLayout {
        val rowHeightDp = resolvedRowHeightDp()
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
        val topDigit = TOP_ROW_DIGITS[ch]
        val longSym = LETTER_LONG_SYMBOLS[ch]
        // AND11: Top-row digits (q..p -> 1..0) take priority on long-press; accent picker stays accessible
        // on a/c/n/s long-press, long-press "符", and the "变音 é" button inside the symbols panel!
        val longAction: (() -> Unit)? = when {
            topDigit != null -> {
                { handleEngineDigitKey(topDigit[0]) }
            }
            hasAccent -> {
                {
                    if (quickMenuOpen) {
                        quickMenuOpen = false
                        renderTopArea()
                    }
                    inlineAccentTarget = if (shiftState > 0) ch.uppercaseChar() else ch
                    renderInlineAccentStrip()
                }
            }
            longSym != null -> {
                { handleNumbersSymbolKey(longSym, false) }
            }
            else -> null
        }
        val btn = makeKeyButton(
            label = display,
            weight = 1f,
            cornerHint = topDigit ?: "",
            showPopup = true,
            onLongPress = longAction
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
        val keyFg = if (isPrimary) accentTextColor() else skin.textColor
        val keyBg = if (isPressed) {
            when {
                isPrimary -> {
                    val primaryPressed = ColorUtils.blendARGB(
                        baseBg,
                        if (keyFg == Color.WHITE) Color.BLACK else Color.WHITE,
                        0.22f
                    )
                    ensureKeyContrastColor(primaryPressed, keyFg, towardWhite = keyFg != Color.WHITE)
                }
                skin.isDark -> ensureKeyContrastColor(
                    ColorUtils.blendARGB(baseBg, Color.BLACK, 0.36f),
                    keyFg,
                    towardWhite = false
                )
                isSpecial -> ensureKeyContrastColor(
                    ColorUtils.blendARGB(baseBg, Color.parseColor("#334155"), 0.26f),
                    keyFg,
                    towardWhite = true
                )
                else -> ensureKeyContrastColor(
                    ColorUtils.blendARGB(baseBg, Color.parseColor("#64748B"), 0.30f),
                    keyFg,
                    towardWhite = true
                )
            }
        } else {
            baseBg
        }
        val keyStroke = if (isPrimary) Color.TRANSPARENT else ColorUtils.setAlphaComponent(skin.panelBorder, 150)
        tv.setTextColor(keyFg)
        applyRoundedBg(tv, keyBg, keyStroke, 7f)
    }

    private fun computeMaxKeyLabelSp(label: String): Int {
        val hasCjk = label.any { it.code >= 0x2E80 }
        return when {
            label.length >= 4 || (hasCjk && label.length >= 3) -> 13
            hasCjk && label.length == 2 -> 15
            label.length == 3 -> 15
            else -> 18
        }
    }

    private fun setAdaptiveKeyLabel(tv: TextView, label: String) {
        val maxSp = computeMaxKeyLabelSp(label)
        val minSp = if (maxSp <= 13) 9 else 10
        tv.maxLines = 1
        tv.includeFontPadding = false
        tv.setPadding(dp(3), 0, dp(3), 0)
        tv.setAutoSizeTextTypeUniformWithConfiguration(minSp, maxSp, 1, TypedValue.COMPLEX_UNIT_SP)
        if (!tv.text.contentEquals(label)) {
            tv.text = label
        }
    }

    private fun makeKeyButton(
        label: String,
        weight: Float,
        isSpecial: Boolean = false,
        isPrimary: Boolean = false,
        cornerHint: String = "",
        showPopup: Boolean = false,
        isPrimaryNow: (() -> Boolean)? = null,
        onLongPress: (() -> Unit)? = null,
        onClick: () -> Unit,
    ): TextView {
        return KeyCapView(this, cornerHint).apply {
            typeface = Typeface.DEFAULT
            gravity = Gravity.CENTER
            if (label.isEmpty()) {
                text = ""
            } else if (label == "⚙") {
                text = label
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 17.5f)
            } else {
                setAdaptiveKeyLabel(this, label)
            }
            isClickable = true
            isSoundEffectsEnabled = false
            isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
            val curPrimary0 = isPrimaryNow?.invoke() ?: isPrimary
            val curSpecial0 = if (isPrimaryNow != null) !curPrimary0 else isSpecial
            styleKeyButton(this, isSpecial = curSpecial0, isPrimary = curPrimary0)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, weight).apply {
                setMargins(dp(2.5f), dp(1), dp(2.5f), dp(1))
            }
            // TalkBack & accessibility click path; physical touch calls v.performClick() on valid ACTION_UP
            setOnClickListener { onClick() }
            var longFired = false
            var cancelled = false
            var downSessionGen = -1L
            var pressVisualGen = 0L
            var unpressRunnable: Runnable? = null
            val applyStyleNow: (Boolean) -> Unit = { pressed ->
                val curPrimary = isPrimaryNow?.invoke() ?: isPrimary
                val curSpecial = if (isPrimaryNow != null) !curPrimary else isSpecial
                styleKeyButton(this, isSpecial = curSpecial, isPrimary = curPrimary, isPressed = pressed)
            }
            val clearPressStyle: (Long) -> Unit = { delayMs ->
                unpressRunnable?.let { mainHandler.removeCallbacks(it) }
                unpressRunnable = null
                val seq = ++pressVisualGen
                if (delayMs <= 0L) {
                    applyStyleNow(false)
                } else {
                    val r = Runnable {
                        if (seq == pressVisualGen) {
                            applyStyleNow(false)
                        }
                    }
                    unpressRunnable = r
                    mainHandler.postDelayed(r, delayMs)
                }
            }
            val longRunnable = if (onLongPress != null) {
                Runnable {
                    if (cancelled || downSessionGen != inputSessionGen || !isInputViewShown) {
                        hideKeyPopup()
                        clearPressStyle(0L)
                        return@Runnable
                    }
                    longFired = true
                    hideKeyPopup()
                    performHaptic(this)
                    clearPressStyle(0L)
                    onLongPress()
                }
            } else null
            setOnTouchListener { v, ev ->
                when (ev.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        longFired = false
                        cancelled = false
                        downSessionGen = inputSessionGen
                        unpressRunnable?.let { mainHandler.removeCallbacks(it) }
                        unpressRunnable = null
                        pressVisualGen += 1L
                        performHaptic(v)
                        applyStyleNow(true)
                        if (showPopup) {
                            showKeyPopup(v, text.toString())
                        }
                        if (longRunnable != null) {
                            mainHandler.removeCallbacks(longRunnable)
                            mainHandler.postDelayed(longRunnable, 380L)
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
                            hideKeyPopup()
                            if (longRunnable != null) mainHandler.removeCallbacks(longRunnable)
                            clearPressStyle(0L)
                        }
                        true
                    }
                    MotionEvent.ACTION_UP -> {
                        if (longRunnable != null) mainHandler.removeCallbacks(longRunnable)
                        val sessionOk = (downSessionGen == inputSessionGen)
                        downSessionGen = -1L
                        val validTap = !longFired && !cancelled && sessionOk
                        if (validTap) {
                            if (showPopup) hideKeyPopup(55L)
                            clearPressStyle(55L)
                            v.performClick()
                        } else {
                            hideKeyPopup()
                            clearPressStyle(0L)
                        }
                        true
                    }
                    MotionEvent.ACTION_CANCEL -> {
                        cancelled = true
                        downSessionGen = -1L
                        hideKeyPopup()
                        if (longRunnable != null) mainHandler.removeCallbacks(longRunnable)
                        clearPressStyle(0L)
                        true
                    }
                    else -> false
                }
            }
        }
    }

    // AND11 + Spacebar Slide Cursor Control + subtle bottom-right scheme badge:
    // Bind rendered (snapshot, revision, sessionGen) on ACTION_DOWN; when idle, horizontal slide moves cursor!
    private fun makeSpaceKeyButton(label: String, weight: Float, badge: String = ""): TextView {
        return KeyCapView(this, cornerHint = "", bottomRightBadge = badge).apply {
            text = label
            typeface = Typeface.DEFAULT
            setTextSize(TypedValue.COMPLEX_UNIT_SP, if (label.length > 3) 13f else 16f)
            gravity = Gravity.CENTER
            isClickable = true
            isSoundEffectsEnabled = false
            isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
            styleKeyButton(this, isSpecial = false, isPrimary = false)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, weight).apply {
                setMargins(dp(2.5f), dp(1), dp(2.5f), dp(1))
            }
            var cancelled = false
            var cursorTracking = false
            var cursorMovedSteps = 0
            var downX = 0f
            var lastStepX = 0f
            var savedLabel = label
            var downSnap: CompositionSnapshot? = null
            var downRev: Long = -1L
            var downSessionGen: Long = -1L
            var cursorDispatchFailed = false
            // AND09a: Count ONLY actually succeeded sendKeyEvent pairs; abort entire gesture immediately on any IC failure!
            val dispatchCursorSteps: (View, Int) -> Int = { view, steps ->
                if (!cursorDispatchFailed && steps != 0 && downSessionGen == inputSessionGen) {
                    clearEnUndoEligibility()
                    clearEnSmartTrailingSpace()
                    val kc = if (steps > 0) KeyEvent.KEYCODE_DPAD_RIGHT else KeyEvent.KEYCODE_DPAD_LEFT
                    val count = kotlin.math.abs(steps).coerceAtMost(6)
                    var sentAbs = 0
                    val icRan = safeIc { ic ->
                        for (i in 0 until count) {
                            if (downSessionGen != inputSessionGen) break
                            val okDown = ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, kc))
                            val okUp = if (okDown) ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, kc)) else false
                            if (!okDown || !okUp) {
                                cursorDispatchFailed = true
                                break
                            }
                            sentAbs += 1
                        }
                        true
                    } == true
                    if (!icRan) {
                        cursorDispatchFailed = true
                    }
                    if (sentAbs > 0) {
                        cursorMovedSteps += sentAbs
                        performHaptic(view, HapticKind.TICK)
                    }
                    if (steps > 0) sentAbs else -sentAbs
                } else 0
            }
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
                        cursorTracking = false
                        cursorMovedSteps = 0
                        cursorDispatchFailed = false
                        downX = ev.rawX
                        lastStepX = ev.rawX
                        savedLabel = text.toString()
                        downSnap = currentSnapshot
                        downRev = currentRevision
                        downSessionGen = inputSessionGen
                        performHaptic(v)
                        styleKeyButton(this, isSpecial = false, isPrimary = false, isPressed = true)
                        true
                    }
                    MotionEvent.ACTION_MOVE -> {
                        val isIdle = downSnap?.isComposing != true
                        if (isIdle && downSessionGen == inputSessionGen) {
                            if (!cursorTracking && kotlin.math.abs(ev.rawX - downX) > cachedTouchSlop) {
                                cursorTracking = true
                                text = "◀ 移动光标 ▶"
                                // AND09: Preserve overflow dx past touchSlop so fast single-MOVE swipes move cursor immediately!
                                lastStepX = downX + if (ev.rawX > downX) cachedTouchSlop else -cachedTouchSlop
                            }
                            if (cursorTracking) {
                                if (!cursorDispatchFailed) {
                                    val stepPx = dp(14).toFloat().coerceAtLeast(18f)
                                    val dx = ev.rawX - lastStepX
                                    val steps = (dx / stepPx).toInt()
                                    if (steps != 0) {
                                        val sent = dispatchCursorSteps(v, steps)
                                        lastStepX += sent * stepPx
                                    }
                                }
                                return@setOnTouchListener true
                            }
                        }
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
                        val isIdle = downSnap?.isComposing != true
                        // AND09b: Also detect slide threshold crossed directly on ACTION_UP so fast swipes never commit a stray space!
                        if (!cursorTracking && isIdle && downSessionGen == inputSessionGen &&
                            kotlin.math.abs(ev.rawX - downX) > cachedTouchSlop
                        ) {
                            cursorTracking = true
                            lastStepX = downX + if (ev.rawX > downX) cachedTouchSlop else -cachedTouchSlop
                        }
                        if (cursorTracking) {
                            // AND09a/b: Flush ALL remaining slide steps cleanly on ACTION_UP without arbitrary batch cap,
                            // aborting immediately on any dispatch failure or session switch!
                            if (!cursorDispatchFailed && downSessionGen == inputSessionGen) {
                                val stepPx = dp(14).toFloat().coerceAtLeast(18f)
                                while (!cursorDispatchFailed && downSessionGen == inputSessionGen) {
                                    val remSteps = ((ev.rawX - lastStepX) / stepPx).toInt()
                                    if (remSteps == 0) break
                                    val sent = dispatchCursorSteps(v, remSteps)
                                    if (sent == 0) break
                                    lastStepX += sent * stepPx
                                }
                                if (!cursorDispatchFailed && cursorMovedSteps == 0 && downSessionGen == inputSessionGen &&
                                    kotlin.math.abs(ev.rawX - downX) > cachedTouchSlop
                                ) {
                                    dispatchCursorSteps(v, if (ev.rawX > downX) 1 else -1)
                                }
                            }
                            text = savedLabel
                            cursorTracking = false
                            downSnap = null
                            downRev = -1L
                            downSessionGen = -1L
                        } else if (!cancelled && downSessionGen == inputSessionGen) {
                            v.performClick()
                        } else {
                            downSnap = null
                            downRev = -1L
                            downSessionGen = -1L
                        }
                        true
                    }
                    MotionEvent.ACTION_CANCEL -> {
                        if (cursorTracking) {
                            text = savedLabel
                            cursorTracking = false
                        }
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
            isSoundEffectsEnabled = false
            isHapticFeedbackEnabled = !sensitiveField && hapticFeedbackEnabled
            styleKeyButton(this, isSpecial = true)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, weight).apply {
                setMargins(dp(2.5f), dp(1), dp(2.5f), dp(1))
            }
            setOnClickListener { performBackspace(isRepeat = false) }
            setOnTouchListener { v, event ->
                when (event.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        backspaceSessionGen = inputSessionGen
                        backspaceRepeatTicks = 0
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
                        backspaceRepeatTicks = 0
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

    private fun isActiveUrlOrEmailRaw(raw: String, isJaMode: Boolean = false): Boolean {
        val low = raw.lowercase()
        if (low.startsWith("http://") || low.startsWith("https://") ||
            low.startsWith("ftp://") || low.startsWith("file:/") ||
            low.startsWith("mailto:") || low.startsWith("www.") ||
            low.contains('@') ||
            low == "http:" || low == "http:/" ||
            low == "https:" || low == "https:/" ||
            low == "ftp:" || low == "ftp:/" ||
            low == "file:"
        ) {
            return true
        }
        if (low.isEmpty()) return false
        val hasSep = low.contains('_') || low.contains('+') || low.contains('.') || (!isJaMode && low.contains('-'))
        return hasSep && low.all { c ->
            c in 'a'..'z' || c in '0'..'9' || c == '.' || c == '_' || c == '-' || c == '+'
        }
    }

    private fun handleEngineDigitKey(digit: Char) {
        mainHandler.removeCallbacks(aiPoller)
        dismissQuickMenuIfOpen()
        if (nativeHandle == 0L || sensitiveField) {
            commitDirectText(digit.toString())
            return
        }
        val snap = currentSnapshot
        // F06 + EN07A: Forward digits directly to VMagic (`v1234`), URL/email, OR active Mobile English composing
        // (`teh` + `2` -> literal `"teh2"` via Rust raw-commit path, never autocorrecting to `"the2"`!)
        if (snap?.isComposing == true && (snap.isEnComposing || snap.modeBadge == "V" || isActiveUrlOrEmailRaw(snap.rawInput, snap.isJaMode))) {
            sendNativeKey(digit.code, 0, fallbackText = digit.toString())
            return
        }
        val isT9Chinese = (mobileLayout == "t9") &&
            (snap?.isAsciiMode != true) &&
            (snap?.isJaMode != true)
        if (!flushComposingBeforeDirect()) return
        if (isT9Chinese) {
            lastEnSpaceMs = 0L
            lastEnSpacePos = -1
            lastEnSpaceContext = null
            expectedSelfSpaceSel = -1
            expectedSelfCommitSels.clear()
            if (!ensureHostComposingReleased()) return
            safeIc { it.commitText(digit.toString(), 1) }
            val raw = runCatching {
                XingYuNative.candidateAction(nativeHandle, "literal_digit", "", "", "", 1, "")
            }.getOrNull()
            if (raw != null) {
                val res = XingYuCoreHolder.parseKeyResult(raw)
                if (res.snapshot != null) {
                    currentSnapshot = res.snapshot
                    if (res.revision > 0L) currentRevision = res.revision
                    renderTopArea()
                }
            }
            return
        }
        sendNativeKey(digit.code, 0, fallbackText = digit.toString())
    }

    private fun handleNumbersSymbolKey(sym: String, explicitHalfWidthOnZh: Boolean) {
        mainHandler.removeCallbacks(aiPoller)
        if (sym.isEmpty()) return
        if (nativeHandle == 0L || sensitiveField) {
            commitDirectText(sym)
            return
        }
        val snap = currentSnapshot
        if (snap?.isComposing == true) {
            // F06: Forward ASCII digits and math/date operators directly into VMagic overlay!
            if (snap.modeBadge == "V" && sym.length == 1 && sym[0] in "0123456789.+-*/%^()") {
                sendNativeKey(sym[0].code, 0, fallbackText = sym)
                return
            }
            val rawLow = snap.rawInput.lowercase()
            val isUrlOrEmailCont = sym.length == 1 && (
                isActiveUrlOrEmailRaw(rawLow, snap.isJaMode) ||
                    sym == "@" || sym == "_" || sym == "+" ||
                    (sym == ":" && rawLow in setOf("http", "https", "ftp", "mailto", "file")) ||
                    (sym == "." && rawLow == "www")
                )
            if (isUrlOrEmailCont || sym == ";" || sym == "'" || sym == "/" || (sym == "-" && snap.isJaMode)) {
                sendNativeKey(sym[0].code, 0, fallbackText = sym)
                return
            }
        }
        if (sym.length == 1 && sym[0] in '0'..'9') {
            handleEngineDigitKey(sym[0])
            return
        }
        // EN10A-2: In Mobile English mode, route the 6 smart-space-stripping punctuations (from numpad / long-press B/M)
        // through handlePunctKey so `Hello ` + `!` cleanly becomes `Hello!`!
        if (snap?.isAsciiMode == true && canUseMobileEnComposing() &&
            sym.length == 1 && sym[0] in charArrayOf(',', '.', '!', '?', ':', ';')
        ) {
            handlePunctKey(sym[0])
            return
        }
        if (explicitHalfWidthOnZh || snap?.isAsciiMode == true) {
            commitDirectText(sym)
            return
        }
        if (sym == "「") {
            commitDirectText(if (symbolPairCompletion) "「」" else "「")
            return
        }
        val trig: Char? = when (sym) {
            "，", "," -> ','
            "。", "." -> '.'
            "？", "?" -> '?'
            "！", "!" -> '!'
            "：", ":" -> ':'
            "；", ";" -> ';'
            "（", "(" -> '('
            "【", "[" -> '['
            "《", "<" -> '<'
            "“", "\"" -> '"'
            "、" -> '\\'
            else -> null
        }
        if (trig != null) {
            if (!flushComposingBeforeDirect()) return
            sendNativeKey(trig.code, 0, fallbackText = sym)
            return
        }
        commitDirectText(sym)
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent?): Boolean {
        if (event == null || nativeHandle == 0L || sensitiveField) {
            return super.onKeyDown(keyCode, event)
        }
        if (keyCode == KeyEvent.KEYCODE_SHIFT_LEFT || keyCode == KeyEvent.KEYCODE_SHIFT_RIGHT) {
            if (event.repeatCount == 0 && !event.isCtrlPressed && !event.isAltPressed && !event.isMetaPressed) {
                hwShiftDownAlone = true
                hwShiftDownKeyCode = keyCode
                hwShiftDownTimeMs = SystemClock.uptimeMillis()
            }
            return super.onKeyDown(keyCode, event)
        }
        hwShiftDownAlone = false

        val ctrl = event.isCtrlPressed
        val shift = event.isShiftPressed
        val capsLock = event.isCapsLockOn
        val alt = event.isAltPressed
        val meta = event.isMetaPressed
        if (meta || alt) return super.onKeyDown(keyCode, event)

        val snap = currentSnapshot
        val composing = snap?.isComposing == true
        if (ctrl && shift) {
            when (keyCode) {
                KeyEvent.KEYCODE_R -> { toggleModeCmd(6); return true }
                KeyEvent.KEYCODE_F -> { toggleModeCmd(1); return true }
                KeyEvent.KEYCODE_J -> { toggleModeCmd(2); return true }
                KeyEvent.KEYCODE_APOSTROPHE -> { toggleModeCmd(4); return true }
            }
        }
        if (ctrl && !shift && keyCode == KeyEvent.KEYCODE_SPACE) {
            toggleModeCmd(0)
            return true
        }
        if (ctrl && !shift && keyCode == KeyEvent.KEYCODE_PERIOD) {
            toggleModeCmd(3)
            return true
        }
        if (ctrl && !shift && keyCode == KeyEvent.KEYCODE_C &&
            snap != null && snap.isComposing && !snap.isJaMode && snap.rawInput != "/ac" &&
            snap.modeBadge != "名" && snap.modeBadge != "拆"
        ) {
            val mask = (1 shl 2) or (if (capsLock) (1 shl 1) else 0)
            val raw = runCatching { XingYuNative.processKey(nativeHandle, 'c'.code, mask, false) }.getOrNull()
            if (raw != null) {
                val res = XingYuCoreHolder.parseKeyResult(raw)
                if (res.handled) {
                    applyKeyResult(res)
                    return true
                }
            }
            return super.onKeyDown(keyCode, event)
        }
        if (ctrl) return super.onKeyDown(keyCode, event)

        when (keyCode) {
            KeyEvent.KEYCODE_TAB -> if (isBottomKeyAiMode()) {
                triggerAiMixedInput()
                return true
            }
            KeyEvent.KEYCODE_SPACE -> if (composing) {
                handleSpaceKey(snap, currentRevision)
                return true
            }
            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> if (composing) {
                sendNativeKey(0xFF0D, 0)
                return true
            }
            KeyEvent.KEYCODE_DEL -> if (composing) {
                sendNativeKey(0xFF08, 0)
                return true
            }
            KeyEvent.KEYCODE_ESCAPE -> if (composing) {
                sendNativeKey(0xFF1B, 0)
                return true
            }
            KeyEvent.KEYCODE_DPAD_LEFT -> if (composing) { sendNativeKey(0xFF51, 0); return true }
            KeyEvent.KEYCODE_DPAD_UP -> if (composing) { sendNativeKey(0xFF52, 0); return true }
            KeyEvent.KEYCODE_DPAD_RIGHT -> if (composing) { sendNativeKey(0xFF53, 0); return true }
            KeyEvent.KEYCODE_DPAD_DOWN -> if (composing) { sendNativeKey(0xFF54, 0); return true }
            KeyEvent.KEYCODE_PAGE_UP -> if (composing) { sendNativeKey(0xFF55, 0); return true }
            KeyEvent.KEYCODE_PAGE_DOWN -> if (composing) { sendNativeKey(0xFF56, 0); return true }
            // A19: Hardware keyboard F6-F10 Japanese script conversion parity
            KeyEvent.KEYCODE_F6 -> if (composing && snap?.isJaMode == true) { sendNativeKey(0xFFC3, 0); return true }
            KeyEvent.KEYCODE_F7 -> if (composing && snap?.isJaMode == true) { sendNativeKey(0xFFC4, 0); return true }
            KeyEvent.KEYCODE_F8 -> if (composing && snap?.isJaMode == true) { sendNativeKey(0xFFC5, 0); return true }
            KeyEvent.KEYCODE_F9 -> if (composing && snap?.isJaMode == true) { sendNativeKey(0xFFC6, 0); return true }
            KeyEvent.KEYCODE_F10 -> if (composing && snap?.isJaMode == true) { sendNativeKey(0xFFC7, 0); return true }
        }
        val uni = event.unicodeChar
        if (uni in 0x21..0x7E) {
            if (snap?.isAsciiMode == true && !composing) {
                return super.onKeyDown(keyCode, event)
            }
            val mask = (if (shift) 1 else 0) or (if (capsLock) 2 else 0)
            sendNativeKey(uni, mask, fallbackText = uni.toChar().toString())
            return true
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent?): Boolean {
        if (event != null && nativeHandle != 0L && !sensitiveField &&
            (keyCode == KeyEvent.KEYCODE_SHIFT_LEFT || keyCode == KeyEvent.KEYCODE_SHIFT_RIGHT)
        ) {
            val wasAlone = hwShiftDownAlone && keyCode == hwShiftDownKeyCode &&
                (SystemClock.uptimeMillis() - hwShiftDownTimeMs) < 400L
            hwShiftDownAlone = false
            if (wasAlone) {
                val raw = runCatching { XingYuNative.shiftTap(nativeHandle) }.getOrNull()
                if (raw != null) {
                    applyKeyResult(XingYuCoreHolder.parseKeyResult(raw))
                }
            }
        }
        return super.onKeyUp(keyCode, event)
    }

    private fun handleLetterTap(ch: Char) {
        mainHandler.removeCallbacks(aiPoller)
        val hadAccentStrip = (inlineAccentTarget != null)
        inlineAccentTarget = null
        dismissQuickMenuIfOpen()
        enSmartTrailingSpaceActive = false
        clearEnUndoEligibility()
        val useEnCore = currentSnapshot?.isAsciiMode == true && canUseMobileEnComposing()
        if (nativeHandle == 0L || sensitiveField || (currentSnapshot?.isAsciiMode == true && !useEnCore)) {
            if (hadAccentStrip) renderTopArea()
            if (!ensureHostComposingReleased()) return
            safeIc { it.commitText(ch.toString(), 1) }
            lastEnSpaceMs = 0L
            lastEnSpacePos = -1
            lastEnSpaceContext = null
            expectedSelfSpaceSel = -1
            if (shiftState == 1) {
                shiftState = 0
                shiftIsAuto = false
                updateLettersKeyboardDynamicLabels()
            }
            return
        }
        val mask = if (shiftState == 2) (1 shl 1) else if (ch.isUpperCase()) 1 else 0
        // AND01: Safe direct fallback when native engine leaves printable ASCII unhandled (e.g. Shift+A idle or 64-byte cap)
        sendNativeKey(ch.code, mask, fallbackText = ch.toString())
        if (shiftState == 1) {
            shiftState = 0
            shiftIsAuto = false
            updateLettersKeyboardDynamicLabels()
        }
    }

    private fun handlePunctKey(asciiPunct: Char) {
        mainHandler.removeCallbacks(aiPoller)
        dismissQuickMenuIfOpen()
        val useEnCore = currentSnapshot?.isAsciiMode == true && canUseMobileEnComposing()
        if (useEnCore) {
            if (currentSnapshot?.isComposing == true) {
                enSmartTrailingSpaceActive = false
                sendNativeKey(asciiPunct.code, 0, fallbackText = asciiPunct.toString())
                syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
                return
            }
            // Smart trailing-space strip (EN10A: verify session, exact absolute endPos, AND exact preceding context!)
            val canStripSmartSpace = enSmartTrailingSpaceActive &&
                enSmartSpaceSessionGen == inputSessionGen &&
                enSmartSpaceExpectedEndPos >= 0 &&
                asciiPunct in charArrayOf(',', '.', '!', '?', ':', ';')
            val expectedPos = enSmartSpaceExpectedEndPos
            val expectedCtx = enSmartSpaceContextBefore
            clearEnSmartTrailingSpace()
            if (canStripSmartSpace) {
                val live = queryLiveCollapsedBefore(16)
                if (live != null && live.first == expectedPos && live.second == expectedCtx && live.second.endsWith(" ")) {
                    safeIc { it.deleteSurroundingText(1, 0) }
                }
            }
            clearEnUndoEligibility()
            if (!ensureHostComposingReleased()) return
            safeIc { it.commitText(asciiPunct.toString(), 1) }
            lastEnSpaceMs = 0L
            lastEnSpacePos = -1
            lastEnSpaceContext = null
            expectedSelfSpaceSel = -1
            syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
            mainHandler.post { syncContextFromEditor(updateTop = true) }
            return
        }
        if (nativeHandle == 0L || sensitiveField || currentSnapshot?.isAsciiMode == true) {
            enSmartTrailingSpaceActive = false
            if (!ensureHostComposingReleased()) return
            safeIc { it.commitText(asciiPunct.toString(), 1) }
            lastEnSpaceMs = 0L
            lastEnSpacePos = -1
            lastEnSpaceContext = null
            expectedSelfSpaceSel = -1
            // AND07: Recompute auto-capitalize uniformly from cursor caps mode!
            syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
            return
        }
        // AND04: Drain full composing buffer; if preedit cannot make progress, keep it intact without injecting suffix ahead
        if (!flushComposingBeforeDirect()) return
        sendNativeKey(asciiPunct.code, 0, fallbackText = asciiPunct.toString())
    }

    // AND01: Query live collapsed caret offset and preceding context atomically on ALL API levels
    // (API 31+ getSurroundingText; API <= 30 single ExtractedText snapshot — never mixing two separate IPC reads!).
    private fun queryLiveCollapsedBefore(maxChars: Int): Pair<Int, String>? {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val st = safeIc { it.getSurroundingText(maxChars, 0, 0) } ?: return null
            if (st.offset < 0 || st.selectionStart < 0 || st.selectionStart != st.selectionEnd) return null
            val before = st.text.subSequence(0, st.selectionStart.coerceAtMost(st.text.length)).toString()
            return (st.offset + st.selectionStart) to before
        }
        val req = android.view.inputmethod.ExtractedTextRequest().apply { flags = 0 }
        val et = safeIc { it.getExtractedText(req, 0) } ?: return null
        val fullText = et.text ?: return null
        if (et.startOffset < 0 || et.selectionStart < 0 || et.selectionStart != et.selectionEnd) return null
        val relSel = et.selectionStart
        if (relSel > fullText.length) return null
        // If extracted window starts mid-document and lacks enough preceding chars, abort replacement safely!
        if (et.startOffset > 0 && relSel < maxChars) return null
        val start = (relSel - maxChars).coerceAtLeast(0)
        val before = fullText.subSequence(start, relSel).toString()
        return (et.startOffset + relSel) to before
    }

    private fun handleSpaceKey(
        boundSnap: CompositionSnapshot? = currentSnapshot,
        boundRev: Long = currentRevision,
    ) {
        dismissQuickMenuIfOpen()
        val snap = boundSnap
        if (!sensitiveField && snap?.isComposing == true) {
            // Mobile English composing Space: route straight to Rust core so Space autocorrects + appends " "
            // AND arms immediate Backspace undo + double-space-to-period (EN13)!
            if (snap.isEnComposing) {
                mainHandler.removeCallbacks(aiPoller)
                clearEnSmartTrailingSpace()
                sendNativeKey(0x20, 0)
                if (doubleSpacePeriodEnabled && isPlainTextAutoAssistAllowed(currentInputEditorInfo)) {
                    val liveAfter = queryLiveCollapsedBefore(4)
                    if (liveAfter != null && liveAfter.second.length >= 2 &&
                        liveAfter.second.endsWith(" ") &&
                        liveAfter.second[liveAfter.second.length - 2].isLetterOrDigit()
                    ) {
                        lastEnSpaceMs = SystemClock.elapsedRealtime()
                        lastEnSpacePos = liveAfter.first
                        lastEnSpaceContext = liveAfter.second.takeLast(2)
                        expectedSelfSpaceSel = liveAfter.first
                    } else {
                        lastEnSpaceMs = 0L
                        lastEnSpacePos = -1
                        lastEnSpaceContext = null
                        expectedSelfSpaceSel = -1
                    }
                }
                syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
                return
            }
            // A21 + AND11 + AND23 + AND39: Commit ONLY the exact highlighted candidate rendered on screen at boundRev;
            // keep aiPoller alive when Space is a zero-candidate no-op so async AI results still arrive!
            if (snap.candidates.isNotEmpty()) {
                mainHandler.removeCallbacks(aiPoller)
                val hi = snap.highlightedIndex.coerceIn(0, snap.candidates.size - 1)
                commitCandidateAt(hi, boundRev)
            }
        } else {
            mainHandler.removeCallbacks(aiPoller)
            val isEn = sensitiveField || (snap?.isAsciiMode == true)
            val allowAutoAssist = isPlainTextAutoAssistAllowed(currentInputEditorInfo)
            val now = SystemClock.elapsedRealtime()
            // AND01 + AND01b: Verify exact collapsed position AND saved preceding context from Space #1
            // before deleting; if uncertain or delete fails, never blindly replace!
            val anchorCtx = lastEnSpaceContext
            if (isEn && allowAutoAssist && doubleSpacePeriodEnabled &&
                (now - lastEnSpaceMs) in 1L..420L &&
                lastEnSpacePos >= 0 && !anchorCtx.isNullOrEmpty()
            ) {
                val liveNow = queryLiveCollapsedBefore(4)
                if (liveNow != null && liveNow.first == lastEnSpacePos && liveNow.second.endsWith(anchorCtx)) {
                    lastEnSpaceMs = 0L
                    lastEnSpacePos = -1
                    lastEnSpaceContext = null
                    expectedSelfSpaceSel = -1
                    if (!ensureHostComposingReleased()) return
                    val deleted = safeIc { it.deleteSurroundingText(1, 0) } == true
                    if (deleted) {
                        val replaced = safeIc { it.commitText(". ", 1) } == true
                        if (!replaced) {
                            // AND01b: Restore deleted space if committing ". " failed
                            safeIc { it.commitText(" ", 1) }
                        }
                        syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
                        return
                    }
                    // AND01b: If deleteSurroundingText failed, fall through so the second space is NOT swallowed!
                }
            }
            val liveBefore = if (isEn && allowAutoAssist && doubleSpacePeriodEnabled) {
                queryLiveCollapsedBefore(3)
            } else null
            val validBefore = if (liveBefore?.second?.lastOrNull()?.isLetterOrDigit() == true) liveBefore else null
            val anchorPos = validBefore?.let { it.first + 1 } ?: -1
            if (!ensureHostComposingReleased()) return
            expectedSelfSpaceSel = anchorPos
            val committedSpace = safeIc { it.commitText(" ", 1) } == true
            if (!committedSpace) {
                expectedSelfSpaceSel = -1
                lastEnSpaceMs = 0L
                lastEnSpacePos = -1
                lastEnSpaceContext = null
            } else if (validBefore != null && anchorPos >= 0) {
                lastEnSpaceMs = now
                lastEnSpacePos = anchorPos
                lastEnSpaceContext = (validBefore.second + " ").takeLast(4)
            } else {
                lastEnSpaceMs = 0L
                lastEnSpacePos = -1
                lastEnSpaceContext = null
                if (!isEn && !sensitiveField && currentSnapshot?.nextWordPredictions?.isNotEmpty() == true) {
                    clearPredictionsAction()
                }
            }
            if (isEn) {
                syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
            }
            if (panelMode == PanelMode.SYMBOLS || (panelMode == PanelMode.NUMBERS && !isNumericOnlyInput(currentInputEditorInfo))) {
                panelMode = PanelMode.LETTERS
                rebuildBody()
            }
        }
    }

    private fun handleEnterKey() {
        mainHandler.removeCallbacks(aiPoller)
        dismissQuickMenuIfOpen()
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
                if (!ensureHostComposingReleased()) return@safeIc
                ic.commitText("\n", 1)
                syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
            }
            lastEnSpaceMs = 0L
            lastEnSpacePos = -1
            lastEnSpaceContext = null
            expectedSelfSpaceSel = -1
            if (!sensitiveField && currentSnapshot?.nextWordPredictions?.isNotEmpty() == true) {
                clearPredictionsAction()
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
        dismissQuickMenuIfOpen()
        enSmartTrailingSpaceActive = false
        jaFlickLastKeyIdx = -1
        if (!sensitiveField && currentSnapshot?.isComposing == true) {
            sendNativeKey(0xFF08, 0)
            return
        }
        // Immediate Backspace Autocorrect Undo (EN01: verify session, absolute cursor endPos, collapsed cursor, AND exact suffix!)
        if (!isRepeat && !sensitiveField && currentSnapshot?.isAsciiMode == true && canUseMobileEnComposing()) {
            val expectedSuffix = enUndoExpectedSuffix
            val expectedEndPos = enUndoExpectedEndPos
            val sessionMatch = (enUndoSessionGen == inputSessionGen) && expectedSuffix.isNotEmpty() && expectedEndPos >= 0
            clearEnUndoEligibility()
            if (sessionMatch) {
                val live = queryLiveCollapsedBefore(expectedSuffix.length + 2)
                if (live != null && live.first == expectedEndPos && live.second.endsWith(expectedSuffix)) {
                    val undoRaw = runCatching { XingYuNative.enUndoAutocorrect(nativeHandle) }.getOrNull()
                    if (undoRaw != null) {
                        val undo = XingYuCoreHolder.parseEnUndoResult(undoRaw)
                        if (undo.ok && undo.deleteChars == expectedSuffix.length && undo.deleteChars > 0) {
                            if (ensureHostComposingReleased() && safeIc { it.deleteSurroundingText(undo.deleteChars, 0) } == true) {
                                // EN01: Verify restore commitText succeeded; if host rejected restore, put back original suffix!
                                val restoredOk = safeIc { it.commitText(undo.restored, 1) } == true
                                if (!restoredOk) {
                                    safeIc { it.commitText(expectedSuffix, 1) }
                                    refreshSnapshotFromNative()
                                    mainHandler.post { syncContextFromEditor(updateTop = true) }
                                    return
                                }
                                if (undo.snapshot != null) {
                                    currentSnapshot = undo.snapshot
                                    if (undo.revision > 0L) currentRevision = undo.revision
                                }
                                renderTopArea()
                                syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = true)
                                return
                            }
                        }
                    }
                }
            }
        }
        // AND12: Always dispatch editor-native KEYCODE_DEL directly (zero synchronous getSelectedText/getTextBeforeCursor
        // Binder IPC stalls on main thread; editors natively handle selection, ZWJ emoji/surrogates, and password fields).
        lastEnSpaceMs = 0L
        lastEnSpacePos = -1
        lastEnSpaceContext = null
        expectedSelfSpaceSel = -1
        if (!isRepeat && !sensitiveField && currentSnapshot?.nextWordPredictions?.isNotEmpty() == true) {
            clearPredictionsAction()
        }
        safeIc { ic ->
            ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DEL))
            ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DEL))
        }
        if (!isRepeat) {
            mainHandler.post { syncContextFromEditor(updateTop = true) }
        }
    }

    private fun sendNativeKey(keycode: Int, mask: Int, fallbackText: String? = null) {
        if (nativeHandle == 0L) {
            if (!fallbackText.isNullOrEmpty() && ensureHostComposingReleased() && safeIc { it.commitText(fallbackText, 1) } == true) {
                activeInlineComposing = ""
                activeInlineComposingStart = -1
            }
            return
        }
        val wasEnComposing = currentSnapshot?.isEnComposing == true
        val raw = runCatching { XingYuNative.processKey(nativeHandle, keycode, mask, sensitiveField) }.getOrNull()
        val res = if (raw != null) XingYuCoreHolder.parseKeyResult(raw) else KeyResult(false, null, 0L, null)
        if (!applyKeyResult(res)) {
            clearEnUndoEligibility()
            return
        }
        if (wasEnComposing && !res.commit.isNullOrEmpty() && res.snapshot?.isComposing != true) {
            val liveAfter = queryLiveCollapsedBefore(res.commit.length + 2)
            if (liveAfter != null && liveAfter.second.endsWith(res.commit)) {
                enUndoSessionGen = inputSessionGen
                enUndoExpectedSuffix = res.commit
                enUndoExpectedEndPos = liveAfter.first
            } else {
                clearEnUndoEligibility()
            }
        } else {
            clearEnUndoEligibility()
        }
        if (!res.handled && res.commit.isNullOrEmpty() && !fallbackText.isNullOrEmpty()) {
            // AND01: Always settle active preedit BEFORE committing an unhandled fallback char so order never inverts!
            if (!sensitiveField && currentSnapshot?.isComposing == true) {
                if (!flushComposingBeforeDirect()) return
            }
            if (ensureHostComposingReleased() && safeIc { it.commitText(fallbackText, 1) } == true) {
                activeInlineComposing = ""
                activeInlineComposingStart = -1
            }
        }
    }

    private fun commitCandidateAt(
        index: Int,
        expectedRev: Long = currentRevision,
        allowPartialStage: Boolean = false,
    ): Boolean {
        if (nativeHandle == 0L) return false
        mainHandler.removeCallbacks(aiPoller)
        val prevSnap = currentSnapshot
        val prevRaw = prevSnap?.rawInput ?: ""
        val prevPrefix = prevSnap?.selectedPrefix ?: ""
        val prevJaClause = prevSnap?.jaActiveClause ?: -1
        val raw = runCatching { XingYuNative.selectCandidate(nativeHandle, index, expectedRev) }.getOrNull() ?: return false
        val res = XingYuCoreHolder.parseKeyResult(raw)
        val applied = applyKeyResult(res)
        if (!res.handled || !applied) return false
        // AND05: Normal selection succeeds ONLY when native produced a non-empty commit AND editor accepted commitText;
        // partial-selection flush (D01) also accepts staged prefix / JA clause advancement.
        if (!res.commit.isNullOrEmpty()) return true
        if (allowPartialStage) {
            val after = currentSnapshot
            return after?.isComposing == true && (
                after.rawInput.length < prevRaw.length ||
                after.selectedPrefix != prevPrefix ||
                after.jaActiveClause != prevJaClause
            )
        }
        return false
    }

    private fun tapStatusLangBtn() {
        if (sensitiveField || nativeHandle == 0L) return
        val snap = currentSnapshot
        when {
            snap?.modeBadge == "名" -> toggleModeCmd(6)
            snap?.modeBadge == "拆" -> toggleModeCmd(7)
            snap?.isAsciiMode == true -> {
                // Always run cmd=0 first so active English preedit commits via shiftCommitAscii;
                // abort if commit fails, then exit underlying JA schema so user lands cleanly on CN.
                if (!toggleModeCmd(0)) return
                if (currentSnapshot?.isJaMode == true) toggleModeCmd(2)
            }
            snap?.isJaMode == true -> toggleModeCmd(2)
            else -> toggleModeCmd(0)
        }
    }

    private fun tapStatusTwBtn() {
        if (sensitiveField || nativeHandle == 0L) return
        val snap = currentSnapshot
        if (snap?.isAsciiMode == true || snap?.isJaMode == true) {
            if (snap.isAsciiMode) {
                if (!toggleModeCmd(0)) return
            }
            if (currentSnapshot?.isJaMode == true) {
                if (!toggleModeCmd(2)) return
            }
            if (currentSnapshot?.isTraditional != true) toggleModeCmd(1)
        } else {
            toggleModeCmd(1)
        }
    }

    private fun tapStatusJaBtn() {
        if (sensitiveField || nativeHandle == 0L) return
        val snap = currentSnapshot
        if (snap?.isAsciiMode == true) {
            if (!toggleModeCmd(0)) return
            if (currentSnapshot?.isJaMode != true) toggleModeCmd(2)
        } else {
            toggleModeCmd(2)
        }
    }

    private fun toggleModeCmd(cmd: Int): Boolean {
        if (nativeHandle == 0L) return false
        mainHandler.removeCallbacks(aiPoller)
        // AND24 + N02b: Soft 中/英 key respects settings.hotkeys.shift_commit_ascii to preserve typed pinyin before toggling;
        // if host rejects commitText (or unreleased composing span blocks write), abort immediately instead of wiping preedit!
        if (cmd == 0 && !sensitiveField && shiftCommitAscii) {
            val snap = currentSnapshot
            if (snap != null && snap.isComposing && (snap.rawInput.isNotEmpty() || snap.selectedPrefix.isNotEmpty()) && snap.rawInput != "/ac") {
                if (!ensureHostComposingReleased()) return false
                if (safeIc { it.commitText(snap.selectedPrefix + snap.rawInput, 1) } == true) {
                    activeInlineComposing = ""
                    activeInlineComposingStart = -1
                } else {
                    return false
                }
            }
        }
        val raw = runCatching { XingYuNative.toggleMode(nativeHandle, cmd) }.getOrNull() ?: return false
        val res = XingYuCoreHolder.parseKeyResult(raw)
        if (!res.handled || res.snapshot == null) return false
        val isLangOrSpecialSwitch = cmd == 0 || cmd == 1 || cmd == 2 || cmd == 4 || cmd == 6 || cmd == 7
        val switchedFromNonLetters = isLangOrSpecialSwitch && panelMode != PanelMode.LETTERS
        val keepMenu = !switchedFromNonLetters && (cmd == 0 || cmd == 1 || cmd == 2 || cmd == 3 || cmd == 5)
        if (!applyKeyResult(res, preserveQuickMenu = keepMenu)) return false
        if (switchedFromNonLetters) {
            numbersAsciiSubPage = false
            panelMode = PanelMode.LETTERS
            candidateGridExpanded = false
            quickMenuOpen = false
            renderTopArea()
        }
        // AND07: Recompute auto-Shift on mode transitions (CN <-> EN / JA), preserving manual Shift & Caps Lock!
        syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = false)
        val wantKind = resolveExpectedBodyKind()
        if (currentBodyKind != wantKind || currentBodyKind == PanelMode.NUMBERS.name) {
            rebuildBody()
        } else if (currentBodyKind == PanelMode.LETTERS.name) {
            updateLettersKeyboardDynamicLabels()
        } else if (currentBodyKind == "T9") {
            updateT9DynamicState()
        }
        updateTopVoiceMicStyle()
        return true
    }

    private fun triggerAiMixedInput() {
        val snap = currentSnapshot ?: return
        if (nativeHandle == 0L || sensitiveField || noPersonalizedLearning || !aiEnabledInSettings ||
            !snap.isComposing || snap.rawInput.toByteArray(Charsets.UTF_8).size < 2 || snap.rawInput == "/ac" ||
            snap.modeBadge == "名" || snap.modeBadge == "拆"
        ) return
        // AND32: Block AI immediately if the user revoked ai.enabled or its toggle failed to persist!
        if (XingYuCoreHolder.aiRevokedPending || XingYuCoreHolder.failedConsentFields.contains("ai.enabled")) return
        // F01: Reset AI error dedup on every explicit user trigger so fast Cooldown/identical retries always notify!
        lastShownAiStatus = ""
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
        // AND04 + AND05 + AND40 + D01: Loop strictly while composing shrinks/advances AND editor accepts every commit;
        // abort immediately on commitText failure or zero-candidate stall so suffix/punct never inserts out of order!
        var guardCount = 0
        while (!sensitiveField && currentSnapshot?.isComposing == true && guardCount < 16) {
            val snap = currentSnapshot ?: break
            val prevRaw = snap.rawInput
            val prevPrefix = snap.selectedPrefix
            val prevJaClause = snap.jaActiveClause
            if (snap.candidates.isEmpty()) {
                return false
            }
            val hi = snap.highlightedIndex.coerceIn(0, snap.candidates.size - 1)
            if (!commitCandidateAt(hi, currentRevision, allowPartialStage = true)) {
                return false
            }
            val after = currentSnapshot
            if (after?.isComposing == true &&
                after.rawInput.length >= prevRaw.length &&
                after.selectedPrefix == prevPrefix &&
                after.jaActiveClause == prevJaClause
            ) {
                return false
            }
            guardCount += 1
        }
        return !(currentSnapshot?.isComposing == true)
    }

    private fun commitDirectText(text: String) {
        dismissQuickMenuIfOpen()
        // AND04: Ensure all composing segments are flushed before inserting trailing digits/symbols
        if (!flushComposingBeforeDirect()) return
        // AND01 + AND10: Direct symbol/digit commits invalidate double-space period AND clear stale predictions!
        lastEnSpaceMs = 0L
        lastEnSpacePos = -1
        lastEnSpaceContext = null
        expectedSelfSpaceSel = -1
        expectedSelfCommitSels.clear()
        if (!ensureHostComposingReleased()) return
        if (safeIc { it.commitText(text, 1) } == true) {
            activeInlineComposing = ""
            activeInlineComposingStart = -1
        }
        if (!sensitiveField && currentSnapshot?.isComposing != true) {
            mainHandler.post { syncContextFromEditor(updateTop = true) }
        }
    }

    private fun applyKeyResult(res: KeyResult, preserveQuickMenu: Boolean = false): Boolean {
        // N03: Auto-dismiss secondary quick menu whenever a real keystroke/commit updates composition state
        if (!preserveQuickMenu && quickMenuOpen) quickMenuOpen = false
        if (!res.commit.isNullOrEmpty()) {
            if (res.snapshot?.isComposing == true) {
                hasPartialCommitInSession = true
            } else {
                hasPartialCommitInSession = false
            }
            val nextInline = inlinePreeditForEditor(res.snapshot)
            val pushed = enqueueExpectedCommitSel(res.commit.length)
            // R03 + R04a: Verify any prior unreleased host composing span is settled BEFORE commitText,
            // and batch segmented commitText + next setComposingText atomically!
            var committed = false
            var setNextInlineOk = false
            if (ensureHostComposingReleased()) {
                safeIc { ic ->
                    if (nextInline.isNotEmpty()) ic.beginBatchEdit()
                    try {
                        committed = ic.commitText(res.commit, 1)
                        if (committed && nextInline.isNotEmpty()) {
                            suppressComposingSelectionUntilMs = SystemClock.elapsedRealtime() + 260L
                            setNextInlineOk = ic.setComposingText(nextInline, 1)
                        }
                    } finally {
                        if (nextInline.isNotEmpty()) ic.endBatchEdit()
                    }
                }
            }
            if (!committed) {
                if (pushed && expectedSelfCommitSels.isNotEmpty()) {
                    expectedSelfCommitSels.removeLast()
                }
                // AND05 + N02 + N02a: Editor rejected commitText -> settle host composing span via finishComposingText()
                // (NEVER setComposingText("", 1)!) AND clear Rust residual composition BEFORE refreshing so
                // segmented remainders (e.g. `hao` after `nihao -> 你` rejected) never get written over host text!
                val finished = safeIc { it.finishComposingText() } == true
                activeInlineComposing = ""
                activeInlineComposingStart = -1
                hostComposingUnfinished = !finished
                if (nativeHandle != 0L) {
                    runCatching { XingYuNative.clearComposition(nativeHandle) }
                }
                clearPredictionsAction()
                refreshSnapshotFromNative()
                return false
            }
            hostComposingUnfinished = false
            if (nextInline.isNotEmpty() && setNextInlineOk) {
                val postCommitStart = if (pushed && expectedSelfCommitSels.isNotEmpty()) {
                    expectedSelfCommitSels.last()
                } else if (activeInlineComposing.isNotEmpty() && activeInlineComposingStart >= 0) {
                    activeInlineComposingStart + res.commit.length
                } else if (lastKnownSelStart >= 0 && lastKnownSelEnd >= 0) {
                    (minOf(lastKnownSelStart, lastKnownSelEnd) - activeInlineComposing.length).coerceAtLeast(0) + res.commit.length
                } else {
                    -1
                }
                activeInlineComposing = nextInline
                activeInlineComposingStart = postCommitStart
                inlineComposingRejected = false
            } else {
                // commitText atomically replaces any active composing span in the host editor
                activeInlineComposing = ""
                activeInlineComposingStart = -1
                inlineComposingRejected = nextInline.isNotEmpty()
            }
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
            if (prevIsEn != nowIsEn) {
                syncAutoCapitalizeFromCursor(currentInputEditorInfo, updateUi = false)
                if (!nowIsEn && !res.snapshot.isComposing) {
                    mainHandler.post { syncContextFromEditor(updateTop = true) }
                }
            }
            if (!res.snapshot.isComposing) {
                hasPartialCommitInSession = false
                if (!res.commit.isNullOrEmpty() && res.snapshot.nextWordPredictions.isEmpty()) {
                    mainHandler.post { syncContextFromEditor(updateTop = true) }
                }
            }
            // A23: Refresh expanded candidate grid on snapshot update; otherwise update dynamic labels
            // in place on LETTERS keyboard instead of tearing down and re-inflating ~35 Views per word!
            if (candidateGridExpanded) {
                rebuildBody()
            } else if (currentBodyKind != resolveExpectedBodyKind()) {
                rebuildBody()
            } else if (currentBodyKind == PanelMode.LETTERS.name) {
                if (prevComposing != res.snapshot.isComposing || prevMode != res.snapshot.modeBadge) {
                    updateLettersKeyboardDynamicLabels()
                }
            } else if (currentBodyKind == "T9") {
                updateT9DynamicState()
            } else if (currentBodyKind == "JA_FLICK12") {
                updateJaFlick12DynamicState()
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
        refreshNextKeyWeights()
        return true
    }

    // A06 + D10: Release optional specialty extra dicts ONLY under genuine memory pressure
    // (exclude TRIM_MEMORY_UI_HIDDEN==20 which fires on every keyboard hide/app switch!), and reload on next show.
    @Volatile private var extraDictsDroppedByTrim: Boolean = false

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        @Suppress("DEPRECATION")
        val isPressure = (level >= TRIM_MEMORY_RUNNING_LOW && level < TRIM_MEMORY_UI_HIDDEN) ||
            level >= TRIM_MEMORY_MODERATE
        if (isPressure && nativeHandle != 0L) {
            val h = nativeHandle
            XingYuCoreHolder.coreIo.execute {
                val dropped = runCatching { XingYuNative.dropExtraDicts(h) }.getOrDefault(0)
                if (dropped == 1) {
                    extraDictsDroppedByTrim = true
                    val snapRaw = runCatching { XingYuNative.getSnapshotJson(h) }.getOrNull()
                    if (snapRaw != null) {
                        val res = XingYuCoreHolder.parseKeyResult(snapRaw)
                        mainHandler.post {
                            if (nativeHandle == h) applyKeyResult(res)
                        }
                    }
                }
            }
        }
    }

    override fun onLowMemory() {
        super.onLowMemory()
        @Suppress("DEPRECATION")
        onTrimMemory(TRIM_MEMORY_RUNNING_CRITICAL)
    }

    private fun showCandidateActionMenu(snap: CompositionSnapshot, idx: Int, cand: CandidateItem) {
        if (sensitiveField || cand.kind != "native" || !::rootContainer.isInitialized || !rootContainer.isAttachedToWindow || !isInputViewShown) return
        val dialogSessionGen = inputSessionGen
        val dialogRev = currentRevision
        val dialogAcctKey = activeAccountKey
        // AND03: Use exact core-returned global native rank and cross-page neighbors so end-of-page moves always work!
        val fallbackPos = (snap.pageNo.coerceAtLeast(0) * snap.pageSize.coerceAtLeast(1)) + idx + 1
        val coreRank = snap.candidateNativeRanks.getOrNull(idx)?.takeIf { it > 0 } ?: fallbackPos
        val neighborPrev = snap.candidatePrevWords.getOrNull(idx) ?: snap.candidates.getOrNull(idx - 1)?.text ?: ""
        val neighborNext = snap.candidateNextWords.getOrNull(idx) ?: snap.candidates.getOrNull(idx + 1)?.text ?: ""

        // AND04 + AND13b + A16 + A21: Guard native kind, hide dead boundary arrows, and support cancel-pin!
        val canMutatePrefs = !noPersonalizedLearning && dialogAcctKey != null
        val entries = ArrayList<Pair<String, () -> Unit>>(5)
        if (canMutatePrefs) {
            if (cand.isPinned) {
                entries.add("取消置顶" to { runCandidateAction("clear_word", snap, cand.text, coreRank, "", dialogSessionGen, dialogRev, dialogAcctKey) })
            } else {
                entries.add("固定到首位" to { runCandidateAction("pin", snap, cand.text, coreRank, "", dialogSessionGen, dialogRev, dialogAcctKey) })
            }
            if (neighborPrev.isNotEmpty()) {
                entries.add("前移一位" to { runCandidateAction("up", snap, cand.text, coreRank, neighborPrev, dialogSessionGen, dialogRev, dialogAcctKey) })
            }
            if (neighborNext.isNotEmpty()) {
                entries.add("后移一位" to { runCandidateAction("down", snap, cand.text, coreRank, neighborNext, dialogSessionGen, dialogRev, dialogAcctKey) })
            }
            entries.add("隐藏该词" to { runCandidateAction("delete", snap, cand.text, coreRank, "", dialogSessionGen, dialogRev, dialogAcctKey) })
            entries.add("恢复默认排序" to { runCandidateAction("reset", snap, cand.text, coreRank, "", dialogSessionGen, dialogRev, dialogAcctKey) })
        }
        if (entries.isEmpty()) return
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
        expectedAcctKey: String?,
    ) {
        val h = nativeHandle
        if (h == 0L || sensitiveField || noPersonalizedLearning || expectedAcctKey == null) return
        // AND21 + AND13b: Offload synchronous disk-writing candidateAction onto serial coreIo guarded by (sessionGen, rev, non-null accountKey)
        XingYuCoreHolder.coreIo.execute {
            if (serviceDestroyed) return@execute
            val liveAcct = XingYuCoreHolder.accountSessionKey(h)
            if (liveAcct == null || liveAcct != expectedAcctKey) return@execute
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

    private enum class HapticKind { KEY, TICK, SPECIAL }

    private fun performHaptic(v: View, kind: HapticKind = HapticKind.KEY) {
        // AND04: Never vibrate on password/sensitive fields!
        if (!sensitiveField && hapticFeedbackEnabled) {
            val code = when (kind) {
                HapticKind.KEY -> HapticFeedbackConstants.KEYBOARD_TAP
                HapticKind.TICK -> if (Build.VERSION.SDK_INT >= 27) {
                    HapticFeedbackConstants.TEXT_HANDLE_MOVE
                } else {
                    HapticFeedbackConstants.CLOCK_TICK
                }
                HapticKind.SPECIAL -> HapticFeedbackConstants.CONTEXT_CLICK
            }
            v.performHapticFeedback(code)
        }
    }

    private fun dp(v: Int): Int = (v * cachedDensity + 0.5f).toInt()

    private fun dp(v: Float): Int = (v * cachedDensity + 0.5f).toInt()

    companion object {
        private val TOP_ROW_DIGITS: Map<Char, String> = mapOf(
            'q' to "1", 'w' to "2", 'e' to "3", 'r' to "4", 't' to "5",
            'y' to "6", 'u' to "7", 'i' to "8", 'o' to "9", 'p' to "0",
        )
        private val LETTER_LONG_SYMBOLS: Map<Char, String> = mapOf(
            'd' to "@", 'f' to "#", 'g' to "$", 'h' to "%", 'j' to "&",
            'k' to "-", 'l' to "+", 'z' to "(", 'x' to ")", 'v' to "/",
            'b' to "?", 'm' to "!",
        )
        private val ACCENT_LONG_PRESS: Map<Char, List<String>> = mapOf(
            'a' to listOf("á", "à", "â", "ä", "ã", "å", "ā", "æ", "ă"),
            'A' to listOf("Á", "À", "Â", "Ä", "Ã", "Å", "Ā", "Æ", "Ă"),
            'e' to listOf("é", "è", "ê", "ë", "ē", "ė", "ę", "ě"),
            'E' to listOf("É", "È", "Ê", "Ë", "Ē", "Ė", "Ę", "Ě"),
            'i' to listOf("í", "ì", "î", "ï", "ī", "į", "ı"),
            'I' to listOf("Í", "Ì", "Î", "Ï", "Ī", "Į", "İ"),
            'o' to listOf("ó", "ò", "ô", "ö", "õ", "ø", "ō", "œ"),
            'O' to listOf("Ó", "Ò", "Ô", "Ö", "Õ", "Ø", "Ō", "Œ"),
            'u' to listOf("ú", "ù", "û", "ü", "ū", "ů", "ű"),
            'U' to listOf("Ú", "Ù", "Û", "Ü", "Ū", "Ů", "Ű"),
            'c' to listOf("ç", "ć", "č"),
            'C' to listOf("Ç", "Ć", "Č"),
            'n' to listOf("ñ", "ń", "ň"),
            'N' to listOf("Ñ", "Ń", "Ň"),
            's' to listOf("ß", "ś", "š", "ş"),
            'S' to listOf("Ś", "Š", "Ş"),
        )
    }
}
