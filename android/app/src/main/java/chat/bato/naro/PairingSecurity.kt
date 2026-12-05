package chat.bato.naro

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.net.URI
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.json.JSONObject

internal fun url64(bytes: ByteArray): String =
    Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)

internal fun sha256(bytes: ByteArray): ByteArray =
    MessageDigest.getInstance("SHA-256").digest(bytes)

internal fun randomToken(): String = url64(ByteArray(36).also { SecureRandom().nextBytes(it) })

internal fun json(vararg pairs: Pair<String, Any?>) =
    JSONObject().apply { pairs.forEach { (k, v) -> put(k, v) } }

internal data class PairingLink(
    val address: String,
    val origin: String,
    val deviceId: String,
    val code: String?,
    val inviteId: String?,
    val secret: String?,
) {
    companion object {
        fun parse(input: String): PairingLink? =
            runCatching {
                    val u = URI(input.trim())
                    val host = u.host?.lowercase() ?: return null
                    val scheme = u.scheme?.lowercase()
                    val loopback = host in setOf("127.0.0.1", "[::1]", "::1")
                    if (
                        u.rawUserInfo != null ||
                            u.rawQuery != null ||
                            u.port !in -1..65535 ||
                            u.port == 0 ||
                            !(scheme == "https" || (loopback && scheme == "http"))
                    )
                        return null
                    val port =
                        u.port.takeUnless {
                            it == 443 && scheme == "https" || it == 80 && scheme == "http"
                        } ?: -1
                    val origin = URI(scheme, null, host, port, null, null, null).toASCIIString()
                    val path =
                        u.rawPath
                            .orEmpty()
                            .ifEmpty { "/" }
                            .let { if (it.endsWith('/')) it else "$it/" }
                    if (path != "/" && !Regex("/devices/[a-f0-9]{32}/").matches(path)) return null
                    val id = path.removeSuffix("/").substringAfterLast('/')
                    var code: String? = null
                    var invite: String? = null
                    var secret: String? = null
                    u.rawFragment?.let {
                        if (loopback && id.isEmpty() && it.matches(Regex("pair=[0-9]{8}")))
                            code = it.substringAfter('=')
                        else {
                            val m =
                                Regex("invite=v2\\.([a-f0-9]{32})\\.([A-Za-z0-9_-]{32,})")
                                    .matchEntire(it) ?: return null
                            if (id.isEmpty()) return null
                            invite = m.groupValues[1]
                            secret = m.groupValues[2]
                        }
                    }
                    PairingLink(origin + path, origin, id, code, invite, secret)
                }
                .getOrNull()
    }
}

internal fun deviceScope(address: String, cookie: String) =
    url64(sha256((address + "\u0000" + cookie).toByteArray()))

/**
 * The encrypted contents and their device-specific Android Keystore key are both needed to restore
 * a session.
 */
internal class PairingVault(private val context: Context) {
    private val prefs = context.getSharedPreferences("naro.pairing", Context.MODE_PRIVATE)
    internal val sidebarPins = context.getSharedPreferences("naro.sidebar-pins.v1", Context.MODE_PRIVATE)
    private val usagePrefs = context.getSharedPreferences("naro.usage-reports.v1", Context.MODE_PRIVATE)
    private val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    private val cachedCookies = mutableMapOf<String, JSONObject?>()

    @Synchronized
    fun cookie(address: String): JSONObject? {
        val k = "cookie:$address"
        if (!cachedCookies.containsKey(k)) cachedCookies[k] = read(k)
        val saved = cachedCookies[k] ?: return null
        if (saved.optLong("expires") > System.currentTimeMillis()) return saved
        write(k, null)
        return null
    }

    /** Responses for an old credential must never replace or revoke its successor. */
    @Synchronized
    fun replaceCookie(address: String, expected: JSONObject?, replacement: JSONObject?): Boolean {
        if (cookie(address) !== expected) return false
        write("cookie:$address", replacement)
        return true
    }

    private fun currentScope(address: String): String? =
        cookie(address)?.optString("cookie")?.let { deviceScope(address, it) }

    private fun savedUsage(scope: String): JSONObject =
        runCatching { JSONObject(usagePrefs.getString(scope, "{}") ?: "{}") }
            .getOrDefault(JSONObject())

    @Synchronized
    fun usageReports(address: String, scope: String): Map<String, UsageSnapshot> {
        if (currentScope(address) != scope) return emptyMap()
        val saved = savedUsage(scope)
        return UsageSnapshot.endpoints.mapNotNull { path ->
            val entry = saved.optJSONObject(path) ?: return@mapNotNull null
            val report = entry.optJSONObject("report") ?: return@mapNotNull null
            if (!UsageSnapshot.valid(path, report)) return@mapNotNull null
            path to UsageSnapshot(report, entry.optLong("updated"))
        }.toMap()
    }

    @Synchronized
    fun rememberUsageReport(address: String, scope: String, path: String, snapshot: UsageSnapshot): Boolean {
        if (currentScope(address) != scope) return false
        val saved = savedUsage(scope).put(path, json("report" to snapshot.report, "updated" to snapshot.updated))
        usagePrefs.edit().putString(scope, saved.toString()).apply()
        return true
    }

    @Synchronized
    fun invalidateCodexQuota(address: String, scope: String): UsageSnapshot? {
        val path = "/api/quotas/codex"
        val entry = usageReports(address, scope)[path] ?: return null
        val outdated = UsageSnapshot(entry.report.apply { remove("reset_credits") }, updated = entry.updated)
        rememberUsageReport(address, scope, path, outdated)
        return outdated
    }

    @Synchronized
    fun forgetUsageReports(scope: String) {
        usagePrefs.edit().remove(scope).apply()
    }

    private fun aes(): SecretKey {
        val alias = "naro.android.credentials.v1"
        return store.getKey(alias, null) as? SecretKey
            ?: KeyGenerator.getInstance("AES", "AndroidKeyStore").run {
                init(
                    KeyGenParameterSpec.Builder(
                            alias,
                            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
                        )
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .build()
                )
                generateKey()
            }
    }

    @Synchronized
    fun read(key: String): JSONObject? {
        val raw = prefs.getString(key, null) ?: return null
        return runCatching {
                val parts = raw.split('.', limit = 2)
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(
                    Cipher.DECRYPT_MODE,
                    aes(),
                    GCMParameterSpec(128, Base64.decode(parts[0], Base64.URL_SAFE)),
                )
                cipher.updateAAD(key.toByteArray())
                JSONObject(
                    String(cipher.doFinal(Base64.decode(parts[1], Base64.URL_SAFE)), Charsets.UTF_8)
                )
            }
            .getOrNull()
    }

    @Synchronized
    fun write(key: String, value: JSONObject?) {
        val encrypted =
            value?.let {
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.ENCRYPT_MODE, aes())
                cipher.updateAAD(key.toByteArray())
                url64(cipher.iv) + "." + url64(cipher.doFinal(it.toString().toByteArray()))
            }
        if (key.startsWith("cookie:")) {
            val address = key.removePrefix("cookie:")
            val old = if (cachedCookies.containsKey(key)) cachedCookies[key] else read(key)
            val previous = old?.optString("cookie").orEmpty()
            if (previous.isNotEmpty() && previous != value?.optString("cookie")) {
                val scope = deviceScope(address, previous)
                forgetUsageReports(scope)
                val cache = java.io.File(context.cacheDir, "naro-device/$scope")
                if (cache.exists()) cache.deleteRecursively()
                val chat = context.getSharedPreferences("naro-chat", Context.MODE_PRIVATE)
                chat
                    .edit()
                    .apply {
                        chat.all.keys.filter { it.startsWith("$scope.") }.forEach { remove(it) }
                    }
                    .apply()
            }
            cachedCookies[key] = value
        }
        prefs
            .edit()
            .apply { if (encrypted == null) remove(key) else putString(key, encrypted) }
            .apply()
    }

    private val signingAlias = "naro.android.client.p256"

    @Synchronized
    fun publicPoint(): ByteArray {
        if (!store.containsAlias(signingAlias)) {
            KeyPairGenerator.getInstance("EC", "AndroidKeyStore")
                .apply {
                    initialize(
                        KeyGenParameterSpec.Builder(signingAlias, KeyProperties.PURPOSE_SIGN)
                            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                            .setDigests(KeyProperties.DIGEST_SHA256)
                            .build()
                    )
                }
                .generateKeyPair()
        }
        val w = (store.getCertificate(signingAlias).publicKey as ECPublicKey).w
        fun fixed(bytes: ByteArray): ByteArray {
            val magnitude = bytes.takeLast(32).toByteArray()
            return ByteArray(32 - magnitude.size) + magnitude
        }
        return byteArrayOf(4) + fixed(w.affineX.toByteArray()) + fixed(w.affineY.toByteArray())
    }

    @Synchronized
    fun sign(message: ByteArray): String {
        publicPoint()
        val key = store.getKey(signingAlias, null) as java.security.PrivateKey
        val der =
            Signature.getInstance("SHA256withECDSA")
                .apply {
                    initSign(key)
                    update(message)
                }
                .sign()
        // JCA emits ASN.1 DER, the Naro v2 protocol carries the two unsigned 32-byte integers.
        check(der[0] == 0x30.toByte() && der[2] == 2.toByte())
        fun integer(at: Int): ByteArray {
            check(der[at] == 2.toByte())
            val n = der[at + 1].toInt() and 255
            val bytes = der.copyOfRange(at + 2, at + 2 + n).takeLast(32).toByteArray()
            return ByteArray(32 - bytes.size) + bytes
        }
        return url64(integer(2) + integer(4 + (der[3].toInt() and 255)))
    }
}
