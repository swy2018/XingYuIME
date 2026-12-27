package com.xingyuime.android

import android.app.AlertDialog
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Switch
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.FileProvider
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
import java.util.concurrent.Executors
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
    private var settingsJson: JSONObject = JSONObject()
    private var builtinSkins: List<SkinPresetItem> = emptyList()
    private var activeTab: Int = 0
    private val io = Executors.newSingleThreadExecutor()

    private data class AndroidUpdateInfo(
        val currentVersion: String,
        val latestVersion: String,
        val hasUpdate: Boolean,
        val apkName: String,
        val apkUrl: String,
        val apkSize: Long,
        val expectedSha256: String,
    )

    companion object {
        // AND03: Process-wide lock prevents concurrent APK downloads across Activity recreation
        private val updateDownloadLock = Any()
        // Public SHA-256 fingerprint of the official persistent Android release signing certificate
        private const val OFFICIAL_RELEASE_CERT_SHA256 =
            "6cc1079e4c45ebd68aeca20f211674e59cb802d797a297e3e7ffdfa6e39624bc"
    }

    @Volatile private var cachedUpdate: AndroidUpdateInfo? = null
    @Volatile private var updateBusy: Boolean = false
    private var updateStatusMessage: String = ""

    private val allowedDownloadHosts = setOf(
        "github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
    )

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
        nativeHandle = XingYuCoreHolder.ensureOpen(this)
        reloadData()

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor("#F1F5F9"))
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
        header.addView(TextView(this).apply {
            text = "星语输入法 · XingYu IME"
            typeface = Typeface.DEFAULT_BOLD
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            setTextColor(Color.WHITE)
        })
        header.addView(TextView(this).apply {
            text = "中·英·日三语专业键盘 · 开源免费 · 零广告零遥测"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
            setTextColor(Color.parseColor("#94A3B8"))
            setPadding(0, dp(3), 0, 0)
        })
        root.addView(header)

        // Navigation Tabs
        tabRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setBackgroundColor(Color.WHITE)
            setPadding(dp(6), dp(6), dp(6), dp(6))
            elevation = dp(2).toFloat()
        }
        root.addView(tabRow)

        val scroll = ScrollView(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }
        contentContainer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(14), dp(14), dp(28))
        }
        scroll.addView(contentContainer)
        root.addView(scroll)

        setContentView(root)
        renderTabs()
        renderActiveTab()
    }

    override fun onResume() {
        super.onResume()
        reloadData()
        renderActiveTab()
    }

    override fun onDestroy() {
        io.shutdownNow()
        super.onDestroy()
    }

    private fun reloadData() {
        if (nativeHandle == 0L) return
        settingsJson = runCatching { JSONObject(XingYuNative.getSettingsJson(nativeHandle)) }
            .getOrElse { JSONObject() }
        builtinSkins = XingYuCoreHolder.parseBuiltinSkins(XingYuNative.getBuiltinSkinsJson())
    }

    private fun saveSettings(toastMsg: String? = null): Boolean {
        if (nativeHandle == 0L) return false
        val ok = XingYuNative.updateSettingsJson(nativeHandle, settingsJson.toString()) == 1
        if (ok) {
            XingYuCoreHolder.notifySettingsUpdated(this)
            toastMsg?.let { toast(it) }
        } else {
            toast("保存配置失败")
        }
        return ok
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

    private fun renderTabs() {
        tabRow.removeAllViews()
        val titles = listOf("输入方案", "13套皮肤", "AI 混输", "云同步", "更新关于")
        titles.forEachIndexed { idx, title ->
            val selected = idx == activeTab
            val tv = TextView(this).apply {
                text = title
                typeface = if (selected) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                setTextColor(if (selected) Color.WHITE else Color.parseColor("#334155"))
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
        contentContainer.removeAllViews()
        when (activeTab) {
            0 -> renderInputTab()
            1 -> renderSkinsTab()
            2 -> renderAiTab()
            3 -> renderAccountTab()
            else -> renderPrivacyTab()
        }
    }

    private fun renderInputTab() {
        // 1. Setup Wizard Card
        val imm = getSystemService(INPUT_METHOD_SERVICE) as InputMethodManager
        val enabled = imm.enabledInputMethodList.any { it.packageName == packageName }
        val setupCard = makeCard("快速上手 · 启用星语输入法")
        setupCard.addView(makeSubtitle(
            if (enabled) "✅ 已在系统设置中启用星语输入法，点击下方即可切换为默认键盘。"
            else "只需两步即可开始使用中·英·日三语输入（全程离线零遥测）。"
        ))
        val btnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(10), 0, 0)
        }
        btnRow.addView(makeActionButton("1. 启用输入法", primary = !enabled) {
            startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS))
        })
        btnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        btnRow.addView(makeActionButton("2. 切换键盘", primary = enabled) {
            imm.showInputMethodPicker()
        })
        setupCard.addView(btnRow)

        // Quick live test input field right inside settings!
        setupCard.addView(EditText(this).apply {
            hint = "点此直接试打体验（全拼/双拼/日语/表情）…"
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setPadding(dp(12), dp(10), dp(12), dp(10))
            background = roundedBox(Color.parseColor("#F8FAFC"), Color.parseColor("#CBD5E1"), 8f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = dp(12) }
        })
        contentContainer.addView(setupCard)

        // 2. Quanpin vs Shuangpin Card
        val inputObj = settingsJson.optJSONObject("input") ?: JSONObject().also { settingsJson.put("input", it) }
        val mode = inputObj.optString("input_mode", "quanpin")
        val scheme = inputObj.optString("shuangpin_scheme", "xiaohe")

        val modeCard = makeCard("拼音方案（支持全拼与全部 8 套主流双拼）")
        val segRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(8))
        }
        segRow.addView(makeActionButton("全拼模式（默认）", primary = mode == "quanpin") {
            inputObj.put("input_mode", "quanpin")
            saveSettings("已切换为全拼模式")
            renderActiveTab()
        })
        segRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        segRow.addView(makeActionButton("双拼模式", primary = mode == "shuangpin") {
            inputObj.put("input_mode", "shuangpin")
            saveSettings("已切换为双拼模式")
            renderActiveTab()
        })
        modeCard.addView(segRow)

        if (mode == "shuangpin") {
            modeCard.addView(makeSubtitle("选择双拼方案（键盘工具条支持全拼展开提示）："))
            shuangpinSchemes.chunked(2).forEach { pair ->
                val row = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    setPadding(0, dp(6), 0, 0)
                }
                pair.forEachIndexed { idx, (id, label) ->
                    if (idx > 0) row.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
                    row.addView(makeActionButton(label, primary = scheme == id) {
                        inputObj.put("shuangpin_scheme", id)
                        saveSettings("已切换为$label")
                        renderActiveTab()
                    })
                }
                modeCard.addView(row)
            }
            modeCard.addView(makeSwitchRow("双拼展开全拼提示 [wo'shi]", inputObj.optBoolean("full_pinyin_preedit", true)) {
                inputObj.put("full_pinyin_preedit", it)
                saveSettings()
            })
        } else {
            modeCard.addView(makeSwitchRow("全拼超级简拼（如 rwkk → 让我看看）", inputObj.optBoolean("super_jianpin", true)) {
                inputObj.put("super_jianpin", it)
                saveSettings()
            })
        }

        modeCard.addView(makeSwitchRow("末字首字母匹配（如 bir → 比如）", inputObj.optBoolean("last_initial_enabled", true)) {
            inputObj.put("last_initial_enabled", it)
            saveSettings()
        })
        modeCard.addView(makeSwitchRow("Emoji 与国旗候选（含 🇹🇼🇯🇵🇺🇸🇨🇳）", inputObj.optBoolean("emoji_enabled", true)) {
            inputObj.put("emoji_enabled", it)
            saveSettings()
        })
        modeCard.addView(makeSwitchRow("数字后智能半角标点（如 3.14 / 12:30）", inputObj.optBoolean("smart_punct_after_number", true)) {
            inputObj.put("smart_punct_after_number", it)
            saveSettings()
        })
        modeCard.addView(makeSwitchRow("中文成对括号/引号自动补全", inputObj.optBoolean("symbol_pair_completion", false)) {
            inputObj.put("symbol_pair_completion", it)
            saveSettings()
        })
        modeCard.addView(makeSwitchRow("本地动态词频学习（上限 4000 词，离线存储）", inputObj.optBoolean("learn_freq", true)) {
            inputObj.put("learn_freq", it)
            saveSettings()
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
        val fuzzyCard = makeCard("模糊音（11 组全拼容错）")
        fuzzyCard.addView(makeSwitchRow("启用模糊音总开关", fuzzyObj.optBoolean("enabled", false)) {
            fuzzyObj.put("enabled", it)
            if (it && fuzzyKeys.none { (k, _) -> fuzzyObj.optBoolean(k, false) }) {
                fuzzyKeys.forEach { (k, _) -> fuzzyObj.put(k, true) }
            }
            saveSettings()
            renderActiveTab()
        })
        if (fuzzyObj.optBoolean("enabled", false)) {
            fuzzyKeys.forEach { (k, label) ->
                fuzzyCard.addView(makeSwitchRow(label, fuzzyObj.optBoolean(k, false)) {
                    fuzzyObj.put(k, it)
                    saveSettings()
                })
            }
        }
        contentContainer.addView(fuzzyCard)

        // 4. All 7 Official Wanxiang Optional Specialty Dictionaries (download on demand)
        val extraCard = makeCard("万象官方专业扩展词库（7 大领域按需自选）")
        extraCard.addView(makeSubtitle("个人词库严格隔离：未登录仅存本机，登录后仅同步至本人账号，绝不共享。下方为开源官方专业词库，按需点击下载启用："))
        val extraStatusTv = makeSubtitle("")
        val dictArr = runCatching { JSONArray(XingYuNative.listExtraDictsJson(nativeHandle)) }.getOrElse { JSONArray() }
        val dictObj = settingsJson.optJSONObject("dict") ?: JSONObject().also { settingsJson.put("dict", it) }
        for (i in 0 until dictArr.length()) {
            val d = dictArr.optJSONObject(i) ?: continue
            val id = d.optString("id")
            val name = d.optString("name")
            val desc = d.optString("description")
            val sizeLabel = d.optString("approx_size")
            val installed = d.optBoolean("installed", false)
            val enabled = d.optBoolean("enabled", false)
            val entries = d.optInt("entry_count", 0)

            val row = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, dp(8), 0, dp(8))
            }
            val meta = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            }
            val badge = if (installed) {
                if (enabled) "已启用 · $entries 词" else "已下载(未启用)"
            } else {
                sizeLabel
            }
            meta.addView(TextView(this).apply {
                text = "$name（$badge）"
                typeface = Typeface.DEFAULT_BOLD
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                setTextColor(Color.parseColor("#0F172A"))
            })
            meta.addView(TextView(this).apply {
                text = desc
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setTextColor(Color.parseColor("#64748B"))
            })
            row.addView(meta)
            row.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
            if (!installed) {
                row.addView(makeActionButton("下载", primary = true) {
                    extraStatusTv.text = "正在下载「$name」($sizeLabel)..."
                    io.execute {
                        val res = runCatching { JSONObject(XingYuNative.installExtraDict(nativeHandle, id)) }.getOrNull()
                        runOnUiThread {
                            if (res?.optBoolean("ok", false) == true) {
                                reloadData()
                                XingYuCoreHolder.notifySettingsUpdated(this)
                                toast("已安装并启用「$name」")
                                renderActiveTab()
                            } else {
                                extraStatusTv.text = "❌ 下载失败：${res?.optString("error")}"
                            }
                        }
                    }
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(dp(72), dp(36))
                })
            } else {
                row.addView(makeActionButton(if (enabled) "停用" else "启用", primary = !enabled) {
                    val curArr = dictObj.optJSONArray("enabled_extra_dicts") ?: JSONArray()
                    val nextList = ArrayList<String>()
                    for (j in 0 until curArr.length()) {
                        val v = curArr.optString(j)
                        if (v.isNotEmpty() && v != id) nextList.add(v)
                    }
                    if (!enabled) nextList.add(id)
                    dictObj.put("enabled_extra_dicts", JSONArray(nextList))
                    if (saveSettings(if (enabled) "已停用「$name」" else "已启用「$name」")) {
                        renderActiveTab()
                    }
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(dp(64), dp(36))
                })
                row.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(6), 1) })
                row.addView(makeActionButton("卸载", primary = false, danger = true) {
                    io.execute {
                        val res = runCatching { JSONObject(XingYuNative.removeExtraDict(nativeHandle, id)) }.getOrNull()
                        runOnUiThread {
                            if (res?.optBoolean("ok", false) == true) {
                                reloadData()
                                XingYuCoreHolder.notifySettingsUpdated(this)
                                toast("已卸载「$name」")
                                renderActiveTab()
                            } else {
                                extraStatusTv.text = "❌ 卸载失败：${res?.optString("error")}"
                            }
                        }
                    }
                }.apply {
                    layoutParams = LinearLayout.LayoutParams(dp(64), dp(36))
                })
            }
            extraCard.addView(row)
        }
        extraCard.addView(extraStatusTv)
        contentContainer.addView(extraCard)
    }

    private fun renderSkinsTab() {
        val apObj = settingsJson.optJSONObject("appearance") ?: JSONObject().also { settingsJson.put("appearance", it) }
        val currentTheme = apObj.optString("theme", "porcelain_slate_light")

        val card = makeCard("13 套内置主题皮肤（与 Windows / macOS / iOS 同步）")
        card.addView(makeSubtitle("默认采用 Android 系统字体，点击任意皮肤立即实时生效。"))

        builtinSkins.forEach { preset ->
            val selected = preset.id == currentTheme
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
                    apObj.put("theme", preset.id)
                    apObj.put("corner_radius", preset.cornerRadius)
                    apObj.put("font_family", "system")
                    saveSettings("已切换皮肤「${preset.name}」")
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
        val card = makeCard("中·英·日 AI 混输（按需显式触发）")
        card.addView(makeSubtitle("平时打字绝不自动联网；仅在主动点击候选栏「✨AI」时，才将当前拼音串发送到您配置的自托管 NAS / Ollama / OpenAI 兼容接口。"))

        card.addView(makeSwitchRow("启用 AI 混输按钮", aiObj.optBoolean("enabled", false)) {
            aiObj.put("enabled", it)
            saveSettings()
        })

        var savedOrigin = extractEndpointOrigin(aiObj.optString("endpoint_url"))
        var savedToken = aiObj.optString("api_token")
        val urlInput = makeFieldInput("AI 推理接口地址（如 http://192.168.1.10:18790/v1/convert）", aiObj.optString("endpoint_url"))
        val tokenInput = makeFieldInput("API Token（可选，仅本地保存绝不同步）", savedToken, password = true)
        val statusTv = makeSubtitle("")

        card.addView(urlInput)
        card.addView(tokenInput)

        // AND05: Never carry over an old endpoint's API token when the user switches to a different origin!
        fun applyAiFieldsSafely(): Boolean {
            val newUrl = urlInput.text.toString().trim()
            val newOrigin = extractEndpointOrigin(newUrl)
            var newToken = tokenInput.text.toString().trim()
            val originChanged = savedOrigin.isNotEmpty() && newOrigin != savedOrigin
            if (originChanged && savedToken.isNotEmpty() && newToken == savedToken) {
                newToken = ""
                tokenInput.setText("")
                aiObj.put("endpoint_url", newUrl)
                aiObj.put("api_token", "")
                savedOrigin = newOrigin
                savedToken = ""
                saveSettings()
                statusTv.text = "⚠️ 检测到 AI 节点来源已变更，为防凭证泄露已清空旧 Token；如需鉴权请填写新节点 Token 后再操作"
                return false
            }
            aiObj.put("endpoint_url", newUrl)
            aiObj.put("api_token", newToken)
            savedOrigin = newOrigin
            savedToken = newToken
            return true
        }

        val btnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(10), 0, dp(4))
        }
        btnRow.addView(makeActionButton("保存配置", primary = true) {
            if (!applyAiFieldsSafely()) return@makeActionButton
            if (saveSettings("AI 混输配置已保存")) {
                statusTv.text = "✅ 配置已保存"
            }
        })
        btnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
        btnRow.addView(makeActionButton("检测连通性", primary = false) {
            if (!applyAiFieldsSafely()) return@makeActionButton
            if (!saveSettings()) {
                statusTv.text = "❌ 保存配置失败，已中止检测"
                return@makeActionButton
            }
            statusTv.text = "正在检测接口连通性..."
            io.execute {
                val res = runCatching { JSONObject(XingYuNative.aiHealth(nativeHandle)) }.getOrNull()
                runOnUiThread {
                    val ok = res?.optBoolean("reachable", false) == true
                    val ms = res?.optLong("latency_ms", 0) ?: 0
                    val detail = res?.optString("detail", "") ?: ""
                    statusTv.text = if (ok) "✅ 接口在线 · 延迟 ${ms}ms" else "❌ 未连通：$detail"
                }
            }
        })
        card.addView(btnRow)
        card.addView(statusTv)
        contentContainer.addView(card)
    }

    private fun renderAccountTab() {
        val syncObj = settingsJson.optJSONObject("sync") ?: JSONObject().also { settingsJson.put("sync", it) }
        val sess = runCatching { JSONObject(XingYuNative.getSessionJson(nativeHandle)) }.getOrElse { JSONObject() }
        val loggedIn = sess.optBoolean("logged_in", false)

        val card = makeCard("用户中心与五端无冲突云同步")
        card.addView(makeSubtitle("支持自托管星语同步节点，在 Windows / macOS / Android / iOS / iPadOS 间漫游配置、皮肤与个人词库。\n🔒 隐私隔离：未登录仅存本机；登录后您的个人词库与置顶/删词仅按本人账号 ID 私有隔离同步，绝不共享给其他用户。"))

        // SYNC07 / NEW-PRIV03 / NEW-PRIV02: Independent per-category sync consent toggles persisted before any sync!
        card.addView(makeSwitchRow("同步方案、皮肤与快捷键配置（自动剔除 AI 地址与 Token）", syncObj.optBoolean("sync_settings", true)) {
            syncObj.put("sync_settings", it)
            if (!saveSettings()) {
                reloadData()
                renderActiveTab()
            }
        })
        card.addView(makeSwitchRow("同步置顶 / 删词与自定义短语（CRDT）", syncObj.optBoolean("sync_prefs", true)) {
            syncObj.put("sync_prefs", it)
            if (!saveSettings()) {
                reloadData()
                renderActiveTab()
            }
        })
        card.addView(makeSwitchRow("同步个人学习词频快照（仅本人账号私有）", syncObj.optBoolean("sync_userdb", true)) {
            syncObj.put("sync_userdb", it)
            if (!saveSettings()) {
                reloadData()
                renderActiveTab()
            }
        })
        card.addView(makeSwitchRow("允许局域网自托管节点使用 HTTP 明文（默认强制 HTTPS）", syncObj.optBoolean("allow_lan_http", false)) {
            syncObj.put("allow_lan_http", it)
            if (!saveSettings()) {
                reloadData()
                renderActiveTab()
            }
        })

        val statusTv = makeSubtitle("")
        if (loggedIn) {
            val user = sess.optJSONObject("user") ?: JSONObject()
            card.addView(makeSubtitle("已登录：${user.optString("username")} (${user.optString("email")})\n节点：${sess.optString("server_url")} · Rev.${sess.optLong("sync_rev", 0)}"))

            val row1 = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(10), 0, 0)
            }
            row1.addView(makeActionButton("立即五端同步", primary = true) {
                statusTv.text = "正在同步..."
                io.execute {
                    val res = runCatching { JSONObject(XingYuNative.syncNow(nativeHandle)) }.getOrNull()
                    runOnUiThread {
                        if (res?.optBoolean("ok", false) == true) {
                            reloadData()
                            XingYuCoreHolder.notifySettingsUpdated(this)
                            statusTv.text = "✅ 同步完成"
                            renderActiveTab()
                        } else {
                            statusTv.text = "❌ 同步失败：${res?.optString("error")}"
                        }
                    }
                }
            })
            row1.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
            row1.addView(makeActionButton("退出登录", primary = false) {
                if (XingYuNative.authLogout(nativeHandle) == 1) {
                    toast("已退出登录")
                    renderActiveTab()
                } else {
                    statusTv.text = "❌ 退出登录失败，请稍后重试"
                }
            })
            card.addView(row1)

            val expectedUid = user.optString("user_id", "")
            val expectedSrv = sess.optString("server_url", "")
            card.addView(makeActionButton("永久注销并删除账号", primary = false, danger = true) {
                AlertDialog.Builder(this)
                    .setTitle("确认永久注销账号")
                    .setMessage("此操作将立即从同步服务器永久删除您的账号（${user.optString("username")}）、设备绑定记录与云端词库偏好，且不可撤销。")
                    .setNegativeButton("取消", null)
                    .setPositiveButton("确认永久删除") { _, _ ->
                        io.execute {
                            val res = runCatching {
                                JSONObject(XingYuNative.deleteAccountFor(nativeHandle, expectedUid, expectedSrv))
                            }.getOrNull()
                            runOnUiThread {
                                if (res?.optBoolean("ok", false) == true) {
                                    toast("账号及云端数据已永久删除")
                                    renderActiveTab()
                                } else {
                                    statusTv.text = "❌ 注销失败：${res?.optString("error")}"
                                }
                            }
                        }
                    }
                    .show()
            }.apply {
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    dp(42)
                ).apply { topMargin = dp(10) }
            })
        } else {
            val serverInput = makeFieldInput("同步服务器地址（如 https://sync.example.com）", syncObj.optString("server_url"))
            val userInput = makeFieldInput("用户名（登录时可填用户名或邮箱）", "")
            val emailInput = makeFieldInput("邮箱（仅注册新账号时填写）", "")
            val passInput = makeFieldInput("密码（至少 6 位）", "", password = true)
            val devName = "${Build.MANUFACTURER} ${Build.MODEL}".trim()

            card.addView(serverInput)
            card.addView(userInput)
            card.addView(emailInput)
            card.addView(passInput)

            val row = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(10), 0, 0)
            }
            row.addView(makeActionButton("登录", primary = true) {
                statusTv.text = "正在登录..."
                val u = serverInput.text.toString().trim()
                val id = userInput.text.toString().trim()
                val pw = passInput.text.toString()
                io.execute {
                    val res = runCatching { JSONObject(XingYuNative.authLogin(nativeHandle, u, id, pw, devName)) }.getOrNull()
                    runOnUiThread {
                        if (res?.optBoolean("ok", false) == true) {
                            toast("登录成功")
                            reloadData()
                            renderActiveTab()
                        } else {
                            statusTv.text = "❌ 登录失败：${res?.optString("error")}"
                        }
                    }
                }
            })
            row.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
            row.addView(makeActionButton("注册新账号", primary = false) {
                statusTv.text = "正在注册..."
                val u = serverInput.text.toString().trim()
                val un = userInput.text.toString().trim()
                val em = emailInput.text.toString().trim()
                val pw = passInput.text.toString()
                io.execute {
                    val res = runCatching { JSONObject(XingYuNative.authRegister(nativeHandle, u, un, em, pw, devName)) }.getOrNull()
                    runOnUiThread {
                        if (res?.optBoolean("ok", false) == true) {
                            toast("注册并登录成功")
                            reloadData()
                            renderActiveTab()
                        } else {
                            statusTv.text = "❌ 注册失败：${res?.optString("error")}"
                        }
                    }
                }
            })
            card.addView(row)
        }
        card.addView(statusTv)
        contentContainer.addView(card)
    }

    private fun currentAppVersion(): String {
        return runCatching {
            packageManager.getPackageInfo(packageName, 0).versionName
        }.getOrNull()?.trim()?.trimStart('v', 'V').takeIf { !it.isNullOrEmpty() } ?: "1.0.0"
    }

    @Suppress("DEPRECATION")
    private fun isOfficialReleaseSigned(): Boolean {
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

    private data class SemVer(val major: Int, val minor: Int, val patch: Int, val pre: String?) : Comparable<SemVer> {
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

    private fun parseSemVer(raw: String): SemVer? {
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

    private fun isNewerSemVer(current: String, latest: String): Boolean {
        val c = parseSemVer(current) ?: return false
        val l = parseSemVer(latest) ?: return false
        return l > c
    }

    private fun validateReleaseDownloadUrl(raw: String) {
        val u = URI(raw)
        require(u.scheme == "https") { "仅允许 HTTPS 下载地址" }
        require(u.host == "github.com" && (u.port == -1 || u.port == 443)) { "下载地址域名不在官方白名单内" }
        require(u.userInfo == null) { "下载地址不允许包含凭据" }
        val p = u.path ?: ""
        require(p.startsWith("/swy2018/XingYuIME/releases/download/") && !p.contains("..")) {
            "下载地址不在官方发布目录内"
        }
    }

    private fun openVerifiedHttps(rawUrl: String, allowReleaseRedirects: Boolean, readTimeoutMs: Int): HttpsURLConnection {
        var cur = URI(rawUrl)
        for (hop in 0..5) {
            require(cur.scheme == "https") { "拒绝非 HTTPS 连接" }
            require(cur.port == -1 || cur.port == 443) { "拒绝非标准端口" }
            require(cur.userInfo == null) { "拒绝携带凭据的跳转" }
            val host = cur.host ?: throw IllegalArgumentException("无效主机名")
            if (hop == 0 && !allowReleaseRedirects) {
                require(host == "api.github.com") { "API 主机不在白名单内" }
            } else {
                require(host in allowedDownloadHosts) { "拒绝跳转至未授权域名: $host" }
            }
            val conn = (URL(cur.toString()).openConnection() as HttpsURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = 12_000
                readTimeout = readTimeoutMs
                setRequestProperty("User-Agent", "XingYuIME-Android/${currentAppVersion()}")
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
                require(total <= maxBytes) { "安装包体积超出安全上限" }
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    private fun fetchAndroidUpdate(): AndroidUpdateInfo {
        val currentVer = currentAppVersion()
        val apiConn = openVerifiedHttps(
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
        require(parseSemVer(latestVer) != null) { "无效的发布版本号: $latestVer" }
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
        // AND01: Never silently claim up-to-date when a newer release exists without an official signed APK!
        require(apkUrl.isNotEmpty()) {
            "发现新版本 v$latestVer，但该版本尚未包含官方签名 Android 安装包 ($expectedApk)，请稍后重试或前往 Releases 查看"
        }

        validateReleaseDownloadUrl(apkUrl)
        var expectedSha = ""
        for (sumUrl in listOf(sidecarUrl, sumsUrl)) {
            if (sumUrl.isEmpty() || expectedSha.isNotEmpty()) continue
            runCatching {
                validateReleaseDownloadUrl(sumUrl)
                val c = openVerifiedHttps(sumUrl, allowReleaseRedirects = true, readTimeoutMs = 15_000)
                val txt = try { readBoundedUtf8(c, 64 * 1024) } finally { c.disconnect() }
                parseSha256ForAsset(txt, expectedApk)?.let { expectedSha = it }
            }
        }
        require(expectedSha.length == 64) { "新版本缺少可验证的 SHA-256 校验值，已拒绝自动更新" }

        return AndroidUpdateInfo(currentVer, latestVer, true, expectedApk, apkUrl, apkSize, expectedSha)
    }

    private fun downloadVerifiedApk(info: AndroidUpdateInfo): File = synchronized(updateDownloadLock) {
        val maxApkBytes = 100L * 1024L * 1024L
        validateReleaseDownloadUrl(info.apkUrl)
        require(info.apkName == "XingYuIME-${info.latestVersion}-Android-arm64.apk") { "APK 文件名校验失败" }
        require(info.expectedSha256.length == 64) { "缺少有效的 SHA-256 校验值" }

        val updatesDir = File(cacheDir, "updates").apply { mkdirs() }
        val finalFile = File(updatesDir, info.apkName)
        if (finalFile.isFile) {
            val existingHash = runCatching { sha256File(finalFile, maxApkBytes) }.getOrNull()
            if (existingHash == info.expectedSha256) {
                return@synchronized finalFile
            }
            finalFile.delete()
        }

        val partFile = File(updatesDir, "${info.apkName}.${UUID.randomUUID()}.part")
        val conn = openVerifiedHttps(info.apkUrl, allowReleaseRedirects = true, readTimeoutMs = 120_000)
        try {
            val code = conn.responseCode
            require(code in 200..299) { "下载 APK 返回 HTTP $code" }
            val cl = conn.contentLengthLong
            if (cl > maxApkBytes) throw IllegalStateException("APK 体积超出安全上限 (100 MB)")
            val md = MessageDigest.getInstance("SHA-256")
            var written = 0L
            conn.inputStream.use { ins ->
                FileOutputStream(partFile).use { fos ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = ins.read(buf)
                        if (n <= 0) break
                        written += n
                        if (written > maxApkBytes) throw IllegalStateException("APK 体积超出安全上限 (100 MB)")
                        md.update(buf, 0, n)
                        fos.write(buf, 0, n)
                    }
                    fos.fd.sync()
                }
            }
            val actual = md.digest().joinToString("") { "%02x".format(it) }
            if (actual != info.expectedSha256) {
                partFile.delete()
                throw SecurityException("SHA-256 校验不匹配，已删除异常文件")
            }
            if (finalFile.exists()) finalFile.delete()
            if (!partFile.renameTo(finalFile)) {
                partFile.delete()
                throw IllegalStateException("保存已校验安装包失败")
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

    private fun launchVerifiedApkInstall(apkFile: File) {
        // AND02: Guard installer & settings intent launches so ActivityNotFoundException/SecurityException never crashes UI
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !packageManager.canRequestPackageInstalls()) {
                updateStatusMessage = "⚠️ SHA-256 已校验通过。请在系统设置中开启「允许安装星语更新」，返回后再次点击即可直接安装。"
                renderActiveTab()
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
            updateStatusMessage = "❌ 无法调起系统安装器：${err.message ?: "设备不支持应用内安装"}"
            renderActiveTab()
        }
    }

    private fun renderPrivacyTab() {
        val ver = currentAppVersion()
        val info = cachedUpdate
        val officialSigned = isOfficialReleaseSigned()

        // 1. Built-in SHA-256 Verified Self-Updater Card (AND04: accurately reflect actual APK signing identity)
        val signTag = if (officialSigned) "官方持久签名" else "调试/社区签名"
        val updateCard = makeCard("版本更新 · 当前 v$ver（$signTag）")
        val summary = when {
            info?.hasUpdate == true -> {
                val mb = if (info.apkSize > 0) String.format("%.1f MB", info.apkSize / (1024.0 * 1024.0)) else ""
                if (officialSigned) {
                    "发现新版本 v${info.latestVersion} $mb\n安装前自动校验官方 SHA-256 哈希，更新后保留全部个人词库与设置。"
                } else {
                    "发现官方正式版 v${info.latestVersion} $mb\n注意：当前安装的是非官方/社区签名构建，升级到官方正式签名版前请先备份词库并卸载当前版本。"
                }
            }
            info != null -> "✅ 当前已是最新版本 v${info.currentVersion}。"
            officialSigned -> "点击下方从 GitHub Releases 检查官方正式签名更新（强制 HTTPS + 流式 SHA-256 校验，无缝覆盖升级并保留词库）。"
            else -> "当前构建为调试或社区临时签名，无法直接覆盖升级至官方正式签名版；正式发布包支持应用内无缝覆盖更新。"
        }
        updateCard.addView(makeSubtitle(summary))
        if (updateStatusMessage.isNotEmpty()) {
            updateCard.addView(makeSubtitle(updateStatusMessage))
        }

        val btnRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(10), 0, 0)
        }
        btnRow.addView(makeActionButton(if (updateBusy) "处理中..." else "检查更新", primary = info?.hasUpdate != true) {
            if (updateBusy) return@makeActionButton
            updateBusy = true
            updateStatusMessage = "正在连接 GitHub Releases 检查最新版本..."
            renderActiveTab()
            io.execute {
                val result = runCatching { fetchAndroidUpdate() }
                runOnUiThread {
                    updateBusy = false
                    if (isFinishing || isDestroyed) return@runOnUiThread
                    result.onSuccess { fetched ->
                        cachedUpdate = fetched
                        updateStatusMessage = if (fetched.hasUpdate) {
                            "✨ 发现新版本 v${fetched.latestVersion}（SHA-256: ${fetched.expectedSha256.take(12)}…）"
                        } else {
                            "✅ 当前已是最新版本 v${fetched.currentVersion}"
                        }
                    }.onFailure { err ->
                        updateStatusMessage = "❌ 检查更新失败：${err.message ?: "网络异常"}"
                    }
                    renderActiveTab()
                }
            }
        })
        if (info?.hasUpdate == true && officialSigned) {
            btnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
            btnRow.addView(makeActionButton(if (updateBusy) "校验下载中..." else "校验并更新 v${info.latestVersion}", primary = true) {
                if (updateBusy) return@makeActionButton
                updateBusy = true
                updateStatusMessage = "正在下载 v${info.latestVersion} 并执行流式 SHA-256 校验..."
                renderActiveTab()
                io.execute {
                    val result = runCatching { downloadVerifiedApk(info) }
                    runOnUiThread {
                        updateBusy = false
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        result.onSuccess { apkFile ->
                            updateStatusMessage = "✅ SHA-256 校验通过，正在调起系统安装器..."
                            renderActiveTab()
                            launchVerifiedApkInstall(apkFile)
                        }.onFailure { err ->
                            updateStatusMessage = "❌ 更新失败：${err.message ?: "下载或校验异常"}"
                            renderActiveTab()
                        }
                    }
                }
            })
        } else if (info?.hasUpdate == true) {
            btnRow.addView(View(this).apply { layoutParams = LinearLayout.LayoutParams(dp(8), 1) })
            btnRow.addView(makeActionButton("前往官方 Releases 迁移", primary = true) {
                runCatching {
                    startActivity(
                        Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/swy2018/XingYuIME/releases/latest"))
                    )
                }.onFailure {
                    updateStatusMessage = "❌ 无法打开浏览器，请手动访问 https://github.com/swy2018/XingYuIME/releases"
                    renderActiveTab()
                }
            })
        }
        updateCard.addView(btnRow)
        contentContainer.addView(updateCard)

        // 2. Privacy & Open-Source Statement Card
        val card = makeCard("隐私保护与开源声明")
        card.addView(makeSubtitle(
            "• 零遥测 / 零广告 / 零云端上报：星语输入法所有打字、全拼/双拼解码、日语假名转换、台湾繁体转换及个人词频记忆均在本地离线完成。\n\n" +
                "• 密码框强制保护：系统密码输入栏自动禁用组词、禁用本地学习、禁用 AI 混输。\n\n" +
                "• 按需联网：仅当您主动配置并开启「AI 混输」、登录自托管「云同步」、下载专业扩展词库或手动「检查更新」时，才会发起加密网络请求；您的私密 AI Token 绝不会上传至同步服务器。\n\n" +
                "• 账号注销权：登录云同步后，您可随时在「云同步」页一键永久删除服务器上的全部个人数据。\n\n" +
                "• 开源协议：Apache-2.0（内置基础词库源自 CC-BY-4.0 万象开源词库，完整致谢见仓库 THIRD_PARTY_NOTICES.md）。"
        ))
        contentContainer.addView(card)
    }

    private fun makeCard(title: String): LinearLayout {
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(14), dp(16), dp(14))
            background = roundedBox(Color.WHITE, Color.parseColor("#E2E8F0"), 12f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { bottomMargin = dp(12) }
            addView(TextView(this@MainActivity).apply {
                text = title
                typeface = Typeface.DEFAULT_BOLD
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 15.5f)
                setTextColor(Color.parseColor("#0F172A"))
                setPadding(0, 0, 0, dp(4))
            })
        }
    }

    private fun makeSubtitle(textStr: String): TextView {
        return TextView(this).apply {
            text = textStr
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            setTextColor(Color.parseColor("#475569"))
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
                setTextColor(Color.parseColor("#1E293B"))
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
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            inputType = if (password) {
                InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            } else {
                InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            }
            setPadding(dp(12), dp(10), dp(12), dp(10))
            background = roundedBox(Color.parseColor("#F8FAFC"), Color.parseColor("#CBD5E1"), 8f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = dp(8) }
        }
    }

    private fun makeActionButton(
        label: String,
        primary: Boolean,
        danger: Boolean = false,
        onClick: () -> Unit,
    ): Button {
        val bg = when {
            danger -> Color.parseColor("#FEF2F2")
            primary -> Color.parseColor("#2563EB")
            else -> Color.parseColor("#F1F5F9")
        }
        val fg = when {
            danger -> Color.parseColor("#DC2626")
            primary -> Color.WHITE
            else -> Color.parseColor("#1E293B")
        }
        val stroke = when {
            danger -> Color.parseColor("#FCA5A5")
            primary -> Color.TRANSPARENT
            else -> Color.parseColor("#CBD5E1")
        }
        return Button(this).apply {
            text = label
            isAllCaps = false
            setTextColor(fg)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
            background = roundedBox(bg, stroke, 8f)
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
