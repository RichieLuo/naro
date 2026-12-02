package chat.bato.naro

import android.app.Application
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalFocusManager
import java.io.Serializable

class NaroApplication : Application() {
    val directory by lazy { DeviceDirectory(this) }
}

data class ConversationTarget(
    val provider: String,
    val id: String,
    val directory: String = "",
    val title: String = "",
    val liveId: String = "",
    val projectId: String = "",
    val activeProvider: String = "",
    val turnId: String = "",
    val searchTerm: String = "",
    val archived: Boolean = false,
    val selectedModel: String = "",
) : Serializable

internal val LocalAppActive = compositionLocalOf { true }

class MainActivity : ComponentActivity() {
    private var foreground by mutableStateOf(false)
    private val directory
        get() = (application as NaroApplication).directory

    private var devicesRequested by mutableStateOf(false)
    private var notificationTarget by mutableStateOf<Pair<String, ConversationTarget>?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null || intent.action == Intent.ACTION_VIEW) receive(intent)
        val prefs = Preferences(this)
        val chatSessions =
            androidx.lifecycle.ViewModelProvider(this)[ChatSessionsViewModel::class.java]
        setContent {
            val api = directory.client
            SideEffect { chatSessions.selectScope(api?.cacheScope) }
            val inventory = remember(api, api?.cacheScope) { api?.let(::SidebarInventory) }
            CompositionLocalProvider(
                LocalAppActive provides foreground,
                LocalSessionInventory provides inventory,
            ) {
                NaroAppearance(prefs) {
                    RunNotifications.Permission()
                    key(api?.cacheScope) {
                        var route by rememberSaveable { mutableStateOf("") }
                        var target by rememberSaveable { mutableStateOf<ConversationTarget?>(null) }
                        var draftEpoch by rememberSaveable { mutableIntStateOf(0) }
                        var drawer by remember { mutableStateOf(false) }
                        val focus = LocalFocusManager.current
                        val open: (String) -> Unit = { page ->
                            focus.clearFocus()
                            drawer = false
                            if (page == "new") {
                                target =
                                    target?.let {
                                        ConversationTarget(
                                            it.activeProvider.ifEmpty { it.provider },
                                            "",
                                            it.directory,
                                            projectId = it.projectId,
                                        )
                                    }
                                draftEpoch++
                                route = ""
                            } else route = page
                        }
                        LaunchedEffect(devicesRequested) {
                            if (devicesRequested) {
                                open("devices")
                                devicesRequested = false
                            }
                        }
                        LaunchedEffect(notificationTarget, api) {
                            notificationTarget?.let { (scope, selected) ->
                                if (scope == api?.cacheScope) {
                                    route = ""
                                    drawer = false
                                    target = selected
                                    notificationTarget = null
                                }
                            }
                        }
                        Box(
                            Modifier.fillMaxSize()
                                .background(
                                    if (api == null && route != "settings") NaroTheme.colors.canvas
                                    else NaroTheme.colors.background
                                )
                                .windowInsetsPadding(
                                    WindowInsets.safeDrawing.only(
                                        WindowInsetsSides.Top + WindowInsetsSides.Horizontal
                                    )
                                )
                                .navigationBarsPadding()
                                .imePadding()
                        ) {
                            // Keep the in-flight response and composer alive while a secondary page
                            // covers them.
                            Box(
                                Modifier.fillMaxSize().layout { measurable, constraints ->
                                    val child = measurable.measure(constraints)
                                    layout(child.width, child.height) {
                                        if (route.isEmpty()) child.placeRelative(0, 0)
                                    }
                                }
                            ) {
                                if (api == null) PairingHome(directory) { open("settings") }
                                else
                                    PhoneSidebar(
                                        drawer,
                                        enabled = route.isEmpty(),
                                        onChange = {
                                            if (it) focus.clearFocus()
                                            drawer = it
                                        },
                                        panel = {
                                            SessionSidebar(
                                                api,
                                                target,
                                                {
                                                    if (
                                                        it == null ||
                                                            (it.id.isEmpty() && it.liveId.isEmpty())
                                                    )
                                                        draftEpoch++
                                                    target = it
                                                    drawer = false
                                                },
                                                { drawer = false },
                                                { open("settings") },
                                                { open("devices") },
                                                open,
                                            )
                                        },
                                    ) {
                                        key(draftEpoch) {
                                            ConversationScreen(
                                                api,
                                                target,
                                                {
                                                    focus.clearFocus()
                                                    drawer = true
                                                },
                                                open,
                                                { selected ->
                                                    if (
                                                        target?.id?.isNotEmpty() == true &&
                                                            selected.id.isEmpty() &&
                                                            selected.liveId.isEmpty()
                                                    )
                                                        draftEpoch++
                                                    target = selected
                                                },
                                                prefs.sendMode,
                                                visible = route.isEmpty() && !drawer && foreground,
                                                draftEpoch = draftEpoch,
                                            )
                                        }
                                    }
                            }
                            val close = { route = "" }
                            BackHandler(enabled = route.isNotEmpty(), onBack = close)
                            when {
                                route == "settings" -> SettingsScreen(directory, close)
                                route == "devices" -> DeviceList(directory, close)
                                route.isNotEmpty() && api != null ->
                                    ToolScreen(route, api, target, close)
                            }
                        }
                    }
                }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        foreground = true
    }

    override fun onStop() {
        foreground = false
        super.onStop()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        receive(intent)
    }

    private fun receive(intent: Intent?) {
        if (intent?.action == "chat.bato.naro.DEVICES") devicesRequested = true
        if (intent?.action == Intent.ACTION_VIEW) intent.data?.let(directory::handleUri)
        if (intent?.action == RunNotifications.OPEN) {
            val scope = intent.getStringExtra("scope") ?: return
            val api = directory.clientForScope(scope) ?: return
            val provider = intent.getStringExtra("provider") ?: return
            val run = intent.getStringExtra("run") ?: return
            notificationTarget =
                scope to
                    ConversationTarget(
                        provider,
                        intent.getStringExtra("session").orEmpty(),
                        liveId = run,
                    )
            directory.selectClient(api)
        }
    }

    override fun onResume() {
        super.onResume()
        directory.onResume()
    }
}
