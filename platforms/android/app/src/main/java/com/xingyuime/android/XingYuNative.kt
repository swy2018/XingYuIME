package com.xingyuime.android

import android.content.Context
import android.content.Intent
import android.graphics.Color
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

object XingYuNative {
    init {
        System.loadLibrary("xingyu_ffi")
    }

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
    val isTraditional: Boolean,
    val isJaMode: Boolean,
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
)

data class KeyResult(
    val handled: Boolean,
    val commit: String?,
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

    private val lock = Any()
    @Volatile
    private var handle: Long = 0L

    fun ensureOpen(context: Context): Long {
        val current = handle
        if (current != 0L) return current
        synchronized(lock) {
            if (handle == 0L) {
                val dir = File(context.applicationContext.filesDir, "xingyu_data")
                dir.mkdirs()
                handle = XingYuNative.open(dir.absolutePath)
            }
            return handle
        }
    }

    fun notifySettingsUpdated(context: Context) {
        val intent = Intent(ACTION_SETTINGS_UPDATED).setPackage(context.packageName)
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
        return CompositionSnapshot(
            schemaId = s.optString("schema_id", "wanxiang_pro"),
            modeBadge = s.optString("mode_badge", "中"),
            isComposing = s.optBoolean("is_composing", false),
            isAsciiMode = s.optBoolean("is_ascii_mode", false),
            isAsciiPunct = s.optBoolean("is_ascii_punct", false),
            isTraditional = s.optBoolean("is_traditional", false),
            isJaMode = s.optBoolean("is_ja_mode", false),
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
        )
    }
}
