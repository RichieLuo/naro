package chat.bato.naro

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.IOException
import java.net.HttpCookie
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import org.json.JSONTokener

internal data class UsageSnapshot(val report: JSONObject, val updated: Long) {
    companion object {
        val endpoints = listOf("/api/usage") + sidebarProviders.map { "/api/quotas/$it" }

        fun valid(endpoint: String, report: JSONObject): Boolean =
            report.optJSONArray(if (endpoint == "/api/usage") "windows" else "limits") != null
    }
}

class NaroHttpError(
    val status: Int,
    val code: String,
    message: String,
    val offline: Boolean = false,
) : IOException(message) {
    internal val relayBusy: Boolean
        get() =
            code == "relay_busy" ||
                message == "该电脑请求较多，请稍后重试" ||
                message == "电脑请求较多，请稍后重试"
}

private fun obj(bytes: ByteArray): JSONObject {
    if (bytes.isEmpty()) return JSONObject()
    val value = JSONTokener(String(bytes, Charsets.UTF_8)).nextValue()
    return value as? JSONObject ?: json("value" to value)
}

class NaroApi
internal constructor(
    private val link: PairingLink,
    private val vault: PairingVault,
    private val token: () -> String?,
    private val usePairing: Boolean = true,
    private val onRejected: (NaroApi) -> Unit = {},
) {
    val address = link.address
    internal var availableEngines by mutableStateOf<List<String>?>(null)
    internal val activeEngines: List<String>
        get() = availableEngines ?: chatEngines
    internal val sidebarPins get() = vault.sidebarPins
    private val key = "cookie:$address"
    private val credential
        get() = if (usePairing) vault.cookie(address) else null

    internal val paired
        get() = credential != null

    val cacheScope
        get() = deviceScope(address, credential?.optString("cookie").orEmpty())

    internal fun forget() {
        vault.write(key, null)
    }

    private fun open(
        method: String,
        path: String,
        used: JSONObject?,
        bearer: String?,
    ): HttpURLConnection {
        require(path.startsWith('/') && !path.startsWith("//") && !path.contains('#'))
        val target = URI(path)
        require(
            target.rawAuthority == null &&
                target.scheme == null &&
                target.path.split('/').none { it == "." || it == ".." || '\\' in it }
        )
        val url = URL(address.dropLast(1) + (if (path.startsWith("/api/")) path else "/api$path"))
        return (url.openConnection() as HttpURLConnection).apply {
            requestMethod = method
            instanceFollowRedirects = false
            useCaches = false
            connectTimeout = 15000
            readTimeout = 42000
            setRequestProperty("Accept", "application/json")
            used?.optString("cookie")?.let { setRequestProperty("Cookie", it) }
            bearer?.let { setRequestProperty("Authorization", "Bearer $it") }
            if (method != "GET" && method != "HEAD") setRequestProperty("Origin", link.origin)
        }
    }

    private fun checked(status: Int, payload: ByteArray, endpoint: String, used: JSONObject?) {
        if (status in 200..299) return
        val error = runCatching { obj(payload) }.getOrDefault(JSONObject())
        val code = error.optString("code")
        if (
            status == 401 &&
                used != null &&
                !endpoint.startsWith("/pair") &&
                !endpoint.startsWith("/auth/") &&
                (link.deviceId.isEmpty() ||
                    code in
                        setOf(
                            "pairing_required",
                            "reauth_required",
                            "device_revoked",
                            "owner_mismatch",
                        ))
        ) {
            if (vault.replaceCookie(address, used, null)) onRejected(this)
        }
        throw NaroHttpError(
            status,
            code,
            when (code) {
                "remote_file_access_disabled" ->
                    "远程文件访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问文件」。"
                "remote_git_access_disabled" ->
                    "远程 Git 访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问 Git」。"
                else -> error.optString("error").ifEmpty { "HTTP $status" }
            },
            error.has("online") && !error.optBoolean("online"),
        )
    }

    private suspend fun response(method: String, path: String, body: JSONObject?): ByteArray =
        withContext(Dispatchers.IO) {
            val endpoint = path.removePrefix("/api").substringBefore('?')
            val used = credential
            val bearer = token()
            var retries = 0
            while (true) {
                currentCoroutineContext().ensureActive()
                if (bearer != token() || credential !== used)
                    throw CancellationException("Device session changed")
                val conn = open(method, path, used, bearer)
                try {
                    if (body != null) {
                        if ((body.optJSONArray("images")?.length() ?: 0) > 0)
                            conn.readTimeout = 260000
                        conn.doOutput = true
                        conn.setRequestProperty("Content-Type", "application/json")
                        val data = body.toString().toByteArray()
                        conn.setFixedLengthStreamingMode(data.size)
                        conn.outputStream.use { it.write(data) }
                    }
                    val status = conn.responseCode
                    val data =
                        (if (status in 200..299) conn.inputStream else conn.errorStream)?.use {
                            it.readBytes()
                        } ?: byteArrayOf()
                    currentCoroutineContext().ensureActive()
                    if (bearer != token() || credential !== used)
                        throw CancellationException("Device session changed")
                    try {
                        checked(status, data, endpoint, used)
                    } catch (e: NaroHttpError) {
                        val busyRead = method == "GET" && e.relayBusy
                        if (
                            e.status != 503 ||
                                (!e.offline && !busyRead) ||
                                retries >= 2 ||
                                endpoint in setOf("/access", "/logout")
                        )
                            throw e
                        delay(if (retries++ == 0) 700 else 1200)
                        continue
                    }
                    if (
                        endpoint in setOf("/pair", "/pair/complete", "/auth/renew") &&
                            obj(data).optString("status") != "pending"
                    ) {
                        val name = if (link.deviceId.isEmpty()) "narolink" else "naro_device_v2"
                        val cookie =
                            conn.headerFields.entries
                                .filter { it.key.equals("set-cookie", true) }
                                .flatMap { it.value }
                                .flatMap {
                                    runCatching { HttpCookie.parse(it) }.getOrDefault(emptyList())
                                }
                                .firstOrNull {
                                    it.name == name && it.value.isNotEmpty() && it.maxAge != 0L
                                } ?: throw IOException("电脑没有完成配对")
                        val age = cookie.maxAge.takeIf { it > 0 } ?: (30L * 86400)
                        val saved =
                            json(
                                "cookie" to (name + "=" + cookie.value),
                                "expires" to
                                    (System.currentTimeMillis() +
                                        age.coerceAtMost(365L * 86400) * 1000),
                            )
                        if (!vault.replaceCookie(address, used, saved))
                            throw CancellationException("Device session changed")
                    }
                    return@withContext data
                } finally {
                    conn.disconnect()
                }
            }
            @Suppress("UNREACHABLE_CODE") byteArrayOf()
        }

    suspend fun bytes(path: String): ByteArray = response("GET", path, null)

    suspend fun request(method: String, path: String, body: JSONObject? = null): JSONObject =
        obj(response(method, path, body))

    suspend fun get(path: String): JSONObject = request("GET", path)

    suspend fun post(path: String, body: JSONObject = JSONObject()): JSONObject =
        request("POST", path, body)

    suspend fun patch(path: String, body: JSONObject = JSONObject()): JSONObject =
        request("PATCH", path, body)

    suspend fun delete(path: String): JSONObject = request("DELETE", path)

    private val usageRequestScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val usageRequests = mutableMapOf<Pair<String, String>, Deferred<UsageSnapshot>>()

    internal fun cachedUsageReports(scope: String) = vault.usageReports(address, scope)

    internal suspend fun loadUsageReport(path: String, scope: String): UsageSnapshot {
        currentCoroutineContext().ensureActive()
        val key = scope to path
        // A lifecycle change cancels the view's wait, not the shared one-shot request.
        val pending = synchronized(usageRequests) {
            usageRequests[key] ?: usageRequestScope.async(start = CoroutineStart.LAZY) {
                val report = get(path)
                if (!UsageSnapshot.valid(path, report))
                    throw IOException("电脑端返回的数据无效，请更新目标电脑上的 Naro。")
                val snapshot = UsageSnapshot(report, System.currentTimeMillis())
                if (!vault.rememberUsageReport(address, scope, path, snapshot))
                    throw CancellationException("Device session changed")
                snapshot
            }.also { task ->
                usageRequests[key] = task
                task.invokeOnCompletion {
                    synchronized(usageRequests) {
                        if (usageRequests[key] === task) usageRequests.remove(key)
                    }
                }
            }
        }
        return pending.await()
    }

    internal fun forgetUsageReports(scope: String) = vault.forgetUsageReports(scope)

    internal fun invalidateCodexQuota(scope: String): UsageSnapshot? {
        synchronized(usageRequests) {
            usageRequests.remove(scope to "/api/quotas/codex")?.cancel()
        }
        return vault.invalidateCodexQuota(address, scope)
    }

    fun events(path: String): Flow<JSONObject> = callbackFlow {
        val used = credential
        val bearer = token()
        val conn = open("GET", path, used, bearer)
        val producer =
            launch(Dispatchers.IO) {
                try {
                    conn.setRequestProperty("Accept", "text/event-stream")
                    conn.readTimeout = 25000
                    val status = conn.responseCode
                    if (status !in 200..299)
                        checked(
                            status,
                            conn.errorStream?.use { it.readBytes() } ?: byteArrayOf(),
                            path,
                            used,
                        )
                    if (conn.contentType?.substringBefore(';') != "text/event-stream")
                        throw IOException("无法读取实时回复")
                    conn.inputStream.bufferedReader(Charsets.UTF_8).use { reader ->
                        var name = "message"
                        var id: String? = null
                        val lines = mutableListOf<String>()
                        while (true) {
                            currentCoroutineContext().ensureActive()
                            val line = reader.readLine() ?: break
                            if (credential !== used || bearer != token())
                                throw CancellationException("Device session changed")
                            if (line.isEmpty()) {
                                if (lines.isNotEmpty())
                                    send(
                                        json(
                                            "event" to name,
                                            "data" to
                                                JSONTokener(lines.joinToString("\n")).nextValue(),
                                            "id" to id,
                                        )
                                    )
                                name = "message"
                                lines.clear()
                            } else {
                                val value = line.substringAfter(':', "").removePrefix(" ")
                                when (line.substringBefore(':')) {
                                    "event" -> name = value.ifEmpty { "message" }
                                    "id" -> if ('\u0000' !in value) id = value
                                    "data" -> lines.add(value)
                                }
                            }
                        }
                    }
                    close()
                } catch (e: CancellationException) {
                    close(e)
                    throw e
                } catch (e: Exception) {
                    close(e)
                } finally {
                    conn.disconnect()
                }
            }
        awaitClose {
            producer.cancel()
            // Android's disconnect may perform blocking socket I/O.
            if (!producer.isCompleted) Thread { conn.disconnect() }.start()
        }
    }
}
