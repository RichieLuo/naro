package chat.bato.naro

import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import java.text.DateFormat
import java.text.NumberFormat
import java.util.Date
import java.util.Locale
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

private const val tokenUsagePage = 0
private const val accountQuotaPage = 1

@Composable
internal fun UsageScreen(api: NaroApi, initial: String, onBack: () -> Unit) {
    val p = NaroTheme.colors
    val locale = Locale.forLanguageTag(LocalPrefs.current.language)
    val zone = LocalDeviceTimeZone.current
    val dateTimeFormat = remember(locale, zone) {
        DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT, locale)
            .apply { timeZone = zone }
    }
    val scope = rememberCoroutineScope()
    val prefs = LocalContext.current.getSharedPreferences("naro.quota-reset", Context.MODE_PRIVATE)
    val key = api.cacheScope
    var page by rememberSaveable { mutableIntStateOf(accountQuotaPage) }
    var period by rememberSaveable { mutableIntStateOf(0) }
    val availableProviders = api.activeEngines
    var engine by rememberSaveable {
        mutableIntStateOf(sidebarProviders.indexOf(initial).coerceAtLeast(0))
    }
    LaunchedEffect(availableProviders) {
        val current = sidebarProviders.getOrNull(engine)
        if (availableProviders.isNotEmpty() && current !in availableProviders) {
            val next = sidebarProviders.indexOf(availableProviders.first())
            if (next >= 0) engine = next
        }
    }
    val provider = sidebarProviders[engine]
    val endpoint = if (page == tokenUsagePage) "/api/usage" else "/api/quotas/$provider"
    val cache = remember(api, key) {
        mutableStateMapOf<String, UsageSnapshot>().apply { putAll(api.cachedUsageReports(key)) }
    }
    var refresh by remember(key, endpoint) { mutableIntStateOf(0) }
    var handledRefresh by remember(key, endpoint) { mutableIntStateOf(0) }
    var busy by remember(key, endpoint) { mutableStateOf(false) }
    var manualRefresh by remember(key, endpoint) { mutableStateOf(false) }
    var error by remember(key, endpoint) { mutableStateOf("") }
    var confirming by remember { mutableStateOf(false) }
    var resetting by remember { mutableStateOf(false) }
    var retryId by remember(key) { mutableStateOf(prefs.getString(key, null)) }
    var notice by remember { mutableStateOf("") }
    val foreground = LocalAppActive.current
    val codexResetting = endpoint == "/api/quotas/codex" && resetting
    LaunchedEffect(api, key, endpoint, refresh, foreground, codexResetting, availableProviders) {
        if (!foreground || codexResetting) return@LaunchedEffect
        if (page == accountQuotaPage && availableProviders.isEmpty()) return@LaunchedEffect
        val force = refresh != handledRefresh
        handledRefresh = refresh
        // A shared request may have finished while this view was inactive.
        cache.putAll(api.cachedUsageReports(key))
        // Revalidate on entry, endpoint changes, and resume without hiding the cached snapshot.
        busy = true
        manualRefresh = force
        error = ""
        try {
            cache[endpoint] = api.loadUsageReport(endpoint, key)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (e.toolAccessDenied) {
                api.forgetUsageReports(key)
                cache.clear()
            }
            error = e.localizedMessage.orEmpty()
        } finally {
            busy = false
        }
    }
    fun reset(id: String) {
        if (resetting) return
        confirming = false
        resetting = true
        notice = ""
        retryId = id
        prefs.edit().putString(key, id).apply()
        scope.launch {
            try {
                val reply = api.post("/api/quotas/codex/reset", toolJson("idempotency_key" to id))
                prefs.edit().remove(key).apply()
                retryId = null
                notice = reply.toolString("message")
                val codex = "/api/quotas/codex"
                val outdated = api.invalidateCodexQuota(key)
                if (outdated == null) cache.remove(codex) else cache[codex] = outdated
                if (page == accountQuotaPage && sidebarProviders[engine] == "codex") refresh++
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (e.toolAccessDenied) {
                    api.forgetUsageReports(key)
                    cache.clear()
                    error = e.localizedMessage.orEmpty()
                }
                notice = e.localizedMessage.orEmpty()
            } finally {
                resetting = false
            }
        }
    }
    Column(Modifier.fillMaxSize().background(p.canvas)) {
        ToolHeader(tr("用量"), onBack) {
            if (!codexResetting && (!busy || !manualRefresh && cache[endpoint] != null)) {
                ToolButton("refresh", tr("刷新"), {
                    if (busy) manualRefresh = true else refresh++
                })
            }
        }
        Column(
            Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            ToolCard {
                val tabs = listOf(accountQuotaPage to tr("账号额度"), tokenUsagePage to tr("Token 用量"))
                ToolSegments(tabs.map { it.second }, tabs.indexOfFirst { it.first == page }) {
                    page = tabs[it].first
                }
                if (page == tokenUsagePage)
                    ToolSegments(listOf(tr("最近 24 小时"), tr("最近 7 天"), tr("最近 30 天")), period) {
                        period = it
                    }
                else
                    EngineSegments(provider, quota = true, providers = availableProviders) {
                        val next = sidebarProviders.indexOf(it)
                        if (next >= 0) engine = next
                    }
            }
            if (error.isNotEmpty()) Text(error, color = p.danger)
            val snapshot = cache[endpoint]
            val updated = snapshot?.updated ?: 0
            if (updated > 0) {
                val time = dateTimeFormat.format(Date(updated))
                ToolLabel(tr("最近更新 {time}").replace("{time}", time))
            }
            val report = snapshot?.report
            if (report == null && busy)
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(
                        Modifier.size(24.dp),
                        color = p.green,
                        strokeWidth = 2.dp,
                    )
                }
            if (report != null && page == tokenUsagePage) {
                val window =
                    report.toolObjects("windows").firstOrNull {
                        it.toolString("period") == listOf("24h", "7d", "30d")[period]
                    }
                val total = window?.optJSONObject("total")
                val grandTotal = tokenTotal(total)
                val engines = window.toolObjects("providers")
                ToolLabel(tr("总消耗"))
                ToolCard {
                    Row(
                        verticalAlignment = Alignment.Bottom,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            tokenCount(grandTotal),
                            color = p.ink,
                            fontWeight = FontWeight.Bold,
                            fontSize = 34.sp,
                        )
                        ToolLabel("Tokens")
                    }
                    if (grandTotal > 0) {
                        Row(Modifier.fillMaxWidth().height(7.dp).clip(CircleShape)) {
                            for (item in engines) {
                                val count = tokenTotal(item.optJSONObject("counts"))
                                if (count > 0)
                                    Spacer(
                                        Modifier.weight(count.toFloat())
                                            .fillMaxHeight()
                                            .background(engineColor(item.toolString("provider")))
                                    )
                            }
                        }
                    }
                    HorizontalDivider(color = p.line)
                    TokenMetrics(total)
                }
                ToolLabel(tr("各引擎明细"))
                for (item in engines) ToolCard {
                    val counts = item.optJSONObject("counts")
                    val count = tokenTotal(counts)
                    val itemProvider = item.toolString("provider")
                    val color = engineColor(itemProvider)
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Spacer(Modifier.size(8.dp).background(color, CircleShape))
                        EngineLogo(itemProvider)
                        Text(
                            sidebarEngineName(itemProvider),
                            Modifier.weight(1f),
                            color = p.ink,
                            fontSize = 17.sp,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Text(tokenCount(count), color = p.ink)
                    }
                    if (grandTotal > 0)
                        LinearProgressIndicator(
                            progress = { (count.toFloat() / grandTotal).coerceIn(0f, 1f) },
                            modifier = Modifier.fillMaxWidth(),
                            color = color,
                            drawStopIndicator = {},
                        )
                    TokenMetrics(counts)
                }
                ToolLabel(tr("统计所连接电脑上的 CLI 历史。输入含缓存读取和写入。"))
            } else if (report != null) {
                val limits = report.toolObjects("limits")
                if (limits.isEmpty()) ToolCard { ToolLabel(tr("暂未返回用量窗口。")) }
                for (limit in limits) {
                    ToolLabel(tr(limit.toolString("name")))
                    ToolCard {
                        for (window in limit.toolObjects("windows")) {
                            val percent = window.toolString("remaining_percent").toIntOrNull()
                            val amount =
                                percent?.let { "$it%" } ?: window.toolString("remaining_amount")
                            Row(
                                Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Text(tr(window.toolString("label")))
                                Text(
                                    tr("剩余 {amount}").replace("{amount}", amount),
                                    fontWeight = FontWeight.SemiBold,
                                )
                            }
                            if (percent != null)
                                LinearProgressIndicator(
                                    progress = { percent.coerceIn(0, 100) / 100f },
                                    modifier = Modifier.fillMaxWidth(),
                                    color = p.green,
                                    drawStopIndicator = {},
                                )
                            if (!window.isNull("resets_at")) {
                                val time = dateTimeFormat.format(Date(window.optLong("resets_at") * 1000L))
                                ToolLabel(tr("{time} 重置").replace("{time}", time))
                            }
                        }
                    }
                }
                if (report.optBoolean("unlimited_credits") || !report.isNull("credit_balance"))
                    ToolCard {
                        Text(
                            tr("积分余额") +
                                "  " +
                                if (report.optBoolean("unlimited_credits")) tr("不限")
                                else report.toolString("credit_balance")
                        )
                    }
                if (
                    provider == "codex" &&
                        (!report.isNull("reset_credits") || retryId != null || notice.isNotBlank())
                ) {
                    CodexResetLabel { ToolLabel(tr("重置 Codex 额度")) }
                    ToolCard {
                        if (!report.isNull("reset_credits"))
                            Text(
                                tr("可用重置次数 {count}")
                                    .replace("{count}", report.toolString("reset_credits"))
                            )
                        if (resetting) ToolLabel(tr("正在重置…"))
                        else
                            ToolAction(
                                tr(if (retryId == null) "重置额度" else "重试重置"),
                                enabled =
                                    retryId != null ||
                                        (!busy &&
                                            error.isEmpty() &&
                                            report.optInt("reset_credits") > 0),
                            ) {
                                val id = retryId
                                if (id == null) confirming = true else reset(id)
                            }
                        if (notice.isNotEmpty()) ToolLabel(notice)
                    }
                }
            }
        }
    }
    if (confirming)
        AlertDialog(
            onDismissRequest = { confirming = false },
            title = { CodexResetLabel { Text(tr("重置 Codex 额度")) } },
            text = { Text(tr("使用 1 次重置机会，立即重置符合条件的 Codex 额度。")) },
            confirmButton = { ToolAction(tr("确认重置")) { reset(UUID.randomUUID().toString()) } },
            dismissButton = { ToolAction(tr("取消")) { confirming = false } },
        )
}

@Composable
private fun CodexResetLabel(content: @Composable () -> Unit) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        EngineLogo("codex")
        content()
    }
}

@Composable
private fun TokenMetrics(counts: JSONObject?) {
    for ((field, label) in
        listOf(
            "input_tokens" to "输入 Token",
            "output_tokens" to "输出 Token",
            "cache_read_tokens" to "缓存读取",
            "cache_write_tokens" to "缓存写入",
        )) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            ToolLabel(tr(label))
            Text(tokenCount(counts?.optLong(field) ?: 0), fontSize = 14.sp)
        }
    }
}

private fun tokenTotal(counts: JSONObject?) =
    (counts?.optLong("input_tokens") ?: 0) + (counts?.optLong("output_tokens") ?: 0)

private fun tokenCount(value: Long): String {
    val formatter = NumberFormat.getNumberInstance().apply { maximumFractionDigits = 2 }
    return when {
        value >= 999_995_000 -> formatter.format(value / 1_000_000_000.0) + "B"
        value >= 1_000_000 -> formatter.format(value / 1_000_000.0) + "M"
        else -> formatter.format(value)
    }
}

@Composable
private fun engineColor(id: String) =
    when (id) {
        "codex" -> NaroTheme.colors.green
        "claude" -> Color(0xffe59342)
        "grok" -> Color(0xff8972be)
        "deepseek" -> Color(0xff4d6bfe)
        else -> Color(0xff3287d2)
    }
