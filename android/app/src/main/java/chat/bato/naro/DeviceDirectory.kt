package chat.bato.naro

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

data class DeviceRow(val address: String, val name: String, val online: Boolean = false, val owned: Boolean = true)

internal val providerNames =
    linkedMapOf("google" to "Google", "github" to "GitHub", "apple" to "Apple", "x" to "X")

class DeviceDirectory(context: Context) {
    private val app = context.applicationContext
    private val prefs = app.getSharedPreferences("naro.directory", Context.MODE_PRIVATE)
    private val vault = PairingVault(app)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var pairingJob: Job? = null
    private var authJob: Job? = null
    private var refreshJob: Job? = null
    private var account by mutableStateOf(vault.read("account"))
    var client by mutableStateOf<NaroApi?>(null)
        private set

    val loggedIn
        get() = account != null

    val loginProvider
        get() = account?.optString("provider").orEmpty()

    var relay by
        mutableStateOf(
            account?.optString("relay")
                ?: prefs.getString("relay", null)
                ?: "https://relay.naro.chat"
        )
        private set

    var providers by mutableStateOf<List<String>?>(null)
        private set

    var supportsLinking by mutableStateOf(false)
        private set

    var linkedProviders by mutableStateOf(setOfNotNull(account?.optString("provider")))
        private set

    var providerError by mutableStateOf(false)
        private set

    var cloudError by mutableStateOf(false)
        private set

    var refreshing by mutableStateOf(false)
        private set

    var connecting by mutableStateOf(false)
        private set

    var awaitingBrowser by mutableStateOf(false)
        private set

    var authBusy by mutableStateOf(false)
        private set

    var issue by mutableStateOf("")
        private set

    var verificationCode by mutableStateOf<String?>(null)
        private set

    private var cloud by mutableStateOf(emptyList<DeviceRow>())
    val computerCount
        get() = cloud.size

    private var saved by mutableStateOf(readSaved())
    val devices
        get() = (cloud + saved.filter { allowedAccount(it.address) }).distinctBy { it.address }

    private fun allowedAccount(address: String): Boolean {
        val parsed = PairingLink.parse(address) ?: return false
        return parsed.deviceId.isEmpty() ||
            (account?.optString("relay") == parsed.origin &&
                prefs.getString("owner:$address", "") == account?.optString("user_id"))
    }

    init {
        val address = prefs.getString("selected", null)
        val selected = address?.let { PairingLink.parse(it) }
        if (selected != null && allowedAccount(selected.address)) {
            client = api(selected).takeIf { it.paired }
        }
    }

    private fun readSaved(): List<DeviceRow> {
        val array =
            runCatching { JSONArray(prefs.getString("devices", "[]")) }.getOrDefault(JSONArray())
        return (0 until array.length()).mapNotNull { i ->
            val row = array.optJSONObject(i) ?: return@mapNotNull null
            val link = PairingLink.parse(row.optString("address")) ?: return@mapNotNull null
            DeviceRow(link.address, row.optString("name"), owned = row.optBoolean("owned", true))
        }
    }

    private fun persist() {
        val array = JSONArray()
        saved.forEach { array.put(json("address" to it.address, "name" to it.name, "owned" to it.owned)) }
        prefs.edit().putString("devices", array.toString()).apply()
    }

    private fun api(link: PairingLink): NaroApi {
        // Capture the account for this origin once. A previous device cannot acquire a subsequent
        // login.
        val session = account?.takeIf { it.optString("relay") == link.origin }
        return NaroApi(link, vault, { session?.takeIf { it === account }?.optString("token") }) {
            rejected ->
            scope.launch {
                if (client?.address == rejected.address && client?.paired == false) {
                    client = null
                    prefs.edit().remove("selected").apply()
                }
            }
        }
    }

    internal fun referenceDevices(destination: NaroApi): List<DeviceRow> {
        val current = devices.find { it.address == destination.address } ?: DeviceRow(destination.address, "")
        val relay = PairingLink.parse(destination.address)?.takeIf { it.deviceId.isNotEmpty() }?.origin
            ?: return listOf(current)
        return listOf(current) + devices.filter { device ->
            val link = PairingLink.parse(device.address)
            device.address != current.address && link != null && link.origin == relay && link.deviceId.isNotEmpty() &&
                allowedAccount(device.address) &&
                (prefs.getString("client:${device.address}", null) != null || api(link).paired)
        }
    }

    internal suspend fun requestReference(
        address: String,
        path: String,
        body: JSONObject? = null,
    ): Pair<NaroApi, JSONObject> {
        val current = client ?: throw IOException("请先连接来源设备。")
        suspend fun read(target: NaroApi) = if (body == null) target.get(path) else target.post(path, body)
        if (current.address == address) return current to read(current)
        val session = account ?: throw IOException("请先连接来源设备。")
        val link = PairingLink.parse(address)?.takeIf { referenceDevices(current).any { row -> row.address == address } }
            ?: throw IOException("请先连接来源设备。")
        val target = api(link)
        val response = try {
            read(target)
        } catch (error: NaroHttpError) {
            if (error.status != 401 && (error.status != 404 || target.paired)) throw error
            val clientId = prefs.getString("client:$address", null) ?: throw error
            renewAuthorized(target, link, clientId)
            read(target)
        }
        currentCoroutineContext().ensureActive()
        if (account !== session || client !== current) throw CancellationException()
        return target to response
    }

    private fun relayApi(origin: String, auth: JSONObject? = null) =
        NaroApi(
            requireNotNull(PairingLink.parse(origin)),
            vault,
            { auth?.optString("token") },
            usePairing = false,
        )

    private fun normalizedRelay(): String {
        val link = PairingLink.parse(relay)
        require(
            link != null && link.deviceId.isEmpty() && link.code == null && link.inviteId == null
        ) {
            "请输入有效的中继 HTTPS 地址。"
        }
        return link.origin
    }

    fun editRelay(value: String) {
        if (account != null || relay == value) return
        cancelAuth()
        relay = value
        providers = null
        supportsLinking = false
        providerError = false
        issue = ""
    }

    suspend fun loadProviders() {
        val original = relay
        val origin = runCatching { normalizedRelay() }.getOrNull()
        if (origin == null) {
            providerError = original.isNotBlank()
            return
        }
        try {
            val data = relayApi(origin).get("/auth/providers")
            if (relay != original) return
            val rows = data.getJSONArray("providers")
            providers =
                (0 until rows.length())
                    .mapNotNull { rows.optJSONObject(it) }
                    .filter { it.optBoolean("configured") }
                    .map { it.optString("id") }
                    .filter { it in providerNames }
            supportsLinking = data.optBoolean("account_linking")
            providerError = false
            prefs.edit().putString("relay", origin).apply()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            if (relay == original) {
                providers = null
                providerError = true
            }
        }
    }

    fun authorize(provider: String, linking: Boolean = false) {
        if (authBusy || provider !in providers.orEmpty()) return
        val existing = if (linking) account ?: return else null
        if (linking && !supportsLinking) return
        issue = ""
        authBusy = true
        authJob =
            scope.launch {
                try {
                    val origin = normalizedRelay()
                    val verifier = randomToken()
                    val start =
                        relayApi(origin, existing)
                            .post(
                                if (linking) "/account/link/native/start" else "/auth/native/start",
                                json(
                                    "provider" to provider,
                                    "client_type" to "android",
                                    "callback_url" to "naro://auth-callback",
                                    "code_challenge" to url64(sha256(verifier.toByteArray())),
                                ),
                            )
                    val uri = Uri.parse(start.getString("auth_url"))
                    require(
                        uri.scheme == "https" ||
                            (uri.scheme == "http" && uri.host in setOf("127.0.0.1", "[::1]", "::1"))
                    ) {
                        "无法启动第三方登录。"
                    }
                    vault.write(
                        "auth",
                        json(
                            "origin" to origin,
                            "provider" to provider,
                            "verifier" to verifier,
                            "poll_id" to start.getString("poll_id"),
                            "user" to existing?.optString("user_id"),
                            "expires" to System.currentTimeMillis() + 600000,
                        ),
                    )
                    awaitingBrowser = true
                    app.startActivity(
                        Intent(Intent.ACTION_VIEW, uri)
                            .addCategory(Intent.CATEGORY_BROWSABLE)
                            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    )
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    issue = e.localizedMessage.orEmpty()
                    cancelAuth()
                }
            }
    }

    fun cancelAuth() {
        awaitingBrowser = false
        authJob?.cancel()
        authJob = null
        authBusy = false
        vault.write("auth", null)
    }

    fun handleUri(uri: Uri) {
        if (
            uri.scheme != "naro" ||
                uri.host != "auth-callback" ||
                uri.path.orEmpty() !in listOf("", "/")
        )
            return
        val state = vault.read("auth") ?: return
        // A browser tab from an earlier attempt can return after the user starts a new login.
        if (uri.getQueryParameter("poll_id") != state.optString("poll_id")) return
        awaitingBrowser = false
        // Consume once, including after Android has recreated the process in the browser.
        vault.write("auth", null)
        authJob?.cancel()
        authJob =
            scope.launch {
                authBusy = true
                try {
                    val origin = state.getString("origin")
                    val provider = state.getString("provider")
                    val existing = account
                    require(
                        state.getLong("expires") >= System.currentTimeMillis() &&
                            existing?.optString("user_id").orEmpty() == state.optString("user")
                    ) {
                        "登录校验失败。"
                    }
                    uri.getQueryParameter("error")?.let { throw IOException(it) }
                    val code = uri.getQueryParameter("code")
                    require(!code.isNullOrBlank()) { "登录未完成，请重试。" }
                    val result =
                        relayApi(origin, existing)
                            .post(
                                "/auth/native/exchange",
                                json(
                                    "code" to code,
                                    "poll_id" to state.getString("poll_id"),
                                    "code_verifier" to state.getString("verifier"),
                                ),
                            )
                    require(account === existing) { "登录校验失败。" }
                    if (existing != null) {
                        require(
                            result.optString("user_id") == existing.getString("user_id") &&
                                result.optString("provider") == provider &&
                                result.optString("status") == "linked"
                        ) {
                            "账号绑定失败，请重试。"
                        }
                        linkedProviders = linkedProviders + provider
                    } else {
                        val session =
                            json(
                                "relay" to origin,
                                "user_id" to result.getString("user_id"),
                                "token" to result.getString("session_token"),
                                "provider" to result.optString("provider", provider),
                            )
                        vault.write("account", session)
                        account = session
                        relay = origin
                        linkedProviders = setOf(session.getString("provider"))
                        prefs.edit().putString("relay", origin).apply()
                    }
                    refresh()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    issue = e.localizedMessage.orEmpty()
                } finally {
                    authBusy = false
                }
            }
    }

    fun refresh() {
        val current = account ?: return
        if (refreshJob?.isActive == true) return
        refreshJob =
            scope.launch {
                refreshing = true
                try {
                    val origin = current.getString("relay")
                    val result = relayApi(origin, current).get("/account")
                    val list = result.getJSONArray("devices")
                    if (account !== current) return@launch
                    cloud =
                        (0 until list.length()).mapNotNull { i ->
                            val row = list.optJSONObject(i) ?: return@mapNotNull null
                            val link =
                                PairingLink.parse(row.optString("device_url"))
                                    ?: return@mapNotNull null
                            if (link.origin != origin || link.deviceId != row.optString("id"))
                                return@mapNotNull null
                            DeviceRow(
                                link.address,
                                row.optString("name", link.deviceId.take(6)),
                                row.optBoolean("online"),
                            )
                        }
                    val listProviders = result.optJSONArray("providers")
                    linkedProviders =
                        setOf(current.getString("provider")) +
                            (0 until (listProviders?.length() ?: 0)).map {
                                listProviders!!.getString(it)
                            }
                    cloudError = false
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    if (account === current) {
                        if (e is NaroHttpError && e.status == 401) clearAccount()
                        else cloudError = true
                    }
                } finally {
                    refreshing = false
                }
            }
    }

    fun onResume() {
        if (
            awaitingBrowser &&
                (vault.read("auth")?.optLong("expires") ?: 0) < System.currentTimeMillis()
        )
            cancelAuth()
        refresh()
        val active = client ?: return
        if (!active.paired) {
            client = null
            prefs.edit().remove("selected").apply()
            return
        }
        scope.launch {
            try {
                val info = active.get("/access")
                if (client !== active) return@launch
                val online = info.optBoolean("online", true)
                val name = deviceName(active, info)
                if (client !== active) return@launch
                val renamed = name.isNotBlank() && saved.any { it.address == active.address && it.name != name }
                saved = saved.map {
                    if (it.address == active.address) it.copy(name = name.ifBlank { it.name }, online = online) else it
                }
                if (renamed) persist()
                if (online && info.has("paired") && !info.optBoolean("paired")) {
                    active.forget()
                    client = null
                    prefs.edit().remove("selected").apply()
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                if (client === active)
                    saved =
                        saved.map {
                            if (it.address == active.address) it.copy(online = false) else it
                        }
            }
        }
    }

    private suspend fun deviceName(api: NaroApi, access: JSONObject): String {
        val name = access.optString("name")
        if (name.isNotBlank() || !api.paired || !access.optBoolean("paired", true) ||
            PairingLink.parse(api.address)?.deviceId != "") return name
        return try {
            api.get("/local/remote/status").optString("device_name")
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            ""
        }
    }

    private fun choose(api: NaroApi, name: String, id: String? = null, owned: Boolean = true) {
        require(api.paired) { "电脑没有完成配对" }
        val address = api.address
        val label =
            name.ifBlank {
                devices.find { it.address == address }?.name ?: Uri.parse(address).host.orEmpty()
            }
        val selected = DeviceRow(address, label, true, owned)
        if (!owned) cloud = cloud.filterNot { it.address == address }
        saved = if (saved.any { it.address == address }) {
            saved.map { if (it.address == address) selected else it }
        } else saved + selected
        persist()
        val editor = prefs.edit().putString("selected", address)
        if (id != null) editor.putString("client:$address", id)
        account?.optString("user_id")?.let { editor.putString("owner:$address", it) }
        editor.apply()
        client = api
    }

    fun connect(input: String, onConnected: () -> Unit = {}) {
        if (connecting) return
        val link = PairingLink.parse(input)
        if (link == null) {
            issue = "请粘贴目标电脑「添加设备」生成的完整邀请链接。"
            return
        }
        issue = ""
        connecting = true
        pairingJob =
            scope.launch {
                try {
                    connect(link)
                    onConnected()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    issue = e.localizedMessage.orEmpty()
                } finally {
                    connecting = false
                    verificationCode = null
                }
            }
    }

    private suspend fun connect(link: PairingLink) {
        val api = api(link)
        if (link.deviceId.isEmpty()) {
            val response =
                if (link.code != null) api.post("/pair", json("code" to link.code))
                else api.get("/access")
            require(api.paired && response.optBoolean("paired", true)) { "请输入电脑端显示的 8 位配对码。" }
            choose(api, deviceName(api, response))
            return
        }
        val session = account
        require(session?.optString("relay") == link.origin) { "请先登录目标电脑所属中继的 Naro 账号。" }
        val known = devices.find { it.address == link.address }
        val name = known?.name.orEmpty()
        if (link.inviteId == null) {
            val access = try {
                api.get("/access")
            } catch (error: NaroHttpError) {
                if (error.status != 404 || known?.owned != false) throw error
                null // A saved shared computer may need renewal before /access is available.
            }
            cloud =
                cloud.map {
                    if (it.address == link.address && access != null) it.copy(online = access.optBoolean("online"))
                    else it
                }
            require(access?.optBoolean("online") != false) { "目标电脑未连接，请在目标电脑上打开 Naro。" }
            if (api.paired && access != null && access.optBoolean("paired")) {
                try {
                    api.get("/activity")
                    choose(api, access.optString("name", name), owned = access.optBoolean("owned", known?.owned ?: true))
                    return
                } catch (e: NaroHttpError) {
                    if (e.status != 401) throw e
                }
            }
            val clientId = prefs.getString("client:${link.address}", null)
            if (clientId != null && allowedAccount(link.address)) {
                try {
                    val res = renewAuthorized(api, link, clientId)
                    choose(api, res.optString("name", name), clientId, res.optBoolean("owned", known?.owned ?: true))
                    return
                } catch (e: NaroHttpError) {
                    if (
                        e.status != 401 ||
                            e.code !in
                                setOf("device_revoked", "pairing_required", "invalid_signature")
                    )
                        throw e
                    prefs.edit().remove("client:${link.address}").apply()
                }
            }
            require(known?.owned != false) { "请粘贴目标电脑「添加设备」生成的完整邀请链接。" }
        }
        val invite = link.inviteId.orEmpty()
        val secret = link.secret.orEmpty()
        val point = vault.publicPoint()
        val challenge =
            api.post(
                "/pair/challenge",
                json(
                    "invite_id" to invite,
                    "invite_secret" to secret,
                    "client_name" to Build.MODEL,
                    "client_type" to "android",
                    "public_key_alg" to "p256",
                    "public_key" to url64(point),
                ),
            )
        val requestId = challenge.getString("request_id")
        require(challenge.getString("device_id") == link.deviceId) { "目标电脑返回的配对挑战无效。" }
        val proof =
            vault.sign(
                "naro-pair-v2\u0000${link.deviceId}\u0000$invite\u0000${challenge.getString("challenge_nonce")}\u0000"
                    .toByteArray() + point
            )
        val pending =
            api.post(
                "/pair/request",
                json(
                    "request_id" to requestId,
                    "invite_id" to invite,
                    "invite_secret" to secret,
                    "signature" to proof,
                ),
            )
        verificationCode = pending.getString("verification_code")
        val deadline = android.os.SystemClock.elapsedRealtime() + 130000
        while (android.os.SystemClock.elapsedRealtime() < deadline) {
            delay(1100)
            val timestamp = System.currentTimeMillis() / 1000
            val signature =
                vault.sign("naro-pair-complete-v2\u0000$requestId\u0000$timestamp".toByteArray())
            val result =
                api.post(
                    "/pair/complete",
                    json(
                        "request_id" to requestId,
                        "timestamp" to timestamp,
                        "signature" to signature,
                    ),
                )
            if (result.optString("status") == "pending") continue
            currentCoroutineContext().ensureActive()
            require(account === session) { "登录校验失败。" }
            choose(api, result.optString("name", name), result.getString("client_id"), result.optBoolean("owned", true))
            return
        }
        throw IOException("等待目标电脑确认超时，请重试。")
    }

    fun cancelPairing() {
        pairingJob?.cancel()
    }

    private suspend fun renewAuthorized(api: NaroApi, link: PairingLink, clientId: String): JSONObject {
        val challenge = api.post("/auth/renew/challenge", json("client_id" to clientId))
        val nonce = challenge.getString("challenge_nonce")
        val proof = vault.sign("naro-renew-v2\u0000${link.deviceId}\u0000$clientId\u0000$nonce".toByteArray())
        return api.post(
            "/auth/renew",
            json(
                "client_id" to clientId,
                "challenge_id" to challenge.getString("challenge_id"),
                "signature" to proof,
            ),
        )
    }

    fun disconnect(onDone: () -> Unit = {}) {
        val current = client ?: return
        if (connecting) return
        connecting = true
        pairingJob =
            scope.launch {
                try {
                    try {
                        current.post("/logout")
                    } catch (e: NaroHttpError) {
                        if (e.status != 401 && e.status != 404) throw e
                    }
                    current.forget()
                    prefs.edit().remove("client:${current.address}").remove("selected").apply()
                    saved = saved.filter { it.address != current.address }
                    persist()
                    client = null
                    onDone()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    issue = e.localizedMessage.orEmpty()
                } finally {
                    connecting = false
                }
            }
    }

    private fun clearAccount(deleted: Boolean = false) {
        val previous = account ?: return
        cancelPairing()
        cancelAuth()
        val user = previous.optString("user_id")
        val relayOrigin = previous.getString("relay")
        val removed =
            saved.filter {
                val link = PairingLink.parse(it.address)
                link != null &&
                    link.deviceId.isNotEmpty() &&
                    link.origin == relayOrigin &&
                    prefs.getString("owner:${it.address}", null) == user
            }
        for (row in removed) {
            vault.write("cookie:${row.address}", null)
            if (deleted)
                prefs.edit().remove("owner:${row.address}").remove("client:${row.address}").apply()
        }
        if (client?.address in removed.map { it.address }) {
            client?.forget()
            client = null
            prefs.edit().remove("selected").apply()
        }
        // Sign out revokes the bearer and cookies, while the computer's approval of this key
        // remains valid for its original relay and owner. Account deletion also drops renewal IDs.
        saved =
            if (deleted) saved - removed.toSet()
            else saved.map { if (it in removed) it.copy(online = false) else it }
        persist()
        vault.write("account", null)
        account = null
        linkedProviders = emptySet()
        cloud = emptyList()
        issue = ""
        cloudError = false
    }

    fun endAccount(delete: Boolean) {
        val existing = account ?: return
        if (authBusy) return
        authBusy = true
        authJob =
            scope.launch {
                try {
                    val api = relayApi(existing.getString("relay"), existing)
                    if (delete) api.post("/account/delete", json("confirm" to true))
                    else
                        try {
                            api.post("/auth/logout")
                        } catch (_: IOException) {
                            /* Local logout also works offline. */
                        }
                    if (account === existing) clearAccount(deleted = delete)
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    issue = e.localizedMessage.orEmpty()
                } finally {
                    authBusy = false
                }
            }
    }

    fun clientForScope(scope: String): NaroApi? {
        client
            ?.takeIf { it.paired && it.cacheScope == scope }
            ?.let {
                return it
            }
        for (row in saved) {
            if (!allowedAccount(row.address)) continue
            val link = PairingLink.parse(row.address) ?: continue
            val candidate = api(link)
            if (candidate.paired && candidate.cacheScope == scope) return candidate
        }
        return null
    }

    fun selectClient(api: NaroApi) {
        val verified = clientForScope(api.cacheScope) ?: return
        if (client?.cacheScope != verified.cacheScope)
            choose(verified, devices.find { it.address == verified.address }?.name.orEmpty())
    }

    fun close() {
        scope.cancel()
    }
}
