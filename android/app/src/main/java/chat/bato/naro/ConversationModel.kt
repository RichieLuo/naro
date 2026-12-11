package chat.bato.naro

import android.content.Context
import android.net.Uri
import android.util.AtomicFile
import androidx.compose.runtime.*
import java.io.File
import java.security.MessageDigest
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.firstOrNull
import kotlinx.coroutines.flow.timeout
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.isActive
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

internal fun JSONObject?.s(key: String): String =
    if (this == null || isNull(key)) "" else optString(key)

internal fun JSONObject?.rows(key: String): List<JSONObject> {
    val a = this?.optJSONArray(key) ?: return emptyList()
    return (0 until a.length()).mapNotNull(a::optJSONObject)
}

internal fun JSONObject?.strings(key: String): List<String> {
    val a = this?.optJSONArray(key) ?: return emptyList()
    return (0 until a.length()).mapNotNull { a.opt(it) as? String }
}

internal fun chatJson(vararg pairs: Pair<String, Any?>) =
    JSONObject().apply { pairs.forEach { (k, v) -> put(k, v ?: JSONObject.NULL) } }

internal fun segmentChat(value: String): String = Uri.encode(value)

internal val chatEngines = listOf("codex", "claude", "antigravity", "grok", "deepseek")

internal fun supportsSteering(provider: String): Boolean =
    provider == "codex" || provider == "claude" || provider == "antigravity"

internal fun chatEngine(id: String) =
    when (id) {
        "codex" -> "Codex"
        "claude" -> "Claude Code"
        "antigravity" -> "Antigravity"
        "grok" -> "Grok Build"
        "deepseek" -> "DeepSeek Harness"
        else -> id
    }

internal fun chatFolder(path: String) =
    path.trimEnd('/', '\\').substringAfterLast('/').substringAfterLast('\\').ifBlank { path }

internal fun chatFailure(error: Exception): String {
    if (error is CancellationException) throw error
    return error.localizedMessage ?: "无法连接电脑"
}

internal data class ChatImage(
    val name: String, val url: String = "", val data: ByteArray? = null, val fileExtension: String? = null,
)

internal const val maxConversationReferences = 5
internal const val unavailableConversationReference = "引用的会话已删除或不可用。"

internal data class ChatReference(
    val id: String,
    val title: String,
    val deviceId: String = "",
    val deviceName: String = "",
    val conversationId: String = "",
) {
    fun json() = chatJson("id" to id, "title" to title).apply {
        if (deviceId.isNotEmpty()) put("device_id", deviceId)
        if (deviceName.isNotEmpty()) put("device_name", deviceName)
        if (conversationId.isNotEmpty()) put("conversation_id", conversationId)
    }

    companion object {
        fun from(item: JSONObject): ChatReference? {
            val id = item.s("id").takeIf { it.isNotBlank() } ?: return null
            return ChatReference(id, item.s("title"), item.s("device_id"), item.s("device_name"), item.s("conversation_id"))
        }
    }
}

internal fun JSONObject?.chatReferences(): List<ChatReference> =
    rows("conversation_references").mapNotNull { ChatReference.from(it) }

internal data class ChatDraft(
    val text: String,
    val images: List<ChatImage>,
    val withdrawn: Boolean = false,
    val references: List<ChatReference> = emptyList(),
)

internal data class ChatOutgoing(
    val id: String,
    val draft: ChatDraft,
    val engine: String,
    val options: JSONObject,
    val setup: JSONObject,
    val runId: String = "",
    val previousFollowUps: Set<String> = emptySet(),
    val acknowledged: Boolean = false,
    val unconfirmed: Boolean = false,
    val error: String? = null,
)

internal data class ChatTurn(
    val role: String,
    val text: String,
    val entry: JSONObject,
    val images: List<ChatImage> = emptyList(),
    val outgoing: ChatOutgoing? = null,
    val turnModel: ChatTurnModel? = null,
)

internal class ChatTurnModel(val provider: String, model: String, fallback: String = "") {
    val model = concreteModel(model).ifBlank { concreteModel(fallback) }

    fun changeFrom(previous: ChatTurnModel?, catalogs: Map<String, JSONObject>): ChatModelChange? {
        if (previous == null) return null
        if (model.isBlank() || previous.model.isBlank() || model == previous.model) return null
        return ChatModelChange("模型已从 {from} 切换为 {to}", previous.label(catalogs), label(catalogs))
    }

    private fun label(catalogs: Map<String, JSONObject>): String {
        return catalogs[provider].rows("models").firstOrNull { it.s("id") == model }
            .s("label").ifBlank { model }
    }
}

private fun concreteModel(value: String) = value.trim().takeUnless {
    it.equals("default", ignoreCase = true)
}.orEmpty()

internal data class ChatModelChange(val pattern: String, val from: String, val to: String)

internal data class NewSessionModel(val model: String, val effort: String? = null)

internal data class NewSessionDefaults(
    val engine: String? = null,
    val configs: Map<String, NewSessionModel> = emptyMap(),
) {
    companion object {
        private fun key(api: NaroApi) = "default-session-model:${api.address}"

        fun load(context: Context, api: NaroApi): NewSessionDefaults {
            val store = context.getSharedPreferences("naro.settings", Context.MODE_PRIVATE)
            val data = store.getString(key(api), null) ?: return NewSessionDefaults()
            val saved = runCatching { JSONObject(data) }.getOrNull() ?: return NewSessionDefaults()
            val configs = saved.optJSONObject("configs")
            if (configs != null) {
                return NewSessionDefaults(
                    saved.s("engine").takeIf { it in chatEngines },
                    chatEngines.mapNotNull { provider ->
                        val item = configs.optJSONObject(provider)
                        val model = concreteModel(item.s("model"))
                        if (model.isEmpty()) null else provider to NewSessionModel(model, item.s("effort").ifBlank { null })
                    }.toMap(),
                )
            }
            val provider = saved.s("provider")
            val model = concreteModel(saved.s("model"))
            return if (provider in chatEngines && model.isNotEmpty()) {
                NewSessionDefaults(provider, mapOf(provider to NewSessionModel(model)))
            } else NewSessionDefaults()
        }

        fun save(context: Context, api: NaroApi, value: NewSessionDefaults) {
            val configs = JSONObject()
            value.configs.forEach { (provider, item) ->
                configs.put(provider, chatJson("model" to item.model, "effort" to item.effort))
            }
            context.getSharedPreferences("naro.settings", Context.MODE_PRIVATE)
                .edit().putString(key(api), chatJson("engine" to value.engine, "configs" to configs).toString()).apply()
        }
    }
}

internal fun JSONObject?.availableChatModels() =
    rows("models").filter { it.s("id").isNotBlank() && !it.s("id").equals("default", true) }

internal suspend fun NaroApi.chatModelCatalog(provider: String, refresh: Boolean = false): JSONObject {
    val catalog = get("/api/models/$provider?settings=true" + if (refresh) "&refresh=true" else "")
    if (provider == "grok") {
        val order = listOf("none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra", "ultracode")
        for (model in catalog.rows("models")) {
            val efforts = model.rows("reasoning_efforts")
            if (efforts.size < 2) continue
            model.put("reasoning_efforts", JSONArray(efforts.sortedBy { choice ->
                order.indexOf(choice.s("id")).takeIf { it >= 0 } ?: order.size
            }))
        }
    }
    return catalog
}

private val welcomeGreetings = listOf(
    "想让什么跑起来？",
    "来，把点子做成第一版。",
    "卡住了？一起看看。",
    "给我一句话，我们开工。",
    "有个大胆的想法？说来听听。",
    "这次想从哪儿落笔？",
    "最棘手的是哪一块？",
    "遇到报错了？从第一行看起。",
    "哪段代码值得再读一遍？",
    "换个写法试试？",
    "有张草图？一起做成原型。",
    "哪一步慢了？一起找原因。",
    "哪件重复的事可以自动做？",
    "先试个最小的办法。",
    "把需求摊开，我们理一理。",
    "要不要先写个测试？",
    "从你最想改的那处开始。",
    "想给项目添点什么？",
    "有个猜想？来验证一下。",
    "把没做完的接着做吧。",
)

internal class ChatState(
    val api: NaroApi, val context: Context, target: ConversationTarget?, val teams: SmartTeamStore = SmartTeamStore(api),
    val teamMember: Boolean = false,
) {
    private val prefs = context.getSharedPreferences("naro-chat", Context.MODE_PRIVATE)
    var welcomeGreeting = welcomeGreetings.first()
        private set
    private val sessionDefaults = if (target?.id.isNullOrEmpty() && target?.liveId.isNullOrEmpty()) {
        NewSessionDefaults.load(context, api)
    } else NewSessionDefaults()
    val scope = api.cacheScope
    val localId = UUID.randomUUID().toString()
    var localCreatedAt by mutableLongStateOf(0L)
        private set
    var baseProvider by mutableStateOf(sessionDefaults.engine ?: target?.provider ?: "codex")
    private val openingProvider = sessionDefaults.engine ?: target?.activeProvider.orEmpty()
    var provider by mutableStateOf(openingProvider.ifBlank { baseProvider })
    private var chosenProvider = false
    var previewModelChange by mutableStateOf(false)
        private set
    var id by mutableStateOf(target?.id.orEmpty())
    var run by mutableStateOf(target?.liveId.orEmpty())
    var title by mutableStateOf(target?.title.orEmpty())
    var cwd by mutableStateOf(target?.directory ?: prefs.getString("$scope.cwd", "").orEmpty())
    var project by
        mutableStateOf(target?.projectId ?: prefs.getString("$scope.project", "").orEmpty())
    var draft by mutableStateOf("")
    var images = mutableStateListOf<ChatImage>()
    val references = mutableStateListOf<ChatReference>()
    var withdrawn by mutableStateOf(false)
    private var unboundDraft: ChatDraft? = null
    val parked = mutableStateListOf<ChatDraft>()
    val outgoing = mutableStateListOf<ChatOutgoing>()
    var setupDirectories by mutableStateOf(emptyList<String>())
    var setupFiles by mutableStateOf(emptyList<String>())
    var setupAgent by mutableStateOf("")
    var worktree by mutableStateOf("")
    var selectedTeamId by mutableStateOf<String?>(null)
        private set
    private val teamTabKey get() = id.ifEmpty { localId }
    var showTeamOrg: Boolean
        get() = teams.orgTabs[teamTabKey] == true
        set(value) { teams.orgTabs[teamTabKey] = value }
    private var memberDefaults by mutableStateOf<ModelSelection?>(null)
    val hasMemberOverrides get() = memberDefaults?.let {
        model != it.model || pendingEfforts[provider to model].orEmpty() != it.effort ||
            permission != it.permission || fast != it.fast
    } == true

    fun resetMemberOptions() {
        val defaults = memberDefaults ?: return
        model = defaults.model
        pendingEfforts[provider to model] = defaults.effort
        permission = defaults.permission
        fast = defaults.fast
    }
    val effectiveTeamId: String?
        get() = if (teamMember || teams.denied) null else selectedTeamId ?: teams.teamId(baseProvider, id, run)
    private var teamDraftDefaults: ModelSelection? = null
    private data class ModelSelection(
        val provider: String, val model: String, val effort: String, val permission: String, val fast: Boolean?,
    )

    fun chooseTeam(preset: TeamPreset?) {
        if (selectedTeamId == preset?.id) return
        val selection = if (preset == null) teamDraftDefaults else {
            val master = preset.master ?: return
            if (teamDraftDefaults == null)
                teamDraftDefaults = ModelSelection(provider, model, effort, permission, fast)
            ModelSelection(master.provider, master.model, master.effort, master.permission, master.fast)
        }
        selectedTeamId = preset?.id
        if (preset == null) teamDraftDefaults = null
        if (selection != null) {
            if (selection.provider != provider) applyProvider(selection.provider)
            model = selection.model
            pendingEfforts[provider to model] = selection.effort
            permission = selection.permission
            permissionReady = preset != null
            fast = selection.fast
            needsModelReselect = ""
        }
    }

    fun prepareTeamMember(dispatch: TeamDispatch) {
        if (memberDefaults == null) {
            memberDefaults = ModelSelection(provider, dispatch.model, dispatch.effort, dispatch.permission, null)
            resetMemberOptions()
        }
        if (id.isBlank() && dispatch.sessionId.isNotBlank()) id = dispatch.sessionId
        if (dispatch.live && dispatch.workerRunId.isNotBlank() && dispatch.workerRunId !in retiredRuns &&
            run != dispatch.workerRunId) {
            run = dispatch.workerRunId
            historyBaseline = null
        }
    }

    fun teamMemberOptions() = chatJson(
        "model" to selectedModel.ifBlank { null },
        "reasoning_effort" to effort.ifBlank { null },
        "permission_mode" to permission.ifBlank { null },
        "fast_mode" to fast,
    )

    var session by mutableStateOf<JSONObject?>(null)
    var history by mutableStateOf<JSONObject?>(null)
    private val unsentFollowUps = linkedMapOf<Pair<String, String>, JSONObject>()
    val questionChoices = mutableStateMapOf<String, List<String>>()
    val questionCustom = mutableStateMapOf<String, String>()
    var submittedQuestion by mutableStateOf("")
    val question: JSONObject?
        get() =
            activeSnapshot?.optJSONObject("question")?.takeUnless {
                run != activeSnapshot.s("id") || it.s("id") == submittedQuestion
            }

    private var activeSnapshot by mutableStateOf<JSONObject?>(null)
    var snapshot: JSONObject?
        get() = activeSnapshot
        set(value) {
            val previous = activeSnapshot
            if (
                previous.s("id") != value.s("id") ||
                    previous?.optJSONObject("question").s("id") !=
                        value?.optJSONObject("question").s("id")
            ) {
                questionChoices.clear()
                questionCustom.clear()
                submittedQuestion = ""
            }
            if (previous.s("id") != value.s("id")) rememberUnsent(previous)
            activeSnapshot = value
        }

    private fun rememberUnsent(value: JSONObject?) {
        val runId = value.s("id")
        for (entry in value.rows("follow_ups")) {
            if (entry.s("delivery") == "unsent" && entry.s("id").isNotEmpty())
                unsentFollowUps[runId to entry.s("id")] = entry
        }
    }

    val catalogs = mutableStateMapOf<String, JSONObject>()
    val catalog get() = catalogs[provider]
    var permission by mutableStateOf("")
    var permissionReady by mutableStateOf(false)
    var model by mutableStateOf(sessionDefaults.configs[provider]?.model.orEmpty())
    var needsModelReselect by mutableStateOf("")
        private set
    private val pendingEfforts = mutableStateMapOf<Pair<String, String>, String>().apply {
        sessionDefaults.configs[provider]?.effort?.let { put(provider to model, it) }
    }
    var fast by mutableStateOf<Boolean?>(null)
    var collaboration by mutableStateOf("")
    var sending by mutableStateOf(false)
    var acting by mutableStateOf(false)
    var loading by mutableStateOf(false)
    var notice by mutableStateOf("")
    var readError by mutableStateOf("")
    var historyRevision by mutableIntStateOf(0)
    var finishedCount by mutableIntStateOf(0)
    private val retiredRuns = mutableSetOf<String>()
    private var historyBaseline: Int? = null
    private val historyReads = Mutex()
    val fresh
        get() =
            id.isEmpty() && run.isEmpty() && snapshot == null &&
                !sending && outgoing.none { it.unconfirmed }

    val models get() = catalog.availableChatModels()

    val selectedModel: String
        get() {
            if (needsModelReselect.isNotEmpty()) return ""
            if (model.isNotEmpty()) return model
            val liveEngine = snapshot.s("provider").ifBlank { snapshot.s("active_provider") }
            val recordedEngine =
                session.s("last_provider").ifBlank {
                    session.s("active_provider").ifBlank { openingProvider.ifBlank { baseProvider } }
                }
            val activeEngine =
                if (run.isNotBlank()) liveEngine.ifBlank { recordedEngine } else recordedEngine
            val choices =
                if (provider == activeEngine && !fresh)
                    listOf(
                        snapshot.s("model").takeIf { provider == liveEngine },
                        history.s("model").takeIf { provider == recordedEngine },
                        session.s("last_model").ifBlank { session.s("model") }.takeIf { provider == recordedEngine },
                    )
                else listOf(catalog.s("default_model"))
            return choices.firstOrNull { !it.isNullOrBlank() && !it.equals("default", true) }.orEmpty()
        }

    val choice
        get() = models.firstOrNull { it.s("id") == selectedModel }

    val supportsFast
        get() = choice?.optBoolean("fast_mode") == true

    val effectiveFast
        get() = fast ?: (choice?.optBoolean("default_fast_mode") == true)

    private fun effortStoreKey(): String? = when {
        id.isNotEmpty() -> "$scope.effort.session.$baseProvider.${segmentChat(id)}"
        run.isNotEmpty() -> "$scope.effort.run.${segmentChat(run)}"
        else -> null
    }

    private fun readEfforts(key: String?) =
        key?.let { prefs.getString(it, null) }?.let(::JSONObject) ?: JSONObject()

    private fun writeEffort(engine: String, modelID: String, value: String) {
        val key = effortStoreKey() ?: return
        if (modelID.isBlank() || value.isBlank()) return
        val values = readEfforts(key).put("$engine/$modelID", value)
        prefs.edit().putString(key, values.toString()).apply()
    }

    private fun moveEfforts(previous: String?) {
        val key = effortStoreKey() ?: return
        if (previous == null || key == previous || !prefs.contains(previous)) return
        val destination = readEfforts(key)
        val source = readEfforts(previous)
        source.keys().forEach { destination.put(it, source.get(it)) }
        prefs.edit().putString(key, destination.toString()).remove(previous).apply()
    }

    val effort: String
        get() {
            val selected = selectedModel
            if (selected.isBlank()) return ""
            val recordedEngine =
                session.s("last_provider").ifBlank {
                    session.s("active_provider").ifBlank { openingProvider.ifBlank { baseProvider } }
                }
            val recorded = history.s("reasoning_effort").takeIf {
                provider == "codex" && provider == recordedEngine && history.s("model") == selected
            }
            val candidate = pendingEfforts[provider to selected]
                ?: readEfforts(effortStoreKey()).s("$provider/$selected").ifBlank { recorded.orEmpty() }
            val row = choice ?: return candidate
            return candidate.takeIf { value -> row.rows("reasoning_efforts").any { it.s("id") == value } }.orEmpty()
        }

    fun chooseEffort(value: String) {
        pendingEfforts[provider to selectedModel] = value
        if (!teamMember) writeEffort(provider, selectedModel, value)
        saveModel(saveEffort = true)
    }

    val effectiveEffort
        get() = effort.ifBlank { choice.s("default_reasoning_effort") }

    val needsWorkingDirectory get() = cwd.isBlank() && id.isEmpty() && run.isEmpty()
    val hasDraft get() = draft.isNotBlank() || images.isNotEmpty() || references.isNotEmpty()
    val canSubmitDraft get() = hasDraft && !sending && !acting
    val canSend get() = canSubmitDraft && !needsWorkingDirectory

    fun assignWelcomeGreeting() {
        val next = prefs.getInt("next-welcome-greeting", 0)
        val index = next.takeIf { it in welcomeGreetings.indices } ?: 0
        welcomeGreeting = welcomeGreetings[index]
        prefs.edit().putInt("next-welcome-greeting", (index + 1) % welcomeGreetings.size).apply()
    }

    fun toTarget() =
        ConversationTarget(
            baseProvider,
            id,
            cwd,
            title,
            run,
            projectId = project,
            activeProvider = provider,
            selectedModel = selectedModel,
            localId = if (localCreatedAt > 0 && id.isEmpty()) localId else "",
        )

    fun destination(path: String, projectId: String) {
        if (path != cwd) {
            setupDirectories = emptyList()
            setupFiles = emptyList()
            worktree = ""
            setupAgent = ""
        }
        cwd = path
        project = projectId
        prefs.edit().putString("$scope.cwd", path).putString("$scope.project", projectId).apply()
    }

    fun chooseProvider(value: String) {
        if (value == provider) return
        chosenProvider = true
        previewModelChange = true
        applyProvider(value)
    }

    fun chooseModel(value: String) {
        val changed = value != selectedModel
        val previousEffort = if (changed) effectiveEffort else ""
        model = value
        needsModelReselect = ""
        if (changed) {
            previewModelChange = true
            fast = null
        }
        if (previousEffort.isNotBlank() && choice.rows("reasoning_efforts").any { it.s("id") == previousEffort }) {
            chooseEffort(previousEffort)
        } else {
            saveModel()
        }
    }

    private fun followActiveProvider(value: String) {
        if (!chosenProvider && value in chatEngines && value != provider) applyProvider(value)
    }

    private fun applyProvider(value: String) {
        provider = value
        if (fresh) baseProvider = value
        permissionReady = false
        permission = ""
        val configured = if (fresh) NewSessionDefaults.load(context, api).configs[value] else null
        model = configured?.model.orEmpty()
        configured?.effort?.let { pendingEfforts.putIfAbsent(value to model, it) }
        needsModelReselect = ""
        fast = null
        collaboration = ""
    }

    suspend fun loadCatalog(restore: Boolean) {
        val key = provider
        try {
            val value = api.chatModelCatalog(key, refresh = true)
            catalogs[key] = value
            if (provider != key) return
            if (fresh && effectiveTeamId == null && model.isNotEmpty() && NewSessionDefaults.load(context, api).configs[key]?.model == model) {
                needsModelReselect = model.takeUnless { id -> models.any { it.s("id") == id } }.orEmpty()
            }
            if (restore && effectiveTeamId == null && !teamMember && model.isBlank() && (fresh || chosenProvider)) {
                val saved = prefs.getString("$scope.$key.model", null)
                if (models.any { it.s("id") == saved }) {
                    model = saved.orEmpty()
                    if (fresh) {
                        prefs.getString("$scope.$key.effort", null)?.takeIf { it.isNotBlank() }?.let {
                            pendingEfforts.putIfAbsent(key to model, it)
                        }
                    }
                    fast =
                        if (prefs.contains("$scope.$key.fast"))
                            prefs.getBoolean("$scope.$key.fast", false)
                        else null
                }
            }
        } catch (e: Exception) {
            notice = chatFailure(e)
        }
    }

    fun saveModel(saveEffort: Boolean = false) {
        if (effectiveTeamId != null || teamMember) return
        val selected = selectedModel
        val modelKey = "$scope.$provider.model"
        val changedModel = prefs.getString(modelKey, null) != selected
        prefs
            .edit()
            .apply {
                putString(modelKey, selected)
                if (saveEffort || changedModel) putString("$scope.$provider.effort", effort)
                if (fast == null) remove("$scope.$provider.fast")
                else putBoolean("$scope.$provider.fast", fast == true)
            }
            .apply()
    }

    fun permissionKey(): Pair<String, String>? {
        return when {
            id.isNotBlank() -> "conversation_id" to id
            run.isNotBlank() -> "run_id" to run
            else -> null
        }
    }

    suspend fun loadPermission() {
        if (selectedTeamId != null || teamMember) return
        val key = provider
        val location = permissionKey()
        permissionReady = false
        try {
            val result =
                api.get(
                    "/api/permissions/$key" +
                        (location?.let { "?${it.first}=${segmentChat(it.second)}" } ?: "")
                )
            if (key == provider && location == permissionKey() && selectedTeamId == null) {
                permission = result.s("value")
                permissionReady = true
            }
        } catch (e: Exception) {
            notice = chatFailure(e)
        }
    }

    suspend fun choosePermission(value: String) = action {
        if (selectedTeamId != null || teamMember) {
            permission = value
            permissionReady = true
            return@action
        }
        val key = provider
        val where = permissionKey()
        val payload = chatJson("permission_mode" to value.ifBlank { null })
        where?.let { payload.put(it.first, it.second) }
        api.post("/api/permissions/$key", payload)
        if (provider == key && permissionKey() == where) {
            permission = value
            permissionReady = true
        }
    }

    private fun cacheFile(): File? {
        if (teamMember || id.isBlank()) return null
        val hash =
            MessageDigest.getInstance("SHA-256")
                .digest("$scope\n$baseProvider\n$id".toByteArray())
                .joinToString("") { "%02x".format(it) }
        return File(context.cacheDir, "naro-device/$scope/history/$hash.json")
    }

    suspend fun loadHistory(refresh: Boolean = false) {
        if (id.isBlank() || (!refresh && loading)) return
        // A terminal refresh must still read the disk-backed transcript if another read is in flight.
        historyReads.withLock { readHistory(refresh) }
    }

    private suspend fun readHistory(refresh: Boolean) {
        val forId = id
        val forProvider = baseProvider
        val file = cacheFile()
        loading = true
        try {
            if (history == null && file != null)
                history =
                    withContext(Dispatchers.IO) {
                        runCatching {
                                JSONObject(
                                    AtomicFile(file).openRead().bufferedReader().use {
                                        it.readText()
                                    }
                                )
                            }
                            .getOrNull()
                    }
            val rev = history.s("revision")
            val query =
                when {
                    refresh || hasExpiredSnapshot -> "?refresh=true"
                    rev.isNotBlank() -> "?since=${segmentChat(rev)}"
                    else -> ""
                }
            val result = api.get("/api/conversations/${segmentChat(forId)}$query")
            if (id != forId) return
            readError = ""
            val previousPermissionKey = permissionKey()
            session = result.optJSONObject("conversation") ?: result.optJSONObject("session")
            val owner = session.s("last_provider").ifBlank { session.s("provider") }
            val ownerId = session.s("id")
            if (owner in chatEngines && ownerId.isNotBlank()) {
                val previous = effortStoreKey()
                baseProvider = owner
                id = ownerId
                moveEfforts(previous)
            }
            session.s("title").takeIf { it.isNotBlank() }?.let { title = it }
            session.s("cwd").takeIf { it.isNotBlank() }?.let { cwd = it }
            val active = result.optJSONObject("active")
            val activeId = active.s("id")
            if (activeId.isNotBlank() && activeId !in retiredRuns && run.isBlank()) {
                run = activeId
                historyBaseline = null
            }
            if (run.isBlank() || run == activeId) {
                val engine = active.s("provider").ifBlank {
                    session.s("last_provider").ifBlank { baseProvider }
                }
                followActiveProvider(engine)
            }
            if (!teamMember && permissionKey() != previousPermissionKey) {
                permission = ""
                permissionReady = false
            }
            result.optJSONObject("transcript")?.let { report ->
                readError = report.s("warning")
                if (
                    report.rows("messages").isNotEmpty() ||
                        report.s("revision").isNotEmpty() ||
                        (active == null && readError.isEmpty())
                ) {
                    history = report
                    reconcileExpiredReply(report)
                    if (file != null && scope == api.cacheScope)
                        withContext(Dispatchers.IO) {
                            runCatching {
                                file.parentFile?.mkdirs()
                                val atomic = AtomicFile(file)
                                val out = atomic.startWrite()
                                try {
                                    out.write(report.toString().toByteArray())
                                    atomic.finishWrite(out)
                                } catch (e: Exception) {
                                    atomic.failWrite(out)
                                    throw e
                                }
                                val files =
                                    file.parentFile
                                        ?.listFiles()
                                        ?.sortedByDescending { it.lastModified() }
                                        .orEmpty()
                                var size = 0L
                                files.forEach {
                                    size += it.length()
                                    if (size > 48L * 1024 * 1024) it.delete()
                                }
                            }
                        }
                }
            }
        } catch (e: Exception) {
            if (teamMember) teams.handleFailure(e)
            readError = chatFailure(e)
            if (e is NaroHttpError && e.status in listOf(401, 404, 410)) {
                history = null
                if (file != null) withContext(Dispatchers.IO) { AtomicFile(file).delete() }
            }
        } finally {
            loading = false
        }
    }

    fun turns(): List<ChatTurn> {
        fun asTurn(entry: JSONObject, turnModel: ChatTurnModel? = null): ChatTurn {
            val user = entry.s("role") == "user"
            val refs =
                if (user) entry.rows("attachments")
                else entry.optJSONObject("rendered").rows("previews")
            return ChatTurn(
                if (user) "user" else "assistant",
                entry.s("text"),
                entry,
                refs.map { ChatImage(it.s("name"), it.s("url")) },
                turnModel = turnModel,
            )
        }
        val messages = history.rows("messages")
        val old = messages.mapIndexed { index, entry ->
            val user = entry.s("role") == "user"
            val pairedReply = !user && messages.getOrNull(index - 1).s("role") == "user"
            val reply = messages.getOrNull(index + 1).takeIf { user && it.s("role") == "assistant" }
            val identity = if (pairedReply) null else ChatTurnModel(
                reply.s("provider").ifBlank { entry.s("provider").ifBlank { baseProvider } },
                reply.s("model"),
                entry.s("model"),
            )
            asTurn(entry, identity)
        }
        val live = snapshot
        val result = mutableListOf<ChatTurn>()
        fun promptTurn(entry: JSONObject, runId: String, turnModel: ChatTurnModel? = null): ChatTurn {
            val images =
                entry.strings("images").mapIndexed { i, name ->
                    ChatImage(
                        name,
                        "/api/runs/${segmentChat(runId)}/images/${entry.optInt("image_start")+i}",
                    )
                }
            return ChatTurn("user", entry.s("prompt"), entry, images, turnModel = turnModel)
        }
        if (live == null) result += old
        else {
            val first = historyPrompt(live)
            val replies = live.rows("replies")
            val follows = live.rows("follow_ups").filter { it.s("delivery") == "sent" }
            val beginning = (historyBaseline ?: 0).coerceAtMost(old.size)
            val match =
                (beginning until old.size).lastOrNull {
                    old[it].role == "user" && old[it].text.trim() == first.trim()
                }
            val recorded =
                match != null &&
                    run.isBlank() && !hasExpiredSnapshot &&
                    replies.all { reply ->
                        reply.s("text").isNotBlank() &&
                            old.drop(match + 1).any {
                                it.role == "assistant" && it.text.trim() == reply.s("text").trim()
                            }
                    }
            if (recorded) result += old
            else {
                result += old.take(match ?: old.size)
                fun append(entry: JSONObject, after: String) {
                    val reply = replies.firstOrNull { it.s("after") == after }
                    val initial = after.isBlank()
                    val engine = if (initial) live.s("initial_provider").ifBlank {
                        live.s("active_provider").takeIf { follows.isEmpty() }.orEmpty()
                    } else entry.s("provider")
                    val model = if (initial) live.s("initial_model").ifBlank {
                        if (follows.isEmpty()) live.s("reported_model").ifBlank { live.s("model") } else ""
                    } else entry.s("model")
                    val failedStart = initial && live.s("status") == "failed" &&
                        reply == null && follows.isEmpty() && live.s("output").isEmpty() && live.s("draft").isEmpty()
                    val identity = if (failedStart) null else ChatTurnModel(
                        reply.s("provider").ifBlank { engine.ifBlank { live.s("provider").ifBlank { baseProvider } } },
                        reply.s("model"),
                        model,
                    )
                    result += promptTurn(entry, live.s("id"), identity)
                    if (reply != null) result += asTurn(reply)
                    else if (after.isBlank() && live.s("output").isNotBlank())
                        result += ChatTurn("assistant", live.s("output"), live)
                }
                append(live, "")
                follows.forEach { append(it, it.s("id")) }
            }
        }
        for ((key, entry) in unsentFollowUps) if (key.first != live.s("id"))
            result += promptTurn(entry, key.first)
        for (entry in live.rows("follow_ups")) {
            if (
                entry.s("delivery") == "unsent" ||
                    (entry.s("mode") == "steer" && entry.s("delivery") == "pending")
            )
                result += promptTurn(entry, live.s("id"))
        }
        outgoing.forEach {
            result += ChatTurn("user", it.draft.text, JSONObject(), it.draft.images, it)
        }
        return result
    }

    fun accept(value: JSONObject) {
        if (value.s("id") != run || run.isBlank()) return
        val previous = snapshot
        snapshot = value
        adoptFirstSession(value)
        followActiveProvider(value.s("provider").ifBlank { value.s("active_provider") })
        value.s("title").takeIf { it.isNotBlank() }?.let { title = it }
        val acknowledged =
            (value.rows("follow_ups").map { it.s("client_message_id") } +
                    value.s("client_message_id"))
                .toSet()
        outgoing.removeAll {
            it.id in acknowledged ||
                (it.runId == run &&
                    value.rows("follow_ups").any { follow -> matchesFollow(it, follow) })
        }
        if (value.s("status") in listOf("complete", "failed", "stopped")) {
            if (value.s("status") == "complete" && previous?.s("status") == "running")
                finishedCount++
            retiredRuns += run
            run = ""
            historyRevision++
        }
    }

    private fun delta(change: JSONObject) {
        val old = snapshot ?: return
        // Replace only the changed objects; Compose observers retain immutable prior snapshots.
        fun copy(obj: JSONObject) = JSONObject(obj, obj.keys().asSequence().toList().toTypedArray())
        val next = copy(old)
        next.put("activity", change.opt("activity"))
        val replies = old.rows("replies").toMutableList()
        val i = replies.indexOfFirst { it.s("after") == change.s("after") }
        val reply = if (i >= 0) copy(replies[i]) else chatJson("after" to change.opt("after"))
        reply.put("text", reply.s("text") + change.s("text"))
        if (i >= 0) replies[i] = reply else replies += reply
        next.put("replies", JSONArray(replies))
        snapshot = next
    }

    private fun historyPrompt(entry: JSONObject): String =
        entry.s("prompt").trim().ifEmpty {
            if (entry.strings("images").isNotEmpty()) "请查看所附图片。" else ""
        }

    private val hasExpiredSnapshot
        get() = snapshot.s("status") == "running" && snapshot.s("id") in retiredRuns

    private fun reconcileExpiredReply(report: JSONObject) {
        val live = snapshot ?: return
        if (!hasExpiredSnapshot || report.s("warning").isNotEmpty()) return
        val messages = report.rows("messages")
        val prompts = listOf(live) + live.rows("follow_ups").filter { it.s("delivery") == "sent" }
        // The last accepted prompt must have its own persisted reply. An earlier turn can
        // already be on disk while the host is still publishing the final one.
        var before = messages.size
        var lastPrompt = -1
        for (prompt in prompts.asReversed()) {
            val text = historyPrompt(prompt)
            val match = ((historyBaseline ?: 0) until before).lastOrNull { index ->
                messages[index].s("role") == "user" && messages[index].s("text").trim() == text
            } ?: return
            if (lastPrompt < 0) lastPrompt = match
            before = match
        }
        val hasReply = messages.drop(lastPrompt + 1).takeWhile { it.s("role") != "user" }.any {
            it.s("role") == "assistant" && (it.s("text").isNotBlank() || it.has("work"))
        }
        if (hasReply) snapshot = null
    }

    fun expireRun(runId: String, error: NaroHttpError) {
        if (run != runId) return
        retiredRuns += runId
        run = ""
        if (id.isNotBlank()) {
            if (notice == error.localizedMessage) notice = ""
            historyRevision++
        } else {
            unboundDraft?.let {
                if (draft.isEmpty() && images.isEmpty()) restoreDraft(it) else parked += it
            }
            notice = error.localizedMessage.orEmpty()
        }
        unboundDraft = null
    }

    @OptIn(FlowPreview::class)
    suspend fun watch(runId: String) {
        if (runId.isBlank()) return
        val path = "/api/runs/${segmentChat(runId)}"
        while (currentCoroutineContext().isActive && run == runId) {
            var readingSnapshot = true
            try {
                accept(api.get(path))
                if (run != runId) break
                readingSnapshot = false
                // Keep-alive comments can continue after delivery of real events stalls.
                api.events("$path/events").timeout(20.seconds)
                    .catch { if (it !is TimeoutCancellationException) throw it }
                    .firstOrNull { packet ->
                        if (run != runId) return@firstOrNull true
                        packet.optJSONObject("data")?.let { data ->
                            when (packet.s("event")) {
                                "snapshot" -> accept(data)
                                "delta" -> delta(data)
                            }
                        }
                        run != runId
                    }
            } catch (e: Exception) {
                chatFailure(e)
                if (e is NaroHttpError && run == runId) {
                    if (readingSnapshot && e.status in listOf(404, 410)) {
                        expireRun(runId, e)
                        break
                    }
                    if (e.status in listOf(401, 403)) {
                        if (teamMember) teams.handleFailure(e)
                        retiredRuns += runId
                        run = ""
                        notice = e.localizedMessage.orEmpty()
                        historyRevision++
                        break
                    }
                }
            }
            if (run == runId) delay(850)
        }
    }

    suspend fun stop() {
        val runId = run.takeIf { it.isNotBlank() } ?: return
        action {
            try {
                api.post("/api/runs/${segmentChat(runId)}/stop")
            } catch (e: NaroHttpError) {
                if (e.status !in listOf(404, 410)) throw e
                expireRun(runId, e)
                if (id.isBlank() && run.isBlank()) throw e
            }
        }
    }

    suspend fun action(block: suspend () -> Unit) {
        if (acting) return
        acting = true
        try {
            block()
            notice = ""
        } catch (e: Exception) {
            notice = chatFailure(e)
        } finally {
            acting = false
        }
    }

    fun currentDraft() = ChatDraft(draft, images.toList(), withdrawn, references.toList())

    fun restoreDraft(value: ChatDraft, park: Boolean = true) {
        if (park && hasDraft) parked += currentDraft()
        draft = value.text
        images.clear()
        images.addAll(value.images)
        references.clear()
        references.addAll(value.references)
        withdrawn = value.withdrawn
    }

    private fun createOutgoing(): ChatOutgoing {
        val options =
            chatJson(
                "model" to selectedModel.ifBlank { null },
                "reasoning_effort" to effort.ifBlank { null },
                "fast_mode" to fast.takeIf { supportsFast },
                "permission_mode" to effectiveSendPermission(),
                "collaboration_mode" to null,
            )
        effectiveTeamId?.let { options.put("team_id", it) }
        val setup =
            chatJson(
                "cwd" to cwd,
                "additional_directories" to JSONArray(setupDirectories),
                "context_files" to JSONArray(setupFiles),
            )
        if (provider != "codex" && setupAgent.isNotBlank()) setup.put("agent", setupAgent)
        if (provider == "claude" && id.isBlank() && worktree.isNotBlank())
            setup.put("worktree", worktree)
        return ChatOutgoing(UUID.randomUUID().toString(), currentDraft(), provider, options, setup)
    }

    private fun effectiveSendPermission(): String? =
        permission.ifBlank {
            if (provider == "codex") catalog.s("default_permission_mode").ifBlank { null } else null
        }

    private suspend fun payload(msg: ChatOutgoing, behavior: String): JSONObject {
        val uploads =
            withContext(Dispatchers.Default) {
                JSONArray(
                    msg.draft.images.map { image ->
                        val bytes = requireNotNull(image.data) { "无法读取图片" }
                        val (data, extension) = if (bytes.size >= chatImageUploadLimit) prepareChatImage(bytes)
                            else bytes to image.fileExtension
                        chatJson(
                            "name" to (extension?.let { "image.$it" } ?: image.name),
                            "display_name" to image.name.takeIf { extension != null },
                            "data" to
                                android.util.Base64.encodeToString(
                                    data,
                                    android.util.Base64.NO_WRAP,
                                ),
                        )
                    }
                )
            }
        val body =
            chatJson(
                "client_message_id" to msg.id,
                "prompt" to msg.draft.text.trim(),
                "images" to uploads,
                "conversation_reference_ids" to JSONArray(msg.draft.references.map { it.id }),
                "provider" to msg.engine,
            )
        if (msg.runId.isNotEmpty()) {
            val active = snapshot.s("provider").ifBlank { snapshot.s("active_provider").ifBlank { baseProvider } }
            val mode =
                if (behavior == "steer" && supportsSteering(msg.engine) && msg.engine == active &&
                    !msg.draft.withdrawn && msg.draft.references.isEmpty()) "steer"
                else "queue"
            body.put("mode", mode)
            if (mode == "queue") body.put("options", JSONObject(msg.options.toString()).apply { remove("team_id") })
        } else {
            for (values in listOf(msg.setup, msg.options)) values.keys().forEach { key ->
                body.put(key, values.get(key))
            }
            msg.options.s("team_id").takeIf { it.isNotBlank() }?.let { teamId ->
                body.put("orchestration", chatJson("enabled" to true, "team_id" to teamId))
                if (id.isBlank()) body.put("routing_enabled", false)
            }
            if (id.isNotBlank()) {
                body.put("conversation_id", id)
                body.remove("worktree")
            } else if (project.isNotBlank())
                body.put("project_id", project)
        }
        return body
    }

    private fun adoptSent(msg: ChatOutgoing, result: JSONObject) {
        val runId = result.getString("id")
        historyBaseline = history.rows("messages").size
        run = runId
        snapshot =
            JSONObject(result.toString()).apply {
                put("prompt", msg.draft.text)
                put("images", JSONArray(msg.draft.images.map { it.name }))
                put("conversation_references", JSONArray(msg.draft.references.map { it.json() }))
                put("status", "running")
            }
        val firstSend = id.isBlank()
        adoptFirstSession(result)
        if (firstSend && id.isNotBlank() && teams.teamId(baseProvider, id) != msg.options.s("team_id"))
            confirmTeamBinding(msg.options.s("team_id"))
        if (firstSend) {
            writeEffort(msg.engine, msg.options.s("model"), msg.options.s("reasoning_effort"))
            for ((selection, value) in pendingEfforts) {
                writeEffort(selection.first, selection.second, value)
            }
        }
        unboundDraft = msg.draft.takeIf { id.isEmpty() }
        result.s("title").takeIf { it.isNotBlank() }?.let { title = it }
        outgoing.removeAll { it.id == msg.id }
        RunNotifications.track(context, api, result, baseProvider)
    }

    private fun confirmTeamBinding(teamId: String) {
        if (id.isNotBlank() && teamId.isNotBlank()) {
            teams.queueBinding(baseProvider, id, teamId)
            if (selectedTeamId == teamId) {
                selectedTeamId = null
                teamDraftDefaults = null
            }
        }
    }

    private fun adoptFirstSession(value: JSONObject) {
        if (id.isNotBlank()) return
        val previous = effortStoreKey()
        value.s("provider").takeIf { it in chatEngines }?.let { baseProvider = it }
        value.s("project_id").takeIf { it.isNotBlank() }?.let { project = it }
        id = value.s("conversation_id").ifBlank { value.s("session_id") }
        if (id.isNotBlank()) {
            if (teams.orgTabs.remove(localId) == true) showTeamOrg = true
            unboundDraft = null
            moveEfforts(previous)
            selectedTeamId?.let(::confirmTeamBinding)
        }
    }

    private fun matchesFollow(msg: ChatOutgoing, entry: JSONObject): Boolean {
        if (entry.s("client_message_id") == msg.id) return true
        // Older hosts expose a server ID only. Match new rows after HTTP acceptance.
        return msg.acknowledged &&
            entry.s("client_message_id").isEmpty() &&
            entry.s("id") !in msg.previousFollowUps &&
            entry.s("prompt") == msg.draft.text.trim().ifBlank {
                if (msg.draft.images.isEmpty()) "已引用其他会话。" else "请查看所附图片。"
            } &&
            entry.strings("images") == msg.draft.images.map { it.name } &&
            entry.chatReferences().map { it.id } == msg.draft.references.map { it.id }
    }

    private suspend fun recover(msg: ChatOutgoing): Boolean {
        if (api.cacheScope != scope) return false
        try {
            if (msg.runId.isEmpty()) {
                val activity = api.get("/api/activity")
                val found =
                    (activity.rows("running") + activity.rows("finished")).firstOrNull {
                        it.s("client_message_id") == msg.id && it.s("id").isNotEmpty()
                    } ?: return false
                adoptSent(msg, found)
            } else {
                val res = api.get("/api/runs/${segmentChat(msg.runId)}")
                rememberUnsent(res)
                val accepted = res.rows("follow_ups").any { matchesFollow(msg, it) }
                if (run == msg.runId) accept(res)
                if (!accepted) return false
                outgoing.removeAll { it.id == msg.id }
            }
            return true
        } catch (e: Exception) {
            chatFailure(e)
            return false
        }
    }

    suspend fun recoverUnconfirmed() {
        if (sending) return
        outgoing.filter { it.unconfirmed }.forEach { recover(it) }
    }

    fun observeLocalSubmission(summaries: List<JSONObject>) {
        if (id.isNotEmpty() || run.isNotEmpty() || localCreatedAt == 0L) return
        for (result in summaries) {
            val token = result.s("client_message_id")
            val message = outgoing.firstOrNull { it.id == token && it.runId.isEmpty() } ?: continue
            if (result.s("id").isNotEmpty()) {
                adoptSent(message, result)
                return
            }
        }
    }

    suspend fun send(behavior: String, retry: ChatOutgoing? = null, onLocalSession: () -> Unit = {}) {
        if (sending || (retry == null && !canSend)) return
        if (retry == null && needsModelReselect.isNotEmpty()) {
            notice = "请先在模型设置面板中重新选择可用模型。"
            return
        }
        var msg = retry ?: createOutgoing()
        var requested = false
        sending = true
        try {
            if (retry != null && (retry.unconfirmed || retry.runId.isNotBlank()) && recover(retry))
                return
            msg =
                msg.copy(
                    runId = run,
                    previousFollowUps = snapshot.rows("follow_ups").map { it.s("id") }.toSet(),
                    acknowledged = false,
                    error = null,
                    unconfirmed = false,
                )
            outgoing.removeAll { it.id == msg.id }
            outgoing += msg
            if (id.isEmpty() && run.isEmpty() && localCreatedAt == 0L) {
                localCreatedAt = System.currentTimeMillis() / 1000
                title = msg.draft.text.trim().ifEmpty {
                    msg.draft.images.firstOrNull()?.name ?: msg.draft.references.firstOrNull()?.title.orEmpty()
                }.take(120)
                onLocalSession()
            }
            if (retry == null) {
                previewModelChange = false
                restoreDraft(ChatDraft("", emptyList()), false)
            }
            if (!permissionReady && provider == msg.engine) {
                loadPermission()
                if (!permissionReady) throw java.io.IOException(notice)
                msg.options.put("permission_mode", effectiveSendPermission() ?: JSONObject.NULL)
            }
            val body = payload(msg, behavior)
            if (api.cacheScope != scope) return
            check(!teams.denied || msg.options.s("team_id").isEmpty()) { "智能团队访问已撤销。" }
            val endpoint =
                if (msg.runId.isEmpty()) "/api/runs"
                else "/api/runs/${segmentChat(msg.runId)}/messages"
            requested = true
            val result = api.post(endpoint, body)
            if (msg.runId.isEmpty()) {
                if (outgoing.any { it.id == msg.id }) adoptSent(msg, result)
            }
            else {
                msg = msg.copy(acknowledged = true)
                val index = outgoing.indexOfFirst { it.id == msg.id }
                if (index >= 0) outgoing[index] = msg
                recover(msg)
            }
            notice = ""
            if (parked.isNotEmpty() && !hasDraft)
                restoreDraft(parked.removeAt(0), false)
        } catch (e: Exception) {
            val error = chatFailure(e)
            val uncertain = requested && (
                e !is NaroHttpError ||
                    e.status in listOf(408, 502, 504) ||
                    (e.status == 503 && !e.offline)
                )
            msg = msg.copy(error = error, unconfirmed = uncertain)
            val i = outgoing.indexOfFirst { it.id == msg.id }
            if (i >= 0) {
                outgoing[i] = msg
                if (uncertain) recover(msg)
            }
        } finally {
            sending = false
        }
    }

    suspend fun editUnsent(turn: ChatTurn) = action {
        val images =
            turn.images.map { image ->
                if (image.data != null) image else image.copy(url = "", data = api.bytes(image.url), fileExtension = "png")
            }
        turn.entry
            .s("provider")
            .takeIf { it in chatEngines && it != provider }
            ?.let(::chooseProvider)
        restoreDraft(ChatDraft(turn.text, images, true, turn.entry.chatReferences()))
    }

    suspend fun withdraw(entry: JSONObject) = action {
        val res =
            api.post(
                "/api/runs/${segmentChat(run)}/messages/${segmentChat(entry.s("id"))}/withdraw"
            )
        val restored =
            res.rows("images").map {
                ChatImage(
                    it.s("display_name").ifBlank { it.s("name") },
                    data = android.util.Base64.decode(it.s("data"), android.util.Base64.DEFAULT),
                    fileExtension = "png",
                )
            }
        res.s("provider").takeIf { it in chatEngines && it != provider }?.let(::chooseProvider)
        res.optJSONObject("options")?.let {
            model = it.s("model")
            pendingEfforts[provider to selectedModel] = it.s("reasoning_effort")
            fast = if (it.isNull("fast_mode")) null else it.optBoolean("fast_mode")
            collaboration = it.s("collaboration_mode")
        }
        restoreDraft(ChatDraft(res.s("prompt"), restored, true, res.chatReferences()))
        accept(api.get("/api/runs/${segmentChat(run)}"))
    }
}
