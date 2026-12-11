package chat.bato.naro

import android.content.Context
import androidx.compose.runtime.mutableStateMapOf
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import org.json.JSONObject

/**
 * Owns in-flight sends and drafts across Android configuration changes and conversation switches.
 */
internal class ChatSessionsViewModel : ViewModel() {
    private class DeviceSessions {
        val conversations = LinkedHashMap<String, ChatState>(16, .75f, true)
        val localConversations = mutableStateMapOf<String, ChatState>()
        var teams: SmartTeamStore? = null
        val deliveries = mutableSetOf<Job>()
    }

    private val devices = mutableMapOf<String, DeviceSessions>()

    fun forgetUnpaired(findClient: (String) -> NaroApi?): List<String> {
        val removed = devices.keys.filter { findClient(it) == null }
        for (scope in removed) devices.remove(scope)?.deliveries?.toList()?.forEach { it.cancel() }
        return removed
    }

    fun teams(api: NaroApi): SmartTeamStore {
        val device = devices.getOrPut(api.cacheScope, ::DeviceSessions)
        return device.teams ?: SmartTeamStore(api).also { device.teams = it }
    }

    fun conversation(
        api: NaroApi,
        context: Context,
        target: ConversationTarget?,
        draftEpoch: Int,
        memberDispatchId: String? = null,
    ): ChatState {
        val device = devices.getOrPut(api.cacheScope, ::DeviceSessions)
        val conversations = device.conversations
        val teams = teams(api)
        if (memberDispatchId != null) {
            val memberKey = "member:${teams.accessRevision}:$memberDispatchId"
            return conversations.getOrPut(memberKey) {
                ChatState(api, context.applicationContext, target, teams, teamMember = true)
            }
        }
        if (target != null) device.localConversations[target.localId]?.let { return it }
        val isDraft = target?.id.isNullOrEmpty() && target?.liveId.isNullOrEmpty()
        val key =
            when {
                isDraft -> "draft:$draftEpoch"
                target?.id?.isNotEmpty() == true -> "session:${target.provider}:${target.id}"
                else -> "run:${target?.liveId}"
            }
        conversations[key]?.let {
            return it
        }
        if (target != null && (target.id.isNotEmpty() || target.liveId.isNotEmpty())) {
            val previous =
                conversations.entries
                    .firstOrNull { (_, s) ->
                        !s.teamMember && ((s.id.isNotEmpty() && s.id == target.id) ||
                            (s.run.isNotEmpty() && s.run == target.liveId))
                    }
                    ?.key
            if (previous != null) return conversations.getValue(previous)
        }
        if (conversations.size >= 16) {
            val oldest =
                conversations.entries
                    .firstOrNull { (_, state) ->
                        !state.sending &&
                            state.outgoing.isEmpty() &&
                            !state.hasDraft &&
                            state.parked.isEmpty() &&
                            (state.localCreatedAt == 0L || state.id.isNotEmpty())
                    }
                    ?.key
            if (oldest != null) conversations.remove(oldest)
        }
        return ChatState(api, context.applicationContext, target, teams(api)).also {
            if (isDraft) it.assignWelcomeGreeting()
            conversations[key] = it
        }
    }

    fun clearTeamState(scope: String) {
        devices[scope]?.conversations?.entries?.removeAll { (_, state) ->
            if (state.teamMember) true else {
                state.chooseTeam(null)
                false
            }
        }
    }

    fun send(state: ChatState, behavior: String, retry: ChatOutgoing? = null) {
        val device = devices[state.scope] ?: return
        val deliveries = device.deliveries
        val job = viewModelScope.launch {
            state.send(behavior, retry) { device.localConversations[state.localId] = state }
        }
        deliveries += job
        job.invokeOnCompletion { deliveries.remove(job) }
    }

    fun localSessions(scope: String): List<SideSession> =
        devices[scope]?.localConversations?.values.orEmpty().map { state ->
            SideSession(state.toTarget(), updated = state.localCreatedAt, sending = state.sending && state.run.isEmpty())
        }.sortedByDescending { it.updated }

    fun confirmLocalSessions(scope: String, ids: Set<String>) {
        devices[scope]?.localConversations?.entries?.removeAll { it.value.id in ids }
    }

    fun observeLocalSubmissions(scope: String, activity: JSONObject) {
        val local = devices[scope]?.localConversations ?: return
        if (local.isEmpty()) return
        val summaries = activity.rows("running") + activity.rows("finished")
        local.values.forEach { it.observeLocalSubmission(summaries) }
    }
}
