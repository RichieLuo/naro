package chat.bato.naro

import android.view.HapticFeedbackConstants
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.UUID
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject

private val engines = listOf("claude", "codex", "antigravity", "grok")

private suspend fun teamRecords(
    api: NaroApi,
    provider: String,
    session: String,
    run: String,
): List<JSONObject> {
    val filter =
        when {
            session.isNotBlank() ->
                "provider=${segmentChat(provider)}&session_id=${segmentChat(session)}"
            else -> ""
        }
    val url = if (filter.isNotBlank()) "/api/orchestration/runs?$filter" else "/api/orchestration/runs"
    val snapshots = api.get(url).rows("value")
    val mapped =
        snapshots.mapNotNull { snap ->
            val r = snap.optJSONObject("run") ?: return@mapNotNull null
            val helpers = JSONArray()
            for (d in snap.rows("dispatches")) {
                if (d.optBoolean("cleared", false)) continue
                helpers.put(
                    JSONObject()
                        .put("id", d.optString("id"))
                        .put("status", d.optString("status"))
                        .put("goal", d.optString("title").ifBlank { d.optString("spec") })
                        .put("output", d.optString("summary").ifBlank { d.optString("output") })
                        .put("error", d.opt("error"))
                        .put("session_id", d.opt("worker_session_id"))
                        .put("run_id", d.opt("worker_run_id"))
                        .put("reported_model", d.opt("reported_model"))
                        .put("approval", d.opt("approval"))
                        .put("question", d.opt("question"))
                        .put(
                            "profile",
                            JSONObject()
                                .put("id", d.optString("id"))
                                .put("name", d.optString("title"))
                                .put("provider", d.optString("provider"))
                                .put("model", d.opt("model")),
                        ),
                )
            }
            JSONObject()
                .put("id", r.optString("id"))
                .put("parent_provider", r.optString("coordinator_provider"))
                .put("parent_session_id", r.optString("coordinator_session_id"))
                .put("parent_run_id", r.optString("coordinator_run_id"))
                .put("cwd", r.optString("cwd"))
                .put("scope", "session")
                .put("status", r.optString("status"))
                .put("helpers", helpers)
        }
    return matchingTeams(mapped, provider, session, run)
}

private fun matchingTeams(
    records: List<JSONObject>,
    provider: String,
    session: String,
    run: String,
): List<JSONObject> =
    records.filter { record ->
        record.s("parent_provider") == provider &&
            if (session.isNotBlank()) record.s("parent_session_id") == session
            else run.isNotBlank() && record.s("parent_run_id") == run
    }

@Composable
internal fun teamReusable(provider: String, session: String, run: String): JSONObject? =
    matchingTeams(LocalSessionInventory.current?.teamRecords.orEmpty(), provider, session, run)
        .firstOrNull()
        ?.takeIf { it.s("scope") == "session" && it.s("status") !in listOf("stopping", "stopped") }
        ?.optJSONObject("authorization")
        ?.takeIf { it.optBoolean("enabled", true) }

@Composable
internal fun TeamActivityCard(provider: String, session: String, run: String, onClick: () -> Unit) {
    val p = NaroTheme.colors
    val helpers =
        matchingTeams(LocalSessionInventory.current?.teamRecords.orEmpty(), provider, session, run)
            .flatMap { it.rows("helpers") }
    if (helpers.isEmpty()) return
    val waiting =
        helpers.count {
            it.optJSONObject("approval") != null || it.optJSONObject("question") != null
        }
    val active = helpers.count { it.s("status") !in listOf("completed", "failed", "stopped") }
    Row(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(p.soft)
            .clickable(onClick = onClick)
            .padding(12.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ChatIcon("team", if (waiting > 0) p.warning else p.accent)
        Column(Modifier.weight(1f)) {
            Text(
                tr("智能团队动态", "Smart Team Activity", "スマートチームの状況"),
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold,
            )
            val summary =
                when {
                    waiting > 0 ->
                        tr(
                            "待你处理 ${waiting} 项",
                            "${waiting} awaiting your input",
                            "${waiting} 件の対応待ち",
                        )
                    active > 0 -> tr("${active} 位成员正在协作", "${active} active", "${active} 名が作業中")
                    else ->
                        tr(
                            "${helpers.size} 项协作已完成",
                            "${helpers.size} completed",
                            "${helpers.size} 件完了",
                        )
                }
            Text(summary, fontSize = 12.sp, color = p.muted)
        }
        ChatIcon("right", p.muted, 14.dp)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ChatHelpers(
    api: NaroApi,
    provider: String,
    sessionId: String,
    runId: String,
    directory: String,
    show: String,
    onDismiss: () -> Unit,
    existing: JSONObject? = null,
    onAuthorize: (JSONObject) -> Unit,
) {
    val access = LocalSessionInventory.current?.teamAccessRevision
    val openingAccess = remember { access }
    LaunchedEffect(access) { if (access != openingAccess) onDismiss() }
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = state,
        containerColor = NaroTheme.colors.paper,
    ) {
        key(api.cacheScope, provider, sessionId, runId, directory, show) {
            if (show == "helperActivity")
                TeamActivity(api, provider, sessionId, runId, directory, onDismiss)
            else TeamProfiles(api, provider, sessionId, runId, existing, onDismiss, onAuthorize)
        }
    }
}

@Composable
private fun TeamProfiles(
    api: NaroApi,
    provider: String,
    sessionId: String,
    runId: String,
    existing: JSONObject?,
    onDismiss: () -> Unit,
    onAuthorize: (JSONObject) -> Unit,
) {
    val palette = NaroTheme.colors
    val profiles = remember { mutableStateListOf<JSONObject>() }
    val catalogs = remember { mutableStateMapOf<String, JSONObject>() }
    var saved by remember { mutableStateOf(emptySet<String>()) }
    var previous by remember { mutableStateOf(existing) }
    var scope by remember { mutableStateOf(existing.s("scope").ifBlank { "session" }) }
    var ready by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var revision by remember { mutableIntStateOf(0) }
    var error by remember { mutableStateOf("") }
    val jobs = rememberCoroutineScope()
    val availableEngines = api.activeEngines
    fun fresh(): JSONObject {
        val used = profiles.map { it.s("provider") }
        val next =
            availableEngines.firstOrNull { it != provider && it !in used }
                ?: availableEngines.firstOrNull { it != provider }
                ?: availableEngines.firstOrNull()
                ?: engines.first()
        return chatJson(
            "id" to UUID.randomUUID().toString(),
            "provider" to next,
            "name" to "",
            "purpose" to "",
            "read_only" to false,
        )
    }
    LaunchedEffect(revision) {
        ready = false
        error = ""
        try {
            api.get("/api/collaboration-capabilities")
            val records = teamRecords(api, provider, sessionId, runId)
            previous =
                existing
                    ?: records
                        .firstOrNull {
                            it.s("scope") == "session" &&
                                it.s("status") !in listOf("stopping", "stopped")
                        }
                        ?.optJSONObject("authorization")
            val stored = api.get("/api/helper-profiles").rows("value")
            saved = stored.map { it.s("id") }.toSet()
            if (profiles.isEmpty()) {
                profiles.addAll(previous.rows("profiles").ifEmpty { stored })
                if (profiles.isEmpty()) profiles.add(fresh())
                scope = previous.s("scope").ifBlank { "session" }
            }
            coroutineScope {
                availableEngines
                    .map { engine ->
                        async {
                            val refresh = if (revision > 0) "&refresh=true" else ""
                            val result =
                                try {
                                    api.get("/api/models/$engine?settings=true$refresh")
                                } catch (e: NaroHttpError) {
                                    if (e.status == 401 || e.status == 403) throw e
                                    else JSONObject()
                                }
                            engine to result
                        }
                    }
                    .awaitAll()
                    .forEach { (engine, catalog) -> catalogs[engine] = catalog }
            }
            ready = true
        } catch (e: Exception) {
            error = chatFailure(e)
            if (e is NaroHttpError && e.status in listOf(401, 403)) {
                profiles.clear()
                previous = null
                catalogs.clear()
            }
        }
    }
    fun save(enabled: Boolean) {
        if (busy) return
        busy = true
        jobs.launch {
            try {
                val result = JSONObject(previous?.toString() ?: "{}")
                result.put("enabled", enabled).put("scope", if (enabled) scope else "session")
                if (enabled) {
                    val updated =
                        profiles.map { profile ->
                            api.post(
                                "/api/helper-profiles",
                                chatJson(
                                    "operation_id" to UUID.randomUUID().toString(),
                                    "profile" to profile,
                                ),
                            )
                        }
                    for (id in saved - updated.map { it.s("id") }.toSet()) {
                        api.post("/api/helper-profiles/${segmentChat(id)}/delete")
                    }
                    result.put("profiles", JSONArray(updated))
                    val team = teamRecords(api, provider, sessionId, runId).firstOrNull {
                        it.s("status") in listOf("active", "parent_finished") &&
                            it.optJSONObject("authorization")?.optBoolean("enabled") == true
                    }
                    if (team != null) {
                        api.post("/api/collaborations/${segmentChat(team.s("id"))}/actions",
                            chatJson("action" to "update_profiles", "profiles" to JSONArray(updated),
                                "operation_id" to UUID.randomUUID().toString()))
                    }
                    if (!result.has("max_helpers")) result.put("max_helpers", 6)
                    if (!result.has("max_attempts")) result.put("max_attempts", 24)
                    if (!result.has("timeout_seconds")) result.put("timeout_seconds", 1200)
                } else {
                    result.put("profiles", JSONArray())
                    for (record in
                        teamRecords(api, provider, sessionId, runId).filter {
                            it.s("status") !in listOf("stopping", "stopped")
                        }) {
                        api.post(
                            "/api/collaborations/${segmentChat(record.s("id"))}/actions",
                            chatJson(
                                "action" to "stop",
                                "operation_id" to UUID.randomUUID().toString(),
                            ),
                        )
                    }
                }
                onAuthorize(result)
                onDismiss()
            } catch (e: Exception) {
                error = chatFailure(e)
            } finally {
                busy = false
            }
        }
    }
    Column(Modifier.fillMaxWidth().fillMaxHeight(.9f)) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                tr("智能团队", "Smart Teams", "スマートチーム"),
                Modifier.weight(1f),
                fontWeight = FontWeight.SemiBold,
            )
            ChatGlyph("refresh", tr("刷新模型"), enabled = !busy) { revision++ }
            ChatGlyph("close", tr("关闭"), onClick = onDismiss)
        }
        Text(
            tr(
                "主 AI 按需分配任务给团队成员，支持并行协作。",
                "The lead AI delegates tasks to team members, who can work in parallel.",
                "主担当の AI が必要に応じてタスクを振り分け、並行作業を進めます。",
            ),
            Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
            fontSize = 13.sp,
            color = palette.muted,
        )
        Column(
            Modifier.weight(1f)
                .fillMaxWidth()
                .background(palette.canvas)
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (!ready && error.isEmpty()) CircularProgressIndicator(Modifier.size(22.dp))
            profiles.forEachIndexed { index, profile ->
                key(profile.s("id")) {
                    TeamMember(
                        profile,
                        catalogs[profile.s("provider")],
                        availableEngines,
                        profiles.size > 1,
                        onRemove = { profiles.removeAt(index) },
                        onChange = { profiles[index] = it },
                    )
                }
            }
            if (ready)
                OutlinedButton(
                    onClick = { profiles.add(fresh()) },
                    enabled = !busy && profiles.size < 12,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(tr("添加团队成员", "Add team member", "メンバーを追加"))
                }
            if (error.isNotEmpty()) Text(tr(error), color = palette.danger)
            if (previous?.optBoolean("enabled") == true)
                TextButton(onClick = { save(false) }, enabled = !busy && ready) {
                    Text(
                        tr("关闭智能团队", "Disable Smart Teams", "スマートチームをオフにする"),
                        color = palette.danger,
                    )
                }
        }
        Row(
            Modifier.fillMaxWidth().padding(12.dp),
            horizontalArrangement = Arrangement.spacedBy(5.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            listOf(
                    "session" to tr("当前会话", "This session", "このセッション"),
                    "turn" to tr("仅本轮", "This turn", "今回のみ"),
                )
                .forEach { (id, label) ->
                    ChatChip(label, selected = scope == id, enabled = !busy) { scope = id }
                }
            Spacer(Modifier.weight(1f))
            Button(onClick = { save(true) }, enabled = ready && !busy && profiles.isNotEmpty()) {
                Text(tr("保存并启用", "Save & Enable", "保存して有効化"), fontSize = 13.sp)
            }
        }
    }
}

@Composable
private fun TeamMember(
    profile: JSONObject,
    catalog: JSONObject?,
    availableEngines: List<String>,
    removable: Boolean,
    onRemove: () -> Unit,
    onChange: (JSONObject) -> Unit,
) {
    val p = NaroTheme.colors
    val engine = profile.s("provider")
    val name = profile.s("name")
    val fallback = "" to tr("跟随 CLI 默认", "Use CLI default", "CLI のデフォルトに従う")
    fun change(key: String, value: Any?, reset: List<String> = emptyList()) {
        val next = JSONObject(profile.toString()).put(key, value)
        reset.forEach { next.remove(it) }
        onChange(next)
    }
    Column(
        Modifier.fillMaxWidth()
            .background(p.paper, RoundedCornerShape(14.dp))
            .border(1.dp, p.line, RoundedCornerShape(14.dp))
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            EngineLogo(engine, contentDescription = chatEngine(engine).takeIf { name.isNotBlank() })
            Text(
                name.ifBlank { chatEngine(engine) },
                Modifier.weight(1f),
                fontWeight = FontWeight.SemiBold,
            )
            if (removable)
                ChatGlyph(
                    "close",
                    tr("移除团队成员", "Remove team member", "メンバーを削除"),
                    onClick = onRemove,
                )
        }
        TeamChoice(tr("引擎"), engine, availableEngines.map { it to chatEngine(it) }, showEngineLogos = true) {
            if (engine != it)
                change(
                    "provider",
                    it,
                    listOf("model", "permission_mode", "reasoning_effort", "fast_mode"),
                )
        }
        val models =
            catalog.rows("models").filter { it.s("id").isNotEmpty() && it.s("id") != "default" }
        TeamChoice(
            tr("模型"),
            profile.s("model"),
            listOf(fallback) + models.map { it.s("id") to it.s("label").ifBlank { it.s("id") } },
        ) {
            change("model", it.ifEmpty { null }, listOf("reasoning_effort", "fast_mode"))
        }
        listOf(
                "name" to tr("成员名称（可选）", "Name (optional)", "メンバー名（任意）"),
                "purpose" to tr("擅长 / 职责（可选）", "Specialty / role (optional)", "得意分野・役割（任意）"),
            )
            .forEach { (key, label) ->
                OutlinedTextField(
                    profile.s(key),
                    { change(key, it) },
                    Modifier.fillMaxWidth(),
                    placeholder = { Text(label, fontSize = 14.sp, color = p.placeholder) },
                    colors = NaroTheme.outlinedTextFieldColors(),
                    singleLine = key == "name",
                )
            }
        val readOnly = profile.optBoolean("read_only")
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(tr("只读模式", "Read-only mode", "読み取り専用モード"), Modifier.weight(1f), fontSize = 14.sp)
            Switch(readOnly, { change("read_only", it, listOf("permission_mode")) })
        }
        if (!readOnly)
            TeamChoice(
                tr("权限模式", "Permission mode", "権限モード"),
                profile.s("permission_mode"),
                listOf(fallback) +
                    catalog.rows("permission_modes").map { it.s("id") to tr(it.s("label")) },
            ) {
                change("permission_mode", it.ifEmpty { null })
            }
        val model =
            models.firstOrNull {
                it.s("id") == profile.s("model").ifBlank { catalog.s("default_model") }
            }
        val efforts = model.rows("reasoning_efforts")
        if (efforts.isNotEmpty()) {
            val view = LocalView.current
            val currentEffort =
                profile.s("reasoning_effort").ifBlank { model.s("default_reasoning_effort") }
            TeamChoice(
                tr("思考强度"),
                currentEffort,
                efforts.map { it.s("id") to tr(it.s("label")) },
            ) { next ->
                if (next != currentEffort)
                    view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                change("reasoning_effort", next)
            }
        }
        if (model?.optBoolean("fast_mode") == true) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(tr("快速模式"), Modifier.weight(1f), fontSize = 14.sp)
                Switch(
                    profile.optBoolean("fast_mode", model.optBoolean("default_fast_mode")),
                    { change("fast_mode", it) },
                )
            }
        }
    }
}

@Composable
private fun TeamChoice(
    label: String,
    selected: String,
    options: List<Pair<String, String>>,
    showEngineLogos: Boolean = false,
    onPick: (String) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    val p = NaroTheme.colors
    Row(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(p.soft)
            .clickable { expanded = !expanded }
            .heightIn(min = 44.dp)
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, Modifier.weight(1f), fontSize = 14.sp)
        if (showEngineLogos && selected in chatEngines) {
            EngineLogo(selected)
            Spacer(Modifier.width(6.dp))
        }
        Text(
            (options.find { it.first == selected }?.second ?: selected) +
                if (expanded) "  ⌃" else "  ⌄",
            color = p.muted,
            fontSize = 14.sp,
        )
    }
    if (expanded)
        options.forEach { (id, name) ->
            Row(
                Modifier.fillMaxWidth()
                    .clickable {
                        expanded = false
                        onPick(id)
                    }
                    .padding(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (showEngineLogos && id in chatEngines) {
                    EngineLogo(id)
                    Spacer(Modifier.width(6.dp))
                }
                Text(name, Modifier.weight(1f), fontSize = 14.sp)
                if (selected == id) Text("✓", color = p.accent)
            }
        }
}

@Composable
private fun TeamActivity(
    api: NaroApi,
    provider: String,
    sessionId: String,
    runId: String,
    directory: String,
    onDismiss: () -> Unit,
) {
    var records by remember { mutableStateOf(emptyList<JSONObject>()) }
    var loaded by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var refresh by remember { mutableIntStateOf(0) }
    var pending by remember { mutableStateOf<TeamRequest?>(null) }
    val operations = remember { mutableMapOf<String, String>() }
    val jobs = rememberCoroutineScope()
    var file by remember { mutableStateOf<String?>(null) }
    val app = LocalContext.current.applicationContext
    val state =
        remember(api, provider, sessionId, runId) {
            ChatState(api, app, ConversationTarget(provider, sessionId, directory, liveId = runId))
        }
    var selectedImage by remember { mutableStateOf<ChatImage?>(null) }
    val foreground = LocalAppActive.current
    LaunchedEffect(refresh, foreground) {
        if (!foreground) return@LaunchedEffect
        while (isActive) {
            try {
                records = teamRecords(api, provider, sessionId, runId)
                loaded = true
            } catch (e: Exception) {
                error = chatFailure(e)
                if (e is NaroHttpError && e.status in listOf(401, 403)) {
                    records = emptyList()
                    pending = null
                    break
                }
            }
            delay(2000)
        }
    }
    fun action(record: String, name: String, fields: JSONObject = JSONObject()) {
        if (busy) return
        busy = true
        val mapped =
            when (name) {
                "stop" -> "stop_run"
                "stop_helper" -> "stop_worker"
                "answer" -> "answer_question"
                else -> name
            }
        val payload = JSONObject().put("action", mapped).put("run_id", record)
        if (fields.has("helper_id")) payload.put("dispatch_id", fields.opt("helper_id"))
        if (fields.has("approval_id")) payload.put("approval_id", fields.opt("approval_id"))
        if (fields.has("allow")) payload.put("allow", fields.opt("allow"))
        if (fields.has("option_id")) payload.put("option_id", fields.opt("option_id"))
        if (fields.has("question_id")) payload.put("question_id", fields.opt("question_id"))
        if (fields.has("answers")) payload.put("answers", fields.opt("answers"))
        jobs.launch {
            try {
                api.post("/api/orchestration/actions", payload)
                pending = null
                error = ""
                refresh++
            } catch (e: Exception) {
                error = chatFailure(e)
                if (e is NaroHttpError && e.status in listOf(401, 403)) {
                    records = emptyList()
                    pending = null
                }
            } finally {
                busy = false
            }
        }
    }
    file?.let { path ->
        androidx.activity.compose.BackHandler { file = null }
        ToolScreen("file:$path", api, state.toTarget()) { file = null }
        return
    }
    selectedImage?.let { image -> ChatGallery(state, listOf(image), 0) { selectedImage = null } }
    Column(Modifier.fillMaxWidth().fillMaxHeight(.85f).padding(horizontal = 16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                tr("智能团队动态", "Smart Team Activity", "スマートチームの状況"),
                Modifier.weight(1f),
                fontWeight = FontWeight.SemiBold,
            )
            ChatGlyph("close", tr("关闭"), onClick = onDismiss)
        }
        Column(
            Modifier.fillMaxSize().verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (!loaded && error.isBlank()) CircularProgressIndicator(Modifier.size(22.dp))
            if (loaded && records.isEmpty() && error.isBlank())
                Text(
                    tr("暂无帮手活动", "No helper activity yet", "メンバーの活動はまだありません"),
                    color = NaroTheme.colors.muted,
                )
            if (error.isNotBlank()) Text(tr(error), color = NaroTheme.colors.danger)
            records.forEach { record ->
                val id = record.s("id")
                val helpers = record.rows("helpers")
                if (
                    helpers.any { it.s("status") !in listOf("completed", "failed", "stopped") } &&
                        record.s("status") !in listOf("stopped", "stopping")
                ) {
                    TextButton(onClick = { action(id, "stop") }, enabled = !busy) {
                        Text(tr("全部停止", "Stop all", "すべて停止"), color = NaroTheme.colors.danger)
                    }
                }
                helpers.forEach { helper ->
                    key(id, helper.s("id")) {
                        TeamResult(
                            state,
                            { selectedImage = it },
                            { file = it },
                            helper,
                            busy,
                            onStop = {
                                action(id, "stop_helper", chatJson("helper_id" to helper.s("id")))
                            },
                            onRequest = { type, request ->
                                pending = TeamRequest(id, helper.s("id"), type, request.s("id"))
                            },
                        )
                    }
                }
                if (record.s("error").isNotBlank())
                    Text(record.s("error"), color = NaroTheme.colors.danger)
            }
        }
    }
    pending?.let { selected ->
        val request =
            records
                .find { it.s("id") == selected.record }
                ?.rows("helpers")
                ?.find { it.s("id") == selected.helper }
                ?.optJSONObject(selected.type)
        if (request == null || request.s("id") != selected.id) {
            LaunchedEffect(selected) { pending = null }
        } else
            key(selected) {
                TeamRequestDialog(
                    request,
                    selected.type,
                    error,
                    busy,
                    onDismiss = { pending = null },
                ) { fields ->
                    fields.put("helper_id", selected.helper).put(selected.type + "_id", selected.id)
                    action(
                        selected.record,
                        if (selected.type == "approval") "approve" else "answer",
                        fields,
                    )
                }
            }
    }
}

private data class TeamRequest(
    val record: String,
    val helper: String,
    val type: String,
    val id: String,
)

@Composable
private fun TeamResult(
    state: ChatState,
    onImage: (ChatImage) -> Unit,
    onFile: (String) -> Unit,
    helper: JSONObject,
    busy: Boolean,
    onStop: () -> Unit,
    onRequest: (String, JSONObject) -> Unit,
) {
    val p = NaroTheme.colors
    val profile = helper.optJSONObject("profile")
    val engine = profile.s("provider")
    val name = profile.s("name")
    val status = helper.s("status")
    val label =
        when (status) {
            "completed" -> tr("已完成")
            "starting" -> tr("启动中", "Starting", "起動中")
            "running" -> tr("工作中", "Working", "作業中")
            "failed" -> tr("执行失败", "Failed", "失敗")
            "waiting_approval" -> tr("等待审批")
            "waiting_question" -> tr("等待回答")
            "stopped" -> tr("已停止")
            "stopping" -> tr("停止中")
            "queued_until_parent_idle" -> tr("准备中", "Queued", "準備中")
            "collecting_evidence" -> tr("整理结果", "Finishing", "整理中")
            else -> tr(status)
        }
    Column(
        Modifier.fillMaxWidth().padding(vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            EngineLogo(engine, contentDescription = chatEngine(engine).takeIf { name.isNotBlank() })
            Text(
                name.ifEmpty { chatEngine(engine) },
                fontWeight = FontWeight.SemiBold,
            )
            Text(
                helper.s("reported_model").ifEmpty { profile.s("model") },
                Modifier.weight(1f),
                fontSize = 12.sp,
                color = p.muted,
            )
            Text(label, fontSize = 13.sp, color = if (status == "failed") p.danger else p.accent)
        }
        listOf("goal", "error").forEach { key ->
            helper
                .s(key)
                .takeIf { it.isNotBlank() }
                ?.let { text ->
                    SelectionContainer {
                        Text(
                            text,
                            color = if (key == "error") p.danger else p.ink,
                            fontSize = 14.sp,
                        )
                    }
                }
        }
        if (helper.s("output").isNotBlank()) {
            val publicReply =
                chatJson(
                    "role" to "assistant",
                    "provider" to profile.s("provider"),
                    "model" to helper.s("reported_model"),
                    "work" to helper.optJSONObject("work"),
                    "rendered" to helper.optJSONObject("rendered"),
                )
            ChatMessage(
                state,
                ChatTurn("assistant", helper.s("output"), publicReply),
                "",
                onImage,
                onFile,
                {},
                {},
            )
        }
        val changes = helper.rows("attempts").lastOrNull().rows("changes")
        changes.forEach { diff ->
            var expanded by remember { mutableStateOf(false) }
            TextButton({ expanded = !expanded }) { Text(diff.s("path")) }
            if (expanded)
                listOf("before" to tr("修改前", "Before", "変更前"), "after" to tr("修改后", "After", "変更後"))
                    .forEach { (key, label) ->
                        if (!diff.isNull(key)) {
                            Text(label, fontWeight = FontWeight.SemiBold)
                            SelectionContainer {
                                Text(
                                    diff.s(key),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 12.sp,
                                )
                            }
                        }
                    }
        }
        listOf(
                "approval" to tr("处理审批请求", "Review approval", "承認を確認"),
                "question" to tr("回答成员提问", "Answer question", "質問に回答"),
            )
            .forEach { (key, label) ->
                helper
                    .optJSONObject(key)
                    ?.takeIf { it.s("id").isNotBlank() }
                    ?.let { request ->
                        Button(onClick = { onRequest(key, request) }, enabled = !busy) {
                            Text(label)
                        }
                    }
            }
        if (status !in listOf("completed", "failed", "stopped", "stopping"))
            TextButton(onClick = onStop, enabled = !busy) {
                Text(tr("停止此成员", "Stop member", "メンバーを停止"), color = p.danger)
            }
        HorizontalDivider()
    }
}

@Composable
private fun TeamRequestDialog(
    request: JSONObject,
    type: String,
    error: String,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSubmit: (JSONObject) -> Unit,
) {
    val answers = remember { mutableStateMapOf<String, List<String>>() }
    val custom = remember { mutableStateMapOf<String, String>() }
    val questions = request.rows("questions")
    fun values(q: JSONObject): List<String> =
        answers[q.s("id")].orEmpty() +
            listOfNotNull(custom[q.s("id")]?.trim()?.takeIf(String::isNotEmpty))
    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(request.s("title").ifEmpty { tr(if (type == "approval") "审批请求" else "回答问题") })
        },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                if (request.s("details").isNotEmpty())
                    SelectionContainer {
                        Text(
                            request.s("details"),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 13.sp,
                        )
                    }
                if (type == "approval") {
                    val options = request.rows("options")
                    if (options.isEmpty())
                        listOf(true to tr("允许"), false to tr("拒绝")).forEach { (allow, label) ->
                            TextButton(
                                onClick = { onSubmit(chatJson("allow" to allow)) },
                                enabled = !busy,
                            ) {
                                Text(label)
                            }
                        }
                    else
                        options.forEach { option ->
                            TextButton(
                                onClick = { onSubmit(chatJson("option_id" to option.s("id"))) },
                                enabled = !busy,
                            ) {
                                Text(option.s("label"))
                            }
                        }
                } else
                    questions.forEach { q ->
                        val id = q.s("id")
                        Text(
                            q.s("text").ifEmpty { q.s("header") },
                            fontWeight = FontWeight.SemiBold,
                        )
                        q.rows("options").forEach { option ->
                            val label = option.s("label")
                            val selected = answers[id].orEmpty()
                            TextButton(
                                onClick = {
                                    if (!q.optBoolean("multiple")) custom.remove(id)
                                    answers[id] =
                                        if (!q.optBoolean("multiple")) listOf(label)
                                        else if (label in selected) selected - label
                                        else selected + label
                                }
                            ) {
                                Text((if (label in selected) "✓ " else "") + label)
                            }
                        }
                        if (q.optBoolean("allow_custom"))
                            OutlinedTextField(
                                custom[id].orEmpty(),
                                {
                                    custom[id] = it
                                    if (!q.optBoolean("multiple") && it.isNotBlank())
                                        answers.remove(id)
                                },
                                label = { Text(tr("自定义答案")) },
                                colors = NaroTheme.outlinedTextFieldColors(),
                            )
                    }
                if (error.isNotBlank()) Text(error, color = NaroTheme.colors.danger)
            }
        },
        confirmButton = {
            if (type == "question")
                TextButton(
                    onClick = {
                        val result = JSONObject()
                        questions.forEach { result.put(it.s("id"), JSONArray(values(it))) }
                        onSubmit(chatJson("answers" to result))
                    },
                    enabled =
                        !busy && questions.isNotEmpty() && questions.all { values(it).isNotEmpty() },
                ) {
                    Text(tr("提交"))
                }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("关闭")) } },
    )
}
