package chat.bato.naro

import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalFocusManager
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import java.io.Serializable
import java.util.TimeZone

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
    val localId: String = "",
) : Serializable

internal val LocalAppActive = compositionLocalOf { true }
internal val LocalDeviceTimeZone = compositionLocalOf { TimeZone.getDefault() }

class MainActivity : ComponentActivity() {
    private var foreground by mutableStateOf(false)
    private var timeZone by mutableStateOf(TimeZone.getDefault())
    private val timeZoneChanged = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            timeZone = intent.getStringExtra(Intent.EXTRA_TIMEZONE)?.let(TimeZone::getTimeZone)
                ?: TimeZone.getDefault()
        }
    }
    private val directory
        get() = (application as NaroApplication).directory

    private var devicesRequested by mutableStateOf(false)
    private var deviceConversationTarget by mutableStateOf<Pair<String, ConversationTarget>?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ViewCompat.setOnApplyWindowInsetsListener(findViewById(android.R.id.content)) { view, insets ->
                // Some devices apply a contrast scrim even to gesture navigation.
                val tappable = insets.getInsetsIgnoringVisibility(WindowInsetsCompat.Type.tappableElement())
                val buttonNavigation = tappable.bottom > 0 || tappable.left > 0 || tappable.right > 0
                if (window.isNavigationBarContrastEnforced != buttonNavigation) {
                    window.isNavigationBarContrastEnforced = buttonNavigation
                }
                ViewCompat.onApplyWindowInsets(view, insets)
            }
        }
        if (savedInstanceState == null || intent.action == Intent.ACTION_VIEW) receive(intent)
        val prefs = Preferences(this)
        val chatSessions =
            androidx.lifecycle.ViewModelProvider(this)[ChatSessionsViewModel::class.java]
        setContent {
            val api = directory.client
            val workspaces = rememberSaveableStateHolder()
            val cacheScope = api?.cacheScope
            val deviceAddresses = directory.devices.map { it.address }
            LaunchedEffect(cacheScope, deviceAddresses, directory.loggedIn) {
                chatSessions.forgetUnpaired(directory::clientForScope).forEach(workspaces::removeState)
            }
            var sidebarOpen by rememberSaveable { mutableStateOf(false) }
            var route by rememberSaveable { mutableStateOf("") }
            val inventory = remember(api, cacheScope) {
                if (api == null || cacheScope == null) null
                else SidebarInventory(
                    api,
                    localSessions = { chatSessions.localSessions(cacheScope) },
                    onWorkspaceLoaded = { chatSessions.confirmLocalSessions(cacheScope, it) },
                    onActivity = { chatSessions.observeLocalSubmissions(cacheScope, it) },
                    teams = chatSessions.teams(api),
                )
            }
            LaunchedEffect(inventory, foreground) {
                if (foreground) inventory?.teams?.poll()
            }
            val teams = inventory?.teams
            LaunchedEffect(teams, teams?.accessRevision) {
                if (teams?.denied == true && cacheScope != null) chatSessions.clearTeamState(cacheScope)
            }
            CompositionLocalProvider(
                LocalAppActive provides foreground,
                LocalDeviceTimeZone provides timeZone,
                LocalSessionInventory provides inventory,
            ) {
                NaroAppearance(prefs) {
                    RunNotifications.Permission()
                    workspaces.SaveableStateProvider(cacheScope ?: "pairing") {
                        var target by rememberSaveable { mutableStateOf<ConversationTarget?>(null) }
                        var draftEpoch by rememberSaveable { mutableIntStateOf(0) }
                        var showLatestRevision by remember { mutableIntStateOf(0) }
                        val focus = LocalFocusManager.current
                        val open: (String) -> Unit = { page ->
                            focus.clearFocus()
                            sidebarOpen = false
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
                        LaunchedEffect(deviceConversationTarget, api) {
                            deviceConversationTarget?.let { (scope, selected) ->
                                if (scope == api?.cacheScope) {
                                    route = ""
                                    sidebarOpen = false
                                    inventory?.readOnOpen(selected)
                                    target = selected
                                    deviceConversationTarget = null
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
                                    WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)
                                )
                                .imePadding()
                                // The conversation and its sidebar draw behind the navigation bar.
                                .then(
                                    if (api == null || route.isNotEmpty()) Modifier.navigationBarsPadding()
                                    else Modifier
                                )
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
                                        sidebarOpen,
                                        enabled = route.isEmpty(),
                                        onChange = {
                                            focus.clearFocus()
                                            sidebarOpen = it
                                        },
                                        panel = {
                                            SessionSidebar(
                                                api,
                                                target,
                                                {
                                                    if (
                                                        it == null ||
                                                            (it.id.isEmpty() && it.liveId.isEmpty() && it.localId.isEmpty())
                                                    )
                                                        draftEpoch++
                                                    if (it != null && it.turnId.isEmpty() && it.searchTerm.isEmpty() &&
                                                        (it.liveId.isNotEmpty() || inventory?.hasUnreadAttention(it.id) == true)
                                                    ) {
                                                        showLatestRevision++
                                                    }
                                                    if (it != null) inventory?.readOnOpen(it)
                                                    focus.clearFocus()
                                                    target = it
                                                    sidebarOpen = false
                                                },
                                                {
                                                    focus.clearFocus()
                                                    sidebarOpen = false
                                                },
                                                { open("settings") },
                                                { route = "add-device" },
                                                open,
                                                directory = directory,
                                                open = sidebarOpen,
                                                onSessionAction = { previous, updated ->
                                                    target?.takeIf { it.id == previous.id }?.let { current ->
                                                        val next = sessionAfterAction(current.copy(archived = previous.archived), updated)
                                                        if (next.id.isEmpty()) draftEpoch++
                                                        target = next
                                                    }
                                                },
                                            )
                                        },
                                    ) {
                                        key(draftEpoch) {
                                            ConversationScreen(
                                                api,
                                                target,
                                                {
                                                    focus.clearFocus()
                                                    sidebarOpen = true
                                                },
                                                open,
                                                { selected ->
                                                    if (
                                                        target?.id?.isNotEmpty() == true &&
                                                            selected.id.isEmpty() &&
                                                            selected.liveId.isEmpty()
                                                    )
                                                        draftEpoch++
                                                    inventory?.readOnOpen(selected)
                                                    target = selected
                                                },
                                                prefs.sendMode,
                                                visible = route.isEmpty() && !sidebarOpen && foreground,
                                                draftEpoch = draftEpoch,
                                                showLatestRevision = showLatestRevision,
                                                directory = directory,
                                                onDeviceSession = { source, selected ->
                                                    focus.clearFocus()
                                                    deviceConversationTarget = source.cacheScope to selected
                                                    directory.selectClient(source)
                                                },
                                            )
                                        }
                                    }
                            }
                            val close = { route = "" }
                            BackHandler(enabled = route.isNotEmpty(), onBack = close)
                            when {
                                route == "settings" -> SettingsScreen(directory, close)
                                route == "devices" -> DeviceList(directory, close)
                                route == "add-device" -> DeviceList(directory, close, adding = true)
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
        ContextCompat.registerReceiver(
            this, timeZoneChanged, IntentFilter(Intent.ACTION_TIMEZONE_CHANGED),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        timeZone = TimeZone.getDefault()
        foreground = true
    }

    override fun onStop() {
        foreground = false
        unregisterReceiver(timeZoneChanged)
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
            deviceConversationTarget =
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
