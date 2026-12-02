package chat.bato.naro

import android.content.Context
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/**
 * Owns in-flight sends and drafts across Android configuration changes. A first-send draft stays
 * addressable by its original key and the server-assigned session ID.
 */
internal class ChatSessionsViewModel : ViewModel() {
    private var scope: String? = null
    private val conversations = LinkedHashMap<String, ChatState>(16, .75f, true)
    private val deliveries = mutableSetOf<Job>()

    fun selectScope(value: String?) {
        if (scope == value) return
        deliveries.toList().forEach { it.cancel() }
        deliveries.clear()
        conversations.clear()
        scope = value
    }

    fun conversation(
        api: NaroApi,
        context: Context,
        target: ConversationTarget?,
        draftEpoch: Int,
    ): ChatState {
        selectScope(api.cacheScope)
        val key =
            when {
                target == null || (target.id.isEmpty() && target.liveId.isEmpty()) ->
                    "draft:$draftEpoch"
                target.id.isNotEmpty() -> "session:${target.provider}:${target.id}"
                else -> "run:${target.liveId}"
            }
        conversations[key]?.let {
            return it
        }
        if (target != null && (target.id.isNotEmpty() || target.liveId.isNotEmpty())) {
            val previous =
                conversations.entries
                    .firstOrNull { (_, s) ->
                        (s.id.isNotEmpty() &&
                            s.id == target.id &&
                            s.baseProvider == target.provider) ||
                            (s.run.isNotEmpty() && s.run == target.liveId)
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
                            state.draft.isEmpty() &&
                            state.images.isEmpty()
                    }
                    ?.key ?: conversations.entries.firstOrNull { !it.value.sending }?.key
            conversations.remove(oldest)
        }
        return ChatState(api, context.applicationContext, target).also { conversations[key] = it }
    }

    fun send(state: ChatState, behavior: String, retry: ChatOutgoing? = null) {
        val job = viewModelScope.launch { state.send(behavior, retry) }
        deliveries += job
        job.invokeOnCompletion { deliveries.remove(job) }
    }
}
