package chat.bato.naro

import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.net.Uri
import android.util.Base64
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.Closeable
import java.math.BigInteger
import java.net.InetAddress
import java.net.ServerSocket
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.util.UUID
import kotlin.concurrent.thread
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class DevicePairingTest {
    @Test
    fun oauthAndRemotePairingSurviveRestartAndRespectRevocation(): Unit = runBlocking {
        val base = InstrumentationRegistry.getInstrumentation().targetContext
        val storage = "qa." + UUID.randomUUID()
        var authorizationPage: Uri? = null
        val isolated =
            object : ContextWrapper(base) {
                override fun getApplicationContext(): Context = this

                override fun getSharedPreferences(name: String, mode: Int) =
                    base.getSharedPreferences(storage + name, mode)

                override fun startActivity(intent: Intent) {
                    authorizationPage = intent.data
                }
            }
        val server = PairingFixture()
        var directory: DeviceDirectory? = null
        try {
            withContext(Dispatchers.Main) {
                val first = DeviceDirectory(isolated)
                directory = first
                first.editRelay(server.origin)
                first.loadProviders()
                assertEquals(listOf("github"), first.providers)
                first.authorize("github")
                waitFor { authorizationPage != null }
                assertEquals(server.origin + "/authorize", authorizationPage.toString())
                first.close()
                val second = DeviceDirectory(isolated)
                directory = second
                second.handleUri(Uri.parse("naro://auth-callback?code=old&poll_id=stale"))
                second.handleUri(
                    Uri.parse("naro://auth-callback?code=remote-approval&poll_id=poll")
                )
                waitFor { second.loggedIn && second.devices.isNotEmpty() }
                assertEquals("Fixture computer", second.devices.single().name)
                second.connect(second.devices.single().address)
                waitFor { second.verificationCode != null || second.issue.isNotEmpty() }
                assertEquals(second.issue, "123456", second.verificationCode)
                waitFor { second.client != null || second.issue.isNotEmpty() }
                assertNotNull(second.issue, second.client)
                val scope = second.client!!.cacheScope
                second.close()
                val restored = DeviceDirectory(isolated)
                directory = restored
                assertEquals(scope, restored.client?.cacheScope)
                assertNotNull(restored.clientForScope(scope))
                assertEquals("fixture", restored.client!!.get("/activity").getString("name"))
                restored.endAccount(false)
                waitFor { !restored.loggedIn }
                assertNull(restored.clientForScope(scope))
                assertTrue(restored.devices.isEmpty())
                restored.loadProviders()
                restored.authorize("github")
                waitFor { restored.awaitingBrowser }
                restored.handleUri(
                    Uri.parse("naro://auth-callback?code=remote-approval&poll_id=poll")
                )
                waitFor { restored.loggedIn && !restored.refreshing }
                restored.connect(restored.devices.single().address)
                waitFor {
                    restored.client != null ||
                        restored.verificationCode != null ||
                        restored.issue.isNotEmpty()
                }
                assertNull(
                    "An approved key should renew without another desktop prompt",
                    restored.verificationCode,
                )
                assertNotNull(restored.issue, restored.client)
                assertTrue(server.renewed)
                val renewedScope = restored.client!!.cacheScope
                assertNotEquals(scope, renewedScope)
                server.revoked = true
                val err =
                    runCatching { restored.client!!.get("/activity") }.exceptionOrNull()
                        as? NaroHttpError
                assertEquals("device_revoked", err?.code)
                waitFor { restored.client == null }
                assertNull(restored.clientForScope(renewedScope))
            }
            server.failure?.let { throw it }
        } finally {
            directory?.close()
            server.close()
            base.deleteSharedPreferences(storage + "naro.directory")
            base.deleteSharedPreferences(storage + "naro.pairing")
        }
    }

    @Test
    fun invitationParserRejectsCredentialsAndOtherDestinations() {
        val id = "0".repeat(32)
        val remote = "https://example.org/devices/$id/"
        assertEquals("https://example.org", PairingLink.parse("https://EXAMPLE.ORG:443/")?.origin)
        assertEquals("01234567", PairingLink.parse("http://127.0.0.1:1421/#pair=01234567")?.code)
        assertEquals(id, PairingLink.parse(remote + "#invite=v2.$id.${"s".repeat(32)}")?.inviteId)
        listOf(
                "https://name:pass@example.org/",
                "http://example.org/",
                "https://example.org:65536/",
                "https://example.org/?x=y",
                remote + "#pair=01234567",
                "https://example.org/devices/../",
                "https://example.org/devices/%2e%2e/",
            )
            .forEach { assertNull(it, PairingLink.parse(it)) }
    }

    private suspend fun waitFor(condition: () -> Boolean) =
        withTimeout(10000) { while (!condition()) delay(25) }
}

private class PairingFixture : Closeable {
    private val socket = ServerSocket(0, 10, InetAddress.getByName("127.0.0.1"))
    val origin = "http://127.0.0.1:" + socket.localPort
    private val device = "f".repeat(32)
    private val prefix = "/devices/$device/api"
    @Volatile var renewed = false
    @Volatile var revoked = false
    @Volatile var failure: Throwable? = null
    private var challenge = ""
    private lateinit var point: ByteArray
    private val worker =
        thread(isDaemon = true, name = "Naro pairing fixture") {
            while (!socket.isClosed) {
                val connection = runCatching { socket.accept() }.getOrNull() ?: break
                connection.use { peer ->
                    val reader = peer.getInputStream().bufferedReader()
                    val request = reader.readLine() ?: return@use
                    val path = request.split(' ')[1]
                    val headers = mutableMapOf<String, String>()
                    while (true) {
                        val line = reader.readLine() ?: break
                        if (line.isEmpty()) break
                        headers[line.substringBefore(':').lowercase()] =
                            line.substringAfter(':').trim()
                    }
                    val chars = CharArray(headers["content-length"]?.toInt() ?: 0)
                    var n = 0
                    while (n < chars.size) {
                        val read = reader.read(chars, n, chars.size - n)
                        if (read < 0) break
                        n += read
                    }
                    val body = if (chars.isEmpty()) JSONObject() else JSONObject(String(chars))
                    var status = 200
                    var cookie = ""
                    val result =
                        try {
                            if (path.startsWith(prefix) || path == "/api/account")
                                assertEquals("Bearer test-account", headers["authorization"])
                            when (path) {
                                "/api/auth/providers" ->
                                    json(
                                        "providers" to
                                            JSONArray()
                                                .put(json("id" to "github", "configured" to true))
                                    )
                                "/api/auth/native/start" -> {
                                    assertEquals(
                                        "naro://auth-callback",
                                        body.getString("callback_url"),
                                    )
                                    assertEquals("android", body.getString("client_type"))
                                    challenge = body.getString("code_challenge")
                                    json("poll_id" to "poll", "auth_url" to "$origin/authorize")
                                }
                                "/api/auth/native/exchange" -> {
                                    assertEquals("remote-approval", body.getString("code"))
                                    assertEquals("poll", body.getString("poll_id"))
                                    assertEquals(
                                        challenge,
                                        url64(sha256(body.getString("code_verifier").toByteArray())),
                                    )
                                    json(
                                        "session_token" to "test-account",
                                        "user_id" to "fixture-owner",
                                        "provider" to "github",
                                    )
                                }
                                "/api/account" ->
                                    json(
                                        "devices" to
                                            JSONArray()
                                                .put(
                                                    json(
                                                        "id" to device,
                                                        "device_url" to "$origin/devices/$device/",
                                                        "name" to "Fixture computer",
                                                        "online" to true,
                                                    )
                                                )
                                    )
                                "$prefix/access" -> json("online" to true, "paired" to false)
                                "$prefix/pair/challenge" -> {
                                    assertEquals("android", body.getString("client_type"))
                                    assertEquals("p256", body.getString("public_key_alg"))
                                    point =
                                        Base64.decode(body.getString("public_key"), Base64.URL_SAFE)
                                    json(
                                        "request_id" to "r",
                                        "device_id" to device,
                                        "challenge_nonce" to "nonce",
                                    )
                                }
                                "$prefix/pair/request" -> {
                                    verify(
                                        body,
                                        "naro-pair-v2\u0000$device\u0000\u0000nonce\u0000"
                                            .toByteArray() + point,
                                    )
                                    json("verification_code" to "123456")
                                }
                                "$prefix/pair/complete" -> {
                                    verify(
                                        body,
                                        "naro-pair-complete-v2\u0000r\u0000${body.getLong("timestamp")}"
                                            .toByteArray(),
                                    )
                                    cookie =
                                        "Set-Cookie: naro_device_v2=secret; Max-Age=1800; Path=/devices/$device/; HttpOnly\r\n"
                                    json("client_id" to "client")
                                }
                                "/api/auth/logout" -> {
                                    assertEquals("Bearer test-account", headers["authorization"])
                                    json("ok" to true)
                                }
                                "$prefix/auth/renew/challenge" -> {
                                    assertEquals("client", body.getString("client_id"))
                                    json("challenge_id" to "renew", "challenge_nonce" to "nonce-2")
                                }
                                "$prefix/auth/renew" -> {
                                    verify(
                                        body,
                                        "naro-renew-v2\u0000$device\u0000client\u0000nonce-2"
                                            .toByteArray(),
                                    )
                                    renewed = true
                                    cookie =
                                        "Set-Cookie: naro_device_v2=renewed; Max-Age=1800; Path=/devices/$device/; HttpOnly\r\n"
                                    json("name" to "Fixture computer")
                                }
                                "$prefix/activity" -> {
                                    assertEquals(
                                        if (renewed) "naro_device_v2=renewed"
                                        else "naro_device_v2=secret",
                                        headers["cookie"],
                                    )
                                    if (revoked) {
                                        status = 401
                                        json("code" to "device_revoked")
                                    } else json("name" to "fixture")
                                }
                                else -> throw AssertionError(path)
                            }
                        } catch (e: Throwable) {
                            failure = e
                            status = 500
                            json("error" to e.toString())
                        }
                    val data = result.toString().toByteArray()
                    val out = peer.getOutputStream()
                    out.write(
                        "HTTP/1.1 $status Response\r\nContent-Type: application/json\r\n${cookie}Content-Length: ${data.size}\r\nConnection: close\r\n\r\n"
                            .toByteArray()
                    )
                    out.write(data)
                }
            }
        }

    private fun verify(body: JSONObject, msg: ByteArray) {
        assertEquals(65, point.size)
        assertEquals(4, point[0].toInt())
        val spec =
            AlgorithmParameters.getInstance("EC")
                .apply { init(ECGenParameterSpec("secp256r1")) }
                .getParameterSpec(ECParameterSpec::class.java)
        val pub =
            KeyFactory.getInstance("EC")
                .generatePublic(
                    ECPublicKeySpec(
                        ECPoint(
                            BigInteger(1, point.copyOfRange(1, 33)),
                            BigInteger(1, point.copyOfRange(33, 65)),
                        ),
                        spec,
                    )
                )
        val raw = Base64.decode(body.getString("signature"), Base64.URL_SAFE)
        assertEquals(64, raw.size)
        fun integer(bytes: ByteArray) =
            BigInteger(1, bytes).toByteArray().let { byteArrayOf(2, it.size.toByte()) + it }
        val parts = integer(raw.copyOfRange(0, 32)) + integer(raw.copyOfRange(32, 64))
        val der = byteArrayOf(0x30, parts.size.toByte()) + parts
        assertTrue(
            Signature.getInstance("SHA256withECDSA").run {
                initVerify(pub)
                update(msg)
                verify(der)
            }
        )
    }

    override fun close() {
        socket.close()
        worker.join(2000)
    }
}
