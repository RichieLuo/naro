package chat.bato.naro

import android.Manifest
import android.app.*
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.os.IBinder
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject

object RunNotifications {
    internal const val OPEN = "chat.bato.naro.OPEN_RUN"
    internal const val CHANNEL = "naro.runs"
    private val pending = MutableStateFlow<List<Intent>>(emptyList())

    fun track(context: Context, api: NaroApi, run: JSONObject, provider: String) {
        val id = run.s("id")
        if (id.isEmpty()) return
        val intent =
            Intent(context, RunStatusService::class.java)
                .putExtra("scope", api.cacheScope)
                .putExtra("provider", provider)
                .putExtra("engine", run.s("provider").ifBlank { run.s("active_provider") }.ifBlank { provider })
                .putExtra("run", id)
                .putExtra("startedAt", System.currentTimeMillis())
                .putExtra("session", run.s("conversation_id").ifBlank { run.s("session_id") })
                .putExtra("title", run.s("title"))
        if (
            Build.VERSION.SDK_INT >= 33 &&
                context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) !=
                    PackageManager.PERMISSION_GRANTED
        ) {
            if (
                !context
                    .getSharedPreferences("naro.settings", 0)
                    .getBoolean("askedNotifications", false)
            )
                pending.value = pending.value + intent
        } else start(context, intent)
    }

    private fun start(context: Context, intent: Intent) {
        // An accepted send can race Android moving the app to the background.
        runCatching { context.startForegroundService(intent) }
    }

    @Composable
    internal fun Permission() {
        if (Build.VERSION.SDK_INT < 33) return
        val context = LocalContext.current
        val queue by pending.collectAsState()
        val launcher =
            rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { allowed
                ->
                val queued = pending.value
                pending.value = emptyList()
                if (allowed) queued.forEach { start(context, it) }
            }
        LaunchedEffect(queue.isNotEmpty()) {
            if (queue.isNotEmpty()) {
                context
                    .getSharedPreferences("naro.settings", 0)
                    .edit()
                    .putBoolean("askedNotifications", true)
                    .apply()
                launcher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }
}

class RunStatusService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val monitoring = mutableMapOf<String, Job>()
    private val current = linkedMapOf<Int, Notification>()
    private val manager by lazy { getSystemService(NotificationManager::class.java) }
    private val directory
        get() = (application as NaroApplication).directory

    private fun label(zh: String, en: String, ja: String) =
        when (getSharedPreferences("naro.settings", 0).getString("language", "")) {
            "en" -> en
            "ja" -> ja
            else -> zh
        }

    override fun onCreate() {
        super.onCreate()
        manager.createNotificationChannel(
            NotificationChannel(
                RunNotifications.CHANNEL,
                label("会话动态", "Session activity", "セッションの状況"),
                NotificationManager.IMPORTANCE_LOW,
            )
        )
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val device = intent?.getStringExtra("scope") ?: return START_NOT_STICKY
        val run = intent.getStringExtra("run") ?: return START_NOT_STICKY
        val key = "$device/$run"
        val id = key.hashCode().let { if (it == 0) 1 else it }
        if (monitoring.containsKey(key)) return START_REDELIVER_INTENT
        val api = directory.clientForScope(device)
        val initial = makeNotification(intent, null)
        current[id] = initial
        if (current.size == 1) startForeground(id, initial) else manager.notify(id, initial)
        monitoring[key] =
            scope.launch(start = CoroutineStart.LAZY) {
                var lastSuccess = android.os.SystemClock.elapsedRealtime()
                var terminal: Notification? = null
                try {
                    while (api != null && directory.clientForScope(device) != null && isActive) {
                        try {
                            val result = api.get("/api/runs/${Uri.encode(run)}?view=activity")
                            if (result.s("id") != run) break
                            lastSuccess = android.os.SystemClock.elapsedRealtime()
                            val next = makeNotification(intent, result)
                            if (result.s("status") in setOf("complete", "failed", "stopped")) {
                                terminal = next
                                break
                            }
                            current[id] = next
                            manager.notify(id, next)
                        } catch (error: NaroHttpError) {
                            if (error.status in listOf(401, 403, 404)) break
                        } catch (error: CancellationException) {
                            throw error
                        } catch (error: Exception) {
                            // Treat an incomplete or stale host projection like a dropped
                            // connection.
                        }
                        if (android.os.SystemClock.elapsedRealtime() - lastSuccess > 120_000L) break
                        delay(2500)
                    }
                } finally {
                    monitoring.remove(key)
                    val primary = current.keys.firstOrNull() == id
                    current.remove(id)
                    if (primary) {
                        stopForeground(STOP_FOREGROUND_DETACH)
                        current.entries.firstOrNull()?.let { startForeground(it.key, it.value) }
                    }
                    if (terminal != null) manager.notify(id, terminal) else manager.cancel(id)
                    if (current.isEmpty()) stopSelf()
                }
            }
        monitoring[key]?.start()
        return START_REDELIVER_INTENT
    }

    private fun makeNotification(intent: Intent, snapshot: JSONObject?): Notification {
        val status = snapshot.s("status")
        val operation =
            when {
                status == "complete" -> label("回复完成", "Reply complete", "返信が完了しました")
                status == "failed" -> label("回复失败", "Reply failed", "返信に失敗しました")
                status == "stopped" -> label("已停止", "Stopped", "停止しました")
                snapshot?.optBoolean("waiting_for_input") == true ->
                    label("等待你的处理", "Waiting for your input", "入力待ち")
                snapshot.s("operation") == "thinking" -> label("正在思考", "Thinking", "思考中")
                snapshot.s("operation") == "starting" -> label("正在启动", "Starting", "起動中")
                snapshot.s("operation") == "running_command" ->
                    label("正在执行命令", "Running a command", "コマンドを実行中")
                snapshot.s("operation") == "running_tests" ->
                    label("正在运行测试", "Running tests", "テストを実行中")
                snapshot.s("operation") == "reading_files" ->
                    label("正在读取文件", "Reading files", "ファイルを読み込み中")
                snapshot.s("operation") == "searching" -> label("正在搜索", "Searching", "検索中")
                snapshot.s("operation") == "stopping" -> label("正在停止", "Stopping", "停止中")
                snapshot.s("operation") == "using_tool" ->
                    label("正在使用工具", "Using a tool", "ツールを使用中")
                snapshot.s("operation") == "editing_files" ->
                    label("正在修改文件", "Editing files", "ファイルを編集中")
                else -> label("正在回复", "Replying", "返信中")
            }
        val run = intent.getStringExtra("run")
        val device = intent.getStringExtra("scope")
        val open =
            Intent(this, MainActivity::class.java)
                .setAction(RunNotifications.OPEN)
                .setData(
                    Uri.Builder()
                        .scheme("naro")
                        .authority("run")
                        .appendPath(device)
                        .appendPath(run)
                        .build()
                )
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
                .putExtra("scope", device)
                .putExtra("run", run)
                .putExtra("provider", intent.getStringExtra("provider"))
                .putExtra(
                    "session",
                    snapshot.s("conversation_id")
                        .ifEmpty { snapshot.s("session_id") }
                        .ifEmpty { intent.getStringExtra("session").orEmpty() },
                )
        val terminal = status in setOf("complete", "failed", "stopped")
        val provider = snapshot.s("provider").ifBlank { snapshot.s("active_provider") }
            .ifBlank { intent.getStringExtra("engine") ?: intent.getStringExtra("provider").orEmpty() }
        val logo = engineLogoResource(provider)?.let { resource ->
            Icon.createWithResource(this, resource).apply {
                if (provider == "codex") {
                    val dark = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK ==
                        Configuration.UI_MODE_NIGHT_YES
                    setTint(if (dark) Color.WHITE else Color.BLACK)
                }
            }
        }
        return Notification.Builder(this, RunNotifications.CHANNEL)
            .setSmallIcon(R.drawable.naro_status)
            .setLargeIcon(logo)
            .setVisibility(Notification.VISIBILITY_PRIVATE)
            .setOnlyAlertOnce(true)
            .setSubText(chatEngine(provider))
            .setWhen(intent.getLongExtra("startedAt", System.currentTimeMillis()))
            .setUsesChronometer(!terminal)
            .setContentTitle(
                snapshot.s("title").ifEmpty {
                    intent.getStringExtra("title").orEmpty().ifEmpty { "Naro" }
                }
            )
            .setContentText(operation)
            .setOngoing(!terminal)
            .setAutoCancel(terminal)
            .setTimeoutAfter(if (terminal) 60_000L else 0L)
            .setContentIntent(
                PendingIntent.getActivity(
                    this,
                    0,
                    open,
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
            )
            .build()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onTimeout(startId: Int, fgsType: Int) {
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }
}
