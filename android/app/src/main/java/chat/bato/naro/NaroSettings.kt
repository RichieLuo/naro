package chat.bato.naro

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
internal fun SettingsScreen(directory: DeviceDirectory, onBack: () -> Unit) {
    val c = NaroTheme.colors
    val prefs = LocalPrefs.current
    val back = tr("返回", "Back", "戻る")
    Column(
        Modifier.fillMaxSize().background(c.background).topSafeDrawingPadding(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 12.dp)) {
            Text(
                tr("设置"),
                Modifier.align(Alignment.Center).semantics { heading() },
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
            )
            Box(
                Modifier.align(Alignment.CenterStart)
                    .size(44.dp)
                    .clip(CircleShape)
                    .background(c.soft)
                    .clickable(onClick = onBack)
                    .semantics { contentDescription = back },
                contentAlignment = Alignment.Center,
            ) {
                Text("‹", fontSize = 30.sp, lineHeight = 30.sp)
            }
        }
        Column(
            Modifier.widthIn(max = 512.dp)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            SettingsSection(tr("通用")) {
                SettingsChoice(tr("界面语言"), "language", prefs.language, languageNames)
                Spacer(Modifier.height(8.dp))
                SettingsChoice(
                    tr("外观"),
                    "appearance",
                    prefs.appearance,
                    listOf("system" to tr("跟随系统"), "light" to tr("浅色"), "dark" to tr("深色")),
                    tr("跟随当前设备的系统外观，切换后立即生效。"),
                )
            }
            SettingsSection(tr("会话")) {
                directory.client?.takeIf { it.paired }?.let { api ->
                    key(api.cacheScope) { DefaultSessionModelSetting(api) }
                    Spacer(Modifier.height(8.dp))
                }
                SettingsChoice(
                    tr("思考强度显示"),
                    "effortDisplay",
                    prefs.effortDisplay,
                    listOf("color" to tr("颜色"), "text" to tr("文字")),
                )
                Spacer(Modifier.height(8.dp))
                SettingsChoice(
                    tr("回复期间的发送方式"),
                    "sendMode",
                    prefs.sendMode,
                    listOf("queue" to tr("加入队列"), "steer" to tr("引导会话")),
                    tr("加入队列会在当前回复结束后发送。引导会话会把消息送入正在回复的当前轮。"),
                )
            }
            SettingsSection(tr("登录与隐私")) { AccountSettings(directory) }
        }
    }
}

@Composable
private fun DefaultSessionModelSetting(api: NaroApi) {
    val context = LocalContext.current
    val colors = NaroTheme.colors
    val catalogs = remember { mutableStateMapOf<String, JSONObject>() }
    var defaults by remember { mutableStateOf(NewSessionDefaults.load(context, api)) }
    var open by remember { mutableStateOf(false) }
    val available = api.activeEngines
    var provider by remember {
        mutableStateOf(
            defaults.engine?.takeIf { it in available }
                ?: available.firstOrNull()
                ?: defaults.engine
                ?: "codex",
        )
    }
    val saved = defaults.configs[provider]
    val title = tr("引擎默认配置")
    fun update(value: NewSessionDefaults) {
        defaults = value
        NewSessionDefaults.save(context, api, value)
    }

    SettingsChoice(
        tr("默认引擎"), "defaultEngine", defaults.engine.orEmpty(),
        listOf("" to tr("自动选择")) + available.map { it to chatEngine(it) },
        showEngineLogos = true,
        onChoose = { update(defaults.copy(engine = it.ifBlank { null })) },
    )

    Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
    Row(
        Modifier.fillMaxWidth()
            .heightIn(min = 44.dp)
            .clip(RoundedCornerShape(13.dp))
            .background(colors.ink.copy(alpha = if (colors.dark) .09f else .05f))
            .clickable {
                provider = defaults.engine?.takeIf { it in available }
                    ?: available.firstOrNull()
                    ?: defaults.engine
                    ?: "codex"
                open = true
            }
            .testTag("settings.defaultModel")
            .padding(horizontal = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ChatLabel(tr("模型和思考强度"), 14, true, modifier = Modifier.weight(1f), lines = 1)
        ChatIcon("down", colors.muted, 14.dp)
    }
    ChatLabel(tr("分别设置每个引擎的模型和思考强度。"), 13, color = colors.muted)

    if (open) {
        val jobs = rememberCoroutineScope()
        var error by remember(provider) { mutableStateOf("") }
        var loading by remember(provider) { mutableStateOf(false) }
        suspend fun readCatalog(engine: String, refresh: Boolean = false) {
            loading = true
            error = ""
            try {
                catalogs[engine] = api.chatModelCatalog(engine, refresh)
            } catch (problem: Exception) {
                val message = chatFailure(problem)
                if (catalogs[engine] == null) error = message
            } finally {
                loading = false
            }
        }
        LaunchedEffect(provider) {
            if (catalogs[provider] == null) readCatalog(provider)
        }
        ChatSheet(title, onDismiss = { open = false }) {
            val choices = catalogs[provider].availableChatModels()
            val model = choices.firstOrNull { it.s("id") == saved?.model }
            val efforts = model.rows("reasoning_efforts").filter { it.s("id").isNotEmpty() }.distinctBy { it.s("id") }
            ChatModelPicker(
                provider, catalogs[provider], saved?.model.orEmpty(),
                onProvider = { provider = it },
                onModel = { id ->
                    val configs = defaults.configs.toMutableMap()
                    if (id == null) configs.remove(provider)
                    else {
                        val supported = choices.firstOrNull { it.s("id") == id }.rows("reasoning_efforts")
                        val retained = saved?.effort?.takeIf { effort -> supported.any { it.s("id") == effort } }
                        configs[provider] = NewSessionModel(id, retained)
                    }
                    update(defaults.copy(configs = configs))
                },
                onRefresh = {
                    val engine = provider
                    jobs.launch { readCatalog(engine, true) }
                },
                automatic = true,
                loading = loading,
                error = error,
                availableProviders = available,
            )
            if (saved != null && efforts.isNotEmpty()) {
                val selected = saved.effort?.takeIf { id -> efforts.any { it.s("id") == id } }
                    ?: model.s("default_reasoning_effort")
                ChatEffortControl(efforts, selected) { effort ->
                    update(defaults.copy(configs = defaults.configs + (provider to saved.copy(effort = effort))))
                }
            }
        }
    }
}

@Composable
private fun SettingsSection(title: String, content: @Composable ColumnScope.() -> Unit) {
    val c = NaroTheme.colors
    Column(
        Modifier.fillMaxWidth()
            .background(c.ink.copy(alpha = if (c.dark) .06f else .04f), RoundedCornerShape(18.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            title,
            Modifier.semantics { heading() }.padding(bottom = 3.dp),
            color = c.muted,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
        )
        content()
    }
}

@Composable
private fun SettingsChoice(
    title: String,
    key: String,
    selected: String,
    options: List<Pair<String, String>>,
    hint: String = "",
    showEngineLogos: Boolean = false,
    onChoose: ((String) -> Unit)? = null,
) {
    val prefs = LocalPrefs.current
    Text(title, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
    SettingsDropdown(selected, options, showEngineLogos = showEngineLogos) { id ->
        if (onChoose != null) onChoose(id) else prefs.change(key, id)
    }
    if (hint.isNotBlank()) Text(hint, color = NaroTheme.colors.muted, fontSize = 13.sp, lineHeight = 19.sp)
}

@Composable
internal fun SettingsDropdown(
    selected: String,
    options: List<Pair<String, String>>,
    placeholder: String = "",
    showEngineLogos: Boolean = false,
    onChoose: (String) -> Unit,
) {
    val c = NaroTheme.colors
    val density = LocalDensity.current
    var open by remember { mutableStateOf(false) }
    var width by remember { mutableIntStateOf(0) }
    Box {
        Row(
            Modifier.fillMaxWidth()
                .onSizeChanged { width = it.width }
                .heightIn(min = 44.dp)
                .clip(RoundedCornerShape(13.dp))
                .background(if (open) c.tint else c.ink.copy(alpha = if (c.dark) .09f else .05f))
                .clickable { open = true }
                .padding(horizontal = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (showEngineLogos && selected in chatEngines) {
                EngineLogo(selected, Modifier.testTag("dropdown.selected.engine.$selected"))
                Spacer(Modifier.width(6.dp))
            }
            val selectedLabel = options.firstOrNull { it.first == selected }?.second
                ?: if (showEngineLogos && selected.isNotBlank()) "${sidebarEngineName(selected)} (${tr("不可用")})"
                else selected.ifBlank { placeholder }
            Text(
                selectedLabel,
                Modifier.weight(1f),
                fontSize = 14.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.width(6.dp))
            DropdownChevron(open, if (open) c.accent else c.muted)
        }
        DropdownMenu(
            expanded = open,
            onDismissRequest = { open = false },
            modifier = Modifier.width(with(density) { width.toDp() }).heightIn(max = 360.dp),
            shape = RoundedCornerShape(18.dp),
            containerColor = c.paper,
        ) {
            options.forEach { (id, label) ->
                val isSelected = id == selected
                DropdownMenuItem(
                    text = { Text(label, fontSize = 14.sp) },
                    leadingIcon = if (showEngineLogos && id in chatEngines) {
                        { EngineLogo(id, Modifier.testTag("dropdown.option.engine.$id")) }
                    } else null,
                    modifier =
                        Modifier.padding(horizontal = 5.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .background(if (isSelected) c.tint else c.paper)
                            .semantics { this.selected = isSelected },
                    trailingIcon = { if (isSelected) Text("✓", color = c.accent) },
                    onClick = {
                        open = false
                        onChoose(id)
                    },
                )
            }
        }
    }
}
