package moe.mana.app

import android.content.SharedPreferences
import com.sun.net.httpserver.HttpServer
import moe.mana.app.data.ConfigStore
import moe.mana.app.data.Endpoint
import moe.mana.app.data.MAX_RESPONSE_BYTES
import moe.mana.app.data.ManaApiClient
import moe.mana.app.data.SyncOutcome
import moe.mana.app.data.readResponse
import moe.mana.app.data.TimeFormatters
import moe.mana.app.model.DaemonHealth
import moe.mana.app.model.DaemonSettings
import moe.mana.app.model.DemoSnapshotFactory
import moe.mana.app.model.LocalAppConfig
import moe.mana.app.model.ManaJson
import moe.mana.app.model.ManualCalibrationRequest
import moe.mana.app.model.NtfyMode
import moe.mana.app.model.QuotaSeverity
import moe.mana.app.ui.RadarFeed
import moe.mana.app.ui.lowestDisplayQuota
import moe.mana.app.ui.radarPhaseLabel
import moe.mana.app.ui.radarVerificationLabel
import moe.mana.app.ui.reportingSources
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.lang.reflect.Proxy
import java.net.HttpURLConnection
import java.net.InetSocketAddress
import java.net.SocketTimeoutException
import java.net.URL
import java.util.concurrent.ConcurrentLinkedQueue

class ManaContractTest {

    private open class StubConnection(
        url: URL, private val status: Int,
        private val response: String = when {
            url.path.endsWith("/snapshot") -> SNAPSHOT
            url.path.endsWith("/settings") -> SETTINGS
            url.path.endsWith("/health") -> """{"ok":true,"app":"mana-moe-daemon"}"""
            else -> """{"ok":true}"""
        },
    ) : HttpURLConnection(url) {
        val sent = ByteArrayOutputStream()
        override fun connect() = Unit
        override fun disconnect() = Unit
        override fun usingProxy() = false
        override fun getResponseCode() = status
        override fun getInputStream() = response.byteInputStream()
        override fun getOutputStream() = sent
        override fun setRequestMethod(method: String) { this.method = method }
    }

    companion object {
        const val SNAPSHOT = """{"schema_version":1,"generated_at":10,"daemon":{"status":"running","stale":false},"quotas":[]}"""
        const val SETTINGS = """{"ntfy":{"mode":"always"},"rules":{"quota_drop_step_percent":12}}"""
        private const val CODE = "one-time-test-code"
        private const val TOKEN = "test-pc-token"
        private const val EXCHANGED = """{"ok":true,"token":"$TOKEN","name":"PC","remote":"https://relay.invalid"}"""
    }

    private fun localExchange(status: Int, response: String) = localExchanges(status to response).single()

    private fun localExchanges(vararg responses: Pair<Int, String>): List<Result<String>> {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        val requests = ConcurrentLinkedQueue<List<String?>>()
        server.createContext("/") { exchange ->
            exchange.use {
                val (status, response) = responses.getOrNull(requests.size) ?: (500 to "")
                requests.add(listOf(
                    it.requestMethod, it.requestURI.toString(), it.requestHeaders.getFirst("Content-Type"),
                    it.requestHeaders.getFirst("Authorization"), it.requestBody.bufferedReader().readText(),
                ))
                if (status in 300..399) it.responseHeaders.set("Location", "/redirected")
                it.sendResponseHeaders(status, 0) // Chunked, with no Content-Length to enforce the limit for us.
                it.responseBody.write(response.toByteArray())
            }
        }
        server.start()
        try {
            val base = "http://127.0.0.1:${server.address.port}/"
            val api = ManaApiClient()
            val results = responses.map { api.exchangePairingCode(base, CODE) }
            val expected = listOf("POST", "/api/v1/pairing/exchange", "application/json", null, """{"code":"$CODE"}""")
            assertEquals(List(responses.size) { expected }, requests.toList())
            return results
        } finally {
            server.stop(0)
        }
    }

    @Test
    fun pairingPostsOnlyCodeOnceAndBoundsChunkedResponse() {
        val atLimit = EXCHANGED.padEnd(64 * 1024)
        assertEquals(TOKEN, localExchange(200, atLimit).getOrThrow())
        assertTrue(localExchange(200, "$atLimit ").isFailure)
    }

    @Test
    fun pairingSucceedsOnceThenRejectsAnExplicitRepeatOnTheSamePc() {
        val (first, repeated) = localExchanges(200 to EXCHANGED, 401 to CODE)
        assertEquals(TOKEN, first.getOrThrow())
        assertEquals(
            "一次性配对码无效、已使用或已过期，请在电脑端刷新二维码后重试",
            repeated.exceptionOrNull()?.message,
        )
    }

    @Test
    fun pairingRejectsRedirectsAndErrorsWithoutExposingBodies() {
        assertEquals("尝试过于频繁，请稍后再试", localExchange(429, TOKEN).exceptionOrNull()?.message)
        for (status in listOf(201, 307, 503)) {
            val failure = checkNotNull(localExchange(status, EXCHANGED).exceptionOrNull())
            assertFalse(failure.stackTraceToString().contains(TOKEN))
        }
    }

    @Test
    fun pairingRequiresBooleanSuccessAndValidStringToken() {
        for (body in listOf(
            """{"ok":"true","token":"$TOKEN"}""",
            """{"ok":false,"token":"$TOKEN"}""",
            """{"ok":true}""",
            """{"ok":true,"token":123}""",
            """{"ok":true,"token":"$TOKEN "}""",
            """{"ok":true,"token":"$TOKEN""",
            "$EXCHANGED$CODE",
        )) {
            val failure = checkNotNull(localExchange(200, body).exceptionOrNull())
            assertFalse(failure.stackTraceToString().contains(CODE))
            assertFalse(failure.stackTraceToString().contains(TOKEN))
        }
    }

    @Test
    fun pairingNeverBorrowsAnExistingLanGrantOrConnectsWithInvalidInput() {
        val attempts = mutableListOf<URL>()
        val api = ManaApiClient(
            openConnection = { url -> StubConnection(url, 200, EXCHANGED).also { attempts.add(url) } },
            lanAllowed = { true },
            openLan = { url, _ -> StubConnection(url, 200, EXCHANGED).also { attempts.add(url) } },
        )
        val lan = "http://192.168.0.5"
        assertTrue(api.exchangePairingCode(lan, CODE).isFailure)
        assertTrue(api.exchangePairingCode("http://relay.invalid", CODE).isFailure)
        assertTrue(api.exchangePairingCode("https://lan.invalid", "short").isFailure)
        assertTrue(attempts.isEmpty())
        val token = api.exchangePairingCode(lan, CODE) {
            attempts.add(it)
            StubConnection(it, 200, EXCHANGED)
        }.getOrThrow()
        assertEquals(TOKEN, token)
        assertEquals("$lan/api/v1/pairing/exchange", attempts.single().toString())
    }

    @Test
    fun pairingTimeoutNeverReplaysTheCodeOrLeaksTransportErrors() {
        val attempts = mutableListOf<StubConnection>()
        val api = ManaApiClient(openConnection = { url ->
            object : StubConnection(url, 200) {
                override fun getResponseCode(): Int = throw SocketTimeoutException(CODE)
            }.also { attempts.add(it) }
        })
        val failure = checkNotNull(api.exchangePairingCode("https://lan.invalid", CODE).exceptionOrNull())
        assertEquals("无法连接电脑局域网以兑换一次性配对码，请确保手机与电脑在同一局域网且电脑端正在运行", failure.message)
        assertFalse(failure.stackTraceToString().contains(CODE))
        assertTrue(attempts.single().sent.size() > 0)
    }

    @Test
    fun newInstallHasNoCompanionEndpoint() {
        assertFalse(LocalAppConfig().hasCompanionServer())
    }

    @Test
    fun ntfyDefaultsToOffExceptForDemo() {
        assertEquals(NtfyMode.OFF, NtfyMode.fromWire(null))
        assertEquals(NtfyMode.OFF, NtfyMode.fromWire("unknown"))
        assertEquals(NtfyMode.OFF, DaemonSettings().ntfyMode)
        assertEquals(NtfyMode.OFF, DaemonHealth().ntfyMode)
        assertFalse(DaemonHealth().ntfyEnabled)
        assertFalse(ManaJson.parseSnapshot(SNAPSHOT).daemon.ntfyEnabled)
        val demo = DemoSnapshotFactory.create().daemon
        assertEquals(NtfyMode.ALWAYS, demo.ntfyMode)
        assertTrue(demo.ntfyEnabled)
    }

    @Test
    fun lowestDisplayQuotaPrefersCurrentWindows() {
        val stale = DemoSnapshotFactory.create().quotas.first().copy(remainingPercent = 1.0, stale = true)
        val live = stale.copy(remainingPercent = 20.0, stale = false)
        assertEquals(live, lowestDisplayQuota(listOf(stale, live.copy(remainingPercent = 80.0), live)))
        assertEquals(stale, lowestDisplayQuota(listOf(live.copy(stale = true), stale)))
        assertNull(lowestDisplayQuota(emptyList()))
    }

    @Test
    fun remoteSuccessDefersLanProbeForOneMinute() {
        var nowMs = 100_000L
        var lanStatus = 503
        val attempts = mutableListOf<StubConnection>()
        val api = ManaApiClient(
            openConnection = { url ->
                StubConnection(url, if (url.host == "lan.invalid") lanStatus else 200).also { attempts.add(it) }
            },
            clockMs = { nowMs },
        )
        val lan = "局域网" to "https://lan.invalid"
        val remote = "远程服务" to "https://relay.invalid"
        val config = LocalAppConfig(lanBaseUrl = " ${lan.second}/ ", primaryBaseUrl = "${remote.second}/")
        assertEquals(listOf(lan, remote), api.orderedCandidates(config))
        assertEquals(listOf(lan), api.orderedCandidates(config.copy(primaryBaseUrl = lan.second)))
        api.fetchRemoteSettings(config).getOrThrow()
        assertEquals(listOf("lan.invalid", "relay.invalid"), attempts.map { it.url.host })
        assertEquals(listOf(1_500, 5_000), attempts.map { it.connectTimeout })
        assertEquals(listOf(4_000, 8_000), attempts.map { it.readTimeout })
        assertEquals("ManaMoeAndroid/${BuildConfig.VERSION_NAME}", attempts.last().getRequestProperty("User-Agent"))

        nowMs += 59_999L
        assertEquals(listOf(remote, lan), api.orderedCandidates(config))
        assertEquals("远程服务", api.syncSnapshot(config, 0L).sourceLabel)
        nowMs++
        assertEquals(listOf(lan, remote), api.orderedCandidates(config))
        lanStatus = 200
        assertEquals("局域网", api.syncSnapshot(config, 0L).sourceLabel)
        assertEquals(listOf(lan, remote), api.orderedCandidates(config))

        api.fetchRemoteSettings(config.copy(primaryBaseUrl = "")).getOrThrow()
        assertEquals(5_000, attempts.last().connectTimeout)
        assertEquals(8_000, attempts.last().readTimeout)
    }

    @Test
    fun fcmRegistrationNeverFallsBackToLan() {
        val attempts = mutableListOf<StubConnection>()
        val api = ManaApiClient(openConnection = { StubConnection(it, 503).also { conn -> attempts.add(conn) } })
        val config = LocalAppConfig(lanBaseUrl = "https://lan.invalid")
        val missing = api.registerFcmToken(config, "test", "device")
        assertEquals("请先配置远程云中继地址后再注册 FCM", missing.exceptionOrNull()?.message)
        assertTrue(attempts.isEmpty())
        val remote = config.copy(primaryBaseUrl = " https://relay.invalid/ ")
        assertTrue(api.registerFcmToken(remote, "test", "device").isFailure)
        assertEquals("https://relay.invalid/api/v1/fcm/register", attempts.single().url.toString())
    }

    @Test
    fun clientIdIsSharedByHeartbeatAndActualFcmRegistration() {
        val requests = mutableListOf<StubConnection>()
        val api = ManaApiClient(
            clientId = "mana-android-test",
            openConnection = { url ->
                val conn = if (url.path.endsWith("/register")) {
                    StubConnection(url, 200, """{"ok":true,"fcm_enabled":false,"registered_devices":2}""")
                } else StubConnection(url, 200)
                requests.add(conn)
                conn
            },
        )
        val config = LocalAppConfig(primaryBaseUrl = "https://relay.invalid")
        assertTrue(api.syncSnapshot(config, 0L).snapshot != null)
        val reg = api.registerFcmToken(config, "token", "device").getOrThrow()
        assertFalse(reg.ready)
        assertEquals("服务端未启用 FCM", reg.message)
        val ids = requests.filter { it.requestMethod == "POST" }.map { JSONObject(it.sent.toString()).getString("client_id") }
        assertEquals(listOf("mana-android-test", "mana-android-test"), ids)
        val invalid = ManaApiClient(openConnection = { StubConnection(it, 200, """{"ok":false,"fcm_enabled":true}""") })
        assertTrue(invalid.registerFcmToken(config, "token", "device").isFailure)
    }

    @Test
    fun legacyUnsafeUrlsAndUnconfirmedNetworksNeverReceiveCredentials() {
        val config = LocalAppConfig(
            primaryBaseUrl = "http://relay.invalid",
            lanBaseUrl = "http://192.168.0.5",
            bearerToken = "secret",
            ntfyTopicUrl = "http://ntfy.invalid/topic",
            ntfyToken = "different",
            allowCleartextLan = true,
        )
        val api = ManaApiClient(openConnection = { throw AssertionError("unexpected connection to $it") })
        assertTrue(api.orderedCandidates(config).isEmpty())
        assertTrue(api.syncSnapshot(config, 0L).snapshot == null)
        assertTrue(api.fetchRemoteSettings(config).isFailure)
        assertTrue(api.registerFcmToken(config, "test", "device").isFailure)
        assertTrue(api.fetchNtfyFallbackEvents(config, 0L).isFailure)
        assertTrue(api.testConnection(config).contains("确认"))
    }

    @Test
    fun httpsSuppressesCleartextAndLanProbesDoNotCarryTokens() {
        val probes = mutableListOf<StubConnection>()
        var authorized = true
        val api = ManaApiClient(
            openConnection = { StubConnection(it, 200) },
            lanAllowed = { authorized },
            openLan = { url, _ ->
                StubConnection(url, 200, """{"ok":true,"app":"other"}""").also { probes.add(it) }
            }
        )
        val config = LocalAppConfig(
            lanBaseUrl = "http://192.168.0.5", primaryBaseUrl = "https://relay.invalid",
            allowCleartextLan = true, bearerToken = "token",
        )
        repeat(3) { assertEquals("远程服务", api.syncSnapshot(config, 0L).sourceLabel) }
        assertTrue(probes.isEmpty())
        val lanOnly = config.copy(primaryBaseUrl = "")
        assertNull(api.syncSnapshot(lanOnly, 0L).snapshot)
        assertEquals("/api/v1/health", probes.single().url.path)
        assertNull(probes.single().getRequestProperty("Authorization"))
        authorized = false
        assertTrue(api.orderedCandidates(lanOnly).isEmpty())
    }

    @Test
    fun changingNetworksDuringHealthProbePreventsAuthenticatedRequest() {
        var allowed = true
        val probes = mutableListOf<StubConnection>()
        val config = LocalAppConfig(lanBaseUrl = "http://192.168.0.5", allowCleartextLan = true, bearerToken = "test")
        val api = ManaApiClient(
            lanAllowed = { allowed },
            openConnection = { throw AssertionError("must use authorized network") },
            openLan = { url, _ ->
                allowed = false
                StubConnection(url, 200).also { probes.add(it) }
            },
        )
        assertNull(api.syncSnapshot(config, 0L).snapshot)
        assertEquals("/api/v1/health", probes.single().url.path)
        assertNull(probes.single().getRequestProperty("Authorization"))
    }

    @Test
    fun relayPatchCarriesOnlyTheChangedFieldAndAnIdempotencyKey() {
        val requests = mutableListOf<StubConnection>()
        val api = ManaApiClient(openConnection = { url ->
            val body = if (url.path.endsWith("/health")) """{"app":"mana-moe-relay","ok":true}""" else SETTINGS
            StubConnection(url, 200, body).also { requests.add(it) }
        })
        val config = LocalAppConfig(primaryBaseUrl = "https://relay.invalid")
        val before = ManaJson.parseSettings(SETTINGS)
        val result = api.patchRemoteSettings(config, before, before.copy(radarNotificationsEnabled = false)).getOrThrow()
        assertEquals(Endpoint.RELAY, result.endpoint)
        assertEquals("已提交至中继，等待电脑同步", result.message("已执行"))
        val patch = requests.single { it.requestMethod == "PATCH" }
        val payload = JSONObject(patch.sent.toString())
        assertEquals(listOf("rules"), payload.keys().asSequence().toList())
        assertEquals(listOf("radar_notifications_enabled"), payload.getJSONObject("rules").keys().asSequence().toList())
        assertFalse(patch.getRequestProperty("Idempotency-Key").isNullOrBlank())
    }

    @Test
    fun ambiguousLanWriteIsNeverReplayedOnRelay() {
        val attempts = mutableListOf<URL>()
        val api = ManaApiClient(openConnection = { url ->
            attempts += url
            if (url.path.endsWith("/test-push")) object : StubConnection(url, 200) {
                override fun getResponseCode(): Int {
                    assertTrue(sent.size() > 0)
                    throw SocketTimeoutException()
                }
            } else StubConnection(url, 200)
        })
        val config = LocalAppConfig(lanBaseUrl = "https://lan.invalid", primaryBaseUrl = "https://relay.invalid")
        assertTrue(api.triggerTestPush(config).isFailure)
        assertEquals(listOf("lan.invalid", "lan.invalid"), attempts.map { it.host })
    }

    @Test
    fun failedReadOnlyLanProbeCanFallBackToRelayBeforeSendingAnyWrite() {
        val attempts = mutableListOf<StubConnection>()
        val api = ManaApiClient(openConnection = { url ->
            val conn = when {
                url.host == "lan.invalid" -> StubConnection(url, 503)
                url.path.endsWith("/health") -> StubConnection(url, 200, """{"app":"mana-moe-relay","ok":true}""")
                else -> StubConnection(url, 200)
            }
            attempts.add(conn)
            conn
        })
        val config = LocalAppConfig(lanBaseUrl = "https://lan.invalid", primaryBaseUrl = "https://relay.invalid")
        val req = ManualCalibrationRequest("bucket", "quota", "AI", 300, 45.0, null)
        val result = api.ingestManualCalibration(config, req, "existing-request").getOrThrow()
        assertEquals(Endpoint.RELAY, result.endpoint)
        val write = attempts.single { it.requestMethod == "POST" }
        assertEquals("relay.invalid", write.url.host)
        assertEquals("existing-request", write.getRequestProperty("Idempotency-Key"))
    }

    @Test
    fun offlineDaemonStillPollsNtfyAndSkipsHeartbeat() {
        val requests = mutableListOf<URL>()
        val api = ManaApiClient(openConnection = { url ->
            requests += url
            if (url.host == "ntfy.invalid") {
                StubConnection(url, 200, """{"event":"message","id":"transport","time":12,"event_id":"business"}""")
            } else StubConnection(url, 200, SNAPSHOT.replace("running", "pc_offline"))
        })
        val config = LocalAppConfig(primaryBaseUrl = "https://relay.invalid", ntfyTopicUrl = "https://ntfy.invalid/topic")
        val result = api.syncSnapshot(config, 4L)
        assertNull(result.snapshot)
        assertNull(result.rawSnapshotJson)
        assertTrue(result.errorMessage!!.contains("离线"))
        assertEquals("business", result.fallbackNtfyEvents.single().eventId)
        assertEquals(listOf("/api/v1/snapshot", "/topic/json"), requests.map { it.path })
        assertFalse(result.retryable)
        val failing = ManaApiClient(openConnection = { StubConnection(it, 503) })
        assertTrue(failing.syncSnapshot(config, 0L).retryable)
        val unauthorized = ManaApiClient(openConnection = { StubConnection(it, 401) })
        assertFalse(unauthorized.syncSnapshot(config, 0L).retryable)
    }

    private fun radarSnapshot(
        status: String = "running", radarStatus: String = "ok", updated: Long? = 20L, stale: Boolean = true,
        generatedAt: Long = if (stale) 30L else 10L,
    ) = """
        {
          "schema_version":1,"generated_at":$generatedAt,
          "daemon":{"status":"$status","stale":$stale},
          "quotas":[{"id":"codex","remaining_percent":${if (stale) 1 else 80},"stale":$stale}],
          "credits":{"codex_credits":{"balance":${if (stale) 0 else 42}}},
          "radar":{"status":"$radarStatus","updated_at":$updated}
        }
    """.trimIndent()

    @Test
    fun newerLanRadarStateSurvivesBothExpiredAndCompleteRelayQuotas() {
        val config = LocalAppConfig(lanBaseUrl = "https://lan.invalid", primaryBaseUrl = "https://relay.invalid")
        for ((status, updated) in listOf(
            "disabled" to null, "unavailable" to null, "partial_failure" to null,
            "partial_failure" to 10L, "partial_failure" to 20L,
        )) {
            val lan = radarSnapshot(radarStatus = status, updated = updated)
            val expected = ManaJson.parseSnapshot(lan).radar
            var relay = radarSnapshot(updated = 10L, stale = true, generatedAt = 10L)
            val api = ManaApiClient(openConnection = { url ->
                StubConnection(url, 200, if (url.host == "lan.invalid") lan else relay)
            })
            // The second read starts with the relay, reversing the candidate order.
            repeat(2) { assertEquals(expected, api.syncSnapshot(config, 0L).snapshot?.radar) }
            relay = radarSnapshot(updated = 10L, stale = false)
            val merged = api.syncSnapshot(config, 0L)
            assertEquals(expected, merged.snapshot?.radar)
            assertEquals(10L, merged.snapshot?.generatedAt)
            assertEquals(80.0, merged.snapshot!!.quotas.single().remainingPercent, 0.0)
            assertEquals(merged.snapshot, ManaJson.parseSnapshot(merged.rawSnapshotJson!!))

            val prefs = reparsingPreferences()
            val store = ConfigStore(prefs)
            assertTrue(store.recordSync(0L, merged))
            // The preferred relay catches up in stages, first with an older snapshot.
            relay = radarSnapshot(updated = 10L, stale = false, generatedAt = 25L)
            assertTrue(store.recordSync(0L, api.syncSnapshot(config, 0L)))
            val cached = ConfigStore(prefs).loadCachedSnapshot()!!
            assertEquals(25L, cached.generatedAt)
            assertEquals(expected, cached.radar)
            relay = radarSnapshot(updated = 35L, stale = false, generatedAt = 40L)
            assertTrue(store.recordSync(0L, api.syncSnapshot(config, 0L)))
            assertEquals("ok", store.loadCachedSnapshot()!!.radar.status)
        }
    }

    @Test
    fun repeatedDisabledRelaySnapshotsCannotRollBackTheLanRadarTime() {
        val config = LocalAppConfig(lanBaseUrl = "https://lan.invalid", primaryBaseUrl = "https://relay.invalid")
        val lan = radarSnapshot(radarStatus = "disabled", updated = null)
        var relay = radarSnapshot(radarStatus = "disabled", updated = null, stale = false)
        val api = ManaApiClient(openConnection = { url ->
            StubConnection(url, 200, if (url.host == "lan.invalid") lan else relay)
        })
        val store = ConfigStore(reparsingPreferences())
        // Merge two disabled states, then read the older disabled relay alone.
        repeat(2) { assertTrue(store.recordSync(0L, api.syncSnapshot(config, 0L))) }
        relay = radarSnapshot(updated = 20L, stale = false, generatedAt = 25L)
        assertTrue(store.recordSync(0L, api.syncSnapshot(config, 0L)))
        assertEquals("disabled", store.loadCachedSnapshot()!!.radar.status)
    }

    @Test
    fun radarTiesPreserveExplicitFailureWithoutTreatingMissingDataAsUnavailable() {
        val config = LocalAppConfig(lanBaseUrl = "https://lan.invalid", primaryBaseUrl = "https://relay.invalid")
        fun mergedStatus(lan: String, generatedAt: Long): String {
            val relay = radarSnapshot(updated = 10L, stale = false, generatedAt = generatedAt)
            val api = ManaApiClient(openConnection = { url ->
                StubConnection(url, 200, if (url.host == "lan.invalid") lan else relay)
            })
            return checkNotNull(api.syncSnapshot(config, 0L).snapshot).radar.status
        }
        val failure = radarSnapshot(radarStatus = "partial_failure", updated = 10L)
        assertEquals("partial_failure", mergedStatus(failure, 30L))
        assertEquals("ok", mergedStatus(failure, 40L))
        assertEquals("ok", mergedStatus(JSONObject(failure).apply { remove("radar") }.toString(), 10L))

        // The legacy default and explicit "unavailable" parse to the same model.
        val store = ConfigStore(reparsingPreferences())
        for (raw in listOf(
            SNAPSHOT, radarSnapshot(radarStatus = "unavailable", updated = null),
            radarSnapshot(updated = 10L, stale = false, generatedAt = 25L),
        )) {
            assertTrue(store.recordSync(0L, SyncOutcome(ManaJson.parseSnapshot(raw), raw)))
        }
        assertEquals("unavailable", store.loadCachedSnapshot()!!.radar.status)
    }

    @Test
    fun radarSurvivesStaleQuotaWhileCompleteEndpointsTakePrecedence() {
        val config = LocalAppConfig(lanBaseUrl = "https://lan.invalid", ntfyTopicUrl = "https://ntfy.invalid/topic")
        val fetched = mutableListOf<String>()
        var body = withEvents(radarSnapshot(radarStatus = "partial_failure"), "radar" to "new", "codex" to "expired")
        var relay = radarSnapshot(updated = 10, stale = false)
        val api = ManaApiClient(openConnection = { url ->
            fetched += url.path
            when (url.host) {
                "lan.invalid" -> StubConnection(url, 200, body)
                "ntfy.invalid" -> StubConnection(url, 200, """{"event":"message","id":"fallback","time":25}""")
                else -> StubConnection(url, 200, relay)
            }
        })
        val result = api.syncSnapshot(config, 0L)
        assertEquals(20L, result.snapshot?.radar?.updatedAt)
        assertTrue(result.snapshot!!.isOffline)
        assertEquals(body, result.rawSnapshotJson)
        assertEquals("ntfy:fallback", result.fallbackNtfyEvents.single().eventId)
        assertEquals(listOf("/api/v1/snapshot", "/topic/json"), fetched)
        val dual = config.copy(primaryBaseUrl = "https://relay.invalid")
        val full = api.syncSnapshot(dual, 0L)
        assertEquals("远程服务", full.sourceLabel)
        assertEquals(listOf("/api/v1/snapshot", "/api/v1/snapshot", "/api/v1/client/heartbeat"), fetched.takeLast(3))
        val merged = checkNotNull(full.snapshot)
        assertFalse(merged.isOffline)
        assertEquals(10L, merged.generatedAt)
        assertEquals(80.0, merged.quotas.single().remainingPercent, 0.0)
        assertEquals(20L, merged.radar.updatedAt)
        assertEquals(listOf("new"), merged.recentEvents.map { it.eventId })
        assertEquals(merged, ManaJson.parseSnapshot(full.rawSnapshotJson!!))
        assertEquals("/api/v1/client/heartbeat", fetched.last())
        relay = radarSnapshot(radarStatus = "disabled", updated = null, stale = false)
        api.syncSnapshot(config, 0L) // Prefer the LAN again for the next dual-endpoint read.
        assertEquals("disabled", api.syncSnapshot(dual, 0L).snapshot?.radar?.status)
        assertEquals(listOf("/api/v1/snapshot", "/api/v1/snapshot", "/api/v1/client/heartbeat"), fetched.takeLast(3))
        for (invalid in listOf(
            radarSnapshot(status = "pc_offline"), radarSnapshot(status = "waiting_for_pc"),
            radarSnapshot(status = "offline"), radarSnapshot(updated = null),
            radarSnapshot(radarStatus = "disabled"), radarSnapshot(radarStatus = "unavailable"),
        )) {
            body = invalid
            val offline = api.syncSnapshot(config, 0L)
            assertNull(offline.snapshot)
            assertNull(offline.rawSnapshotJson)
            assertEquals("ntfy:fallback", offline.fallbackNtfyEvents.single().eventId)
        }
    }

    private fun withEvents(raw: String, vararg events: Pair<String, String>): String {
        val rows = JSONArray()
        events.forEach { (provider, id) ->
            rows.put(JSONObject().put("event_id", id).put("provider", provider).put("priority", 4).put("created_at", 20))
        }
        return JSONObject(raw).put("recent_events", rows).toString()
    }

    private fun reparsingPreferences(): SharedPreferences {
        // Copy strings on read to force a fresh parse instead of ConfigStore's identity cache.
        val values = mutableMapOf<String, Any?>()
        val editor = Proxy.newProxyInstance(javaClass.classLoader, arrayOf(SharedPreferences.Editor::class.java)) { proxy, op, args ->
            if (op.name.startsWith("put")) values[args[0] as String] = args[1]
            proxy
        }
        return Proxy.newProxyInstance(javaClass.classLoader, arrayOf(SharedPreferences::class.java)) { _, op, args ->
            if (op.name == "edit") editor else {
                val value = values[args[0]] ?: args[1]
                if (value is String) String(value.toCharArray()) else value
            }
        } as SharedPreferences
    }

    @Test
    fun radarOnlySyncPreservesGoodQuotaCreditsAndTimestampEvenAfterCacheReparse() {
        val prefs = reparsingPreferences()
        val store = ConfigStore(prefs)
        fun record(raw: String) {
            assertTrue(store.recordSync(0L, SyncOutcome(ManaJson.parseSnapshot(raw), raw)))
        }
        record(radarSnapshot(updated = 5))
        val cold = store.loadCachedSnapshot()!!
        assertEquals(5L, cold.radar.updatedAt)
        assertTrue(cold.isOffline && cold.quotas.isEmpty())
        assertEquals(0L, store.lastSyncAt())
        val full = withEvents(radarSnapshot(updated = 10, stale = false), "codex" to "good")
        record(full)
        val good = store.loadCachedSnapshot()!!
        val stamp = store.lastSyncAt()
        assertTrue(stamp > 0L)
        val newer = withEvents(radarSnapshot(radarStatus = "partial_failure"), "radar" to "new", "codex" to "expired")
        repeat(2) { record(newer) }
        record(radarSnapshot(updated = 15))
        record(radarSnapshot(status = "pc_offline", updated = 40))
        record(radarSnapshot(status = "waiting_for_pc", updated = 50))
        val cached = ConfigStore(prefs).loadCachedSnapshot()!!
        assertTrue(cached.isOffline)
        assertEquals(good.generatedAt, cached.generatedAt)
        assertEquals(good.quotas, cached.quotas)
        assertEquals(good.credits, cached.credits)
        assertEquals(stamp, store.lastSyncAt())
        assertEquals(20L, cached.radar.updatedAt)
        assertEquals("partial_failure", cached.radar.status)
        assertEquals(listOf("new", "good"), cached.recentEvents.map { it.eventId })
        record(full)
        val complete = store.loadCachedSnapshot()!!
        assertFalse(complete.isOffline)
        assertEquals(cached.radar, complete.radar)
        assertEquals(cached.recentEvents, complete.recentEvents)
        record(radarSnapshot(radarStatus = "disabled", updated = null))
        assertEquals("disabled", store.loadCachedSnapshot()!!.radar.status)
        record(radarSnapshot(radarStatus = "partial_failure", updated = null))
        assertEquals("partial_failure", store.loadCachedSnapshot()!!.radar.status)
    }

    @Test
    fun responseLimitCountsBytesWithoutDependingOnContentLength() {
        assertEquals(MAX_RESPONSE_BYTES, readResponse(ByteArray(MAX_RESPONSE_BYTES).inputStream()).length)
        assertThrows(IllegalArgumentException::class.java) {
            readResponse(ByteArray(MAX_RESPONSE_BYTES + 1).inputStream())
        }
    }

    @Test
    fun parseSnapshotMatchesSharedContract() {
        val raw = """
            {
              "schema_version": 1,
              "generated_at": 1795590000,
              "daemon": {
                "status": "running",
                "stale": false,
                "poll_latency_seconds": 1.18,
                "last_codex_sample_at": 1795589999,
                "last_antigravity_sample_at": 1795589950,
                "ntfy_mode": "fallback",
                "ntfy_enabled": true,
                "ntfy_last_delivery_at": 1795580000,
                "ntfy_last_error": null
              },
              "quotas": [
                {
                  "id": "codex:codex:secondary:10080",
                  "provider": "codex",
                  "group": "Codex",
                  "label": "Codex · 每周额度",
                  "window_label": "每周额度",
                  "duration_minutes": 10080,
                  "remaining_percent": 2.0,
                  "resets_at": 1795788361,
                  "reset_status": "scheduled",
                  "source": "codex_rpc",
                  "observed_at": 1795589999,
                  "stale": false,
                  "muted": false,
                  "pinned": true
                },
                {
                  "id": "antigravity:gemini-weekly",
                  "provider": "antigravity",
                  "group": "Gemini",
                  "label": "Gemini · 每周额度",
                  "window_label": "每周额度",
                  "duration_minutes": 10080,
                  "remaining_percent": 93.8,
                  "resets_at": 1796100000,
                  "reset_status": "scheduled",
                  "source": "antigravity_statusline",
                  "observed_at": 1795589950,
                  "stale": false,
                  "muted": false,
                  "pinned": true
                }
              ],
              "credits": {
                "codex_credits": {
                  "status": "ok",
                  "has_credits": true,
                  "unlimited": false,
                  "balance": 123.45,
                  "plan_type": "pro",
                  "observed_at": 1795589999
                },
                "codex_reset_credits": {
                  "status": "ok",
                  "available_count": 1,
                  "unknown_expiry_count": 0,
                  "items": [
                    {"id": "cred_01", "expires_at": 1795849200, "label": "Codex 重置券"}
                  ]
                },
                "antigravity_ai_credits": {
                  "status": "ok",
                  "remaining_amount": 42.0,
                  "plan_tier": "Pro",
                  "use_g1_credits": false,
                  "observed_at": 1795589950
                }
              },
              "radar": {
                "status": "ok",
                "updated_at": 1795589800,
                "sources": {
                  "home": {"status": "ok", "last_success_at": 1795589800, "last_error": null}
                },
                "reset_ledger": [
                  {"title": "全量重置", "date": "2026-11-25", "detail": "已恢复", "url": "https://codexradar.com/", "importance": "high"}
                ],
                "news": [
                  {"title": "OpenAI 通报部分套餐错误率升高", "published_at": "2026-11-25 18:00", "summary": "错误率升高", "url": "https://codexradar.com/"},
                  {"title": "Andrew 说明侧聊搜索优化", "published_at": "2026-11-25 17:00", "summary": "日常更新", "url": "https://codexradar.com/", "importance": "normal"}
                ],
                "ratings": [{"model": "gpt-6.1-terra", "score": 4.8, "sample_count": 120}],
                "speed": [{"model": "gpt-6.1-terra", "tokens_per_second": 95.2, "window": "5m"}]
              },
              "recent_events": [
                {
                  "event_id": "evt_abc123",
                  "provider": "codex",
                  "kind": "drop",
                  "priority": 4,
                  "title": "Codex 额度下降提醒",
                  "message": "Codex · 每周额度：5% → 2%",
                  "created_at": 1795589000,
                  "delivered_ntfy": true
                }
              ]
            }
        """.trimIndent()

        val snap = ManaJson.parseSnapshot(raw)
        assertEquals(1, snap.schemaVersion)
        assertEquals(NtfyMode.FALLBACK, snap.daemon.ntfyMode)
        assertEquals(2, snap.quotas.size)
        assertEquals(QuotaSeverity.CRITICAL, snap.quotas[0].severity)
        assertEquals(QuotaSeverity.HEALTHY, snap.quotas[1].severity)
        assertEquals(123.45, snap.credits.codexCredits.balance!!, 0.001)
        assertEquals("pro", snap.credits.codexCredits.planType)
        assertEquals(1, snap.credits.codexResetCredits.availableCount)
        assertEquals(42.0, snap.credits.antigravityAiCredits.remainingAmount!!, 0.001)
        assertFalse(snap.credits.antigravityAiCredits.useG1Credits!!)
        assertEquals(1, snap.radar.resetLedger.size)
        assertTrue(snap.radar.resetLedger[0].isHighImportance)
        assertEquals(2, snap.radar.news.size)
        assertTrue(snap.radar.news[0].isHighImportance)
        assertFalse(snap.radar.news[1].isHighImportance)
        assertEquals(1, snap.recentEvents.size)
        assertEquals("evt_abc123", snap.recentEvents[0].eventId)
    }

    @Test
    fun parsesMultiSourceRadarWithoutMixingOperatorsMetricsOrProviders() {
        val radar = ManaJson.parseSnapshot("""
            {
              "schema_version":1,"generated_at":1000,"daemon":{"status":"running"},"quotas":[],
              "radar":{
                "status":"partial_failure","updated_at":999,
                "sources":{"home":{"status":"error"}},
                "source_meta":{
                  "home":{"name":"Codex Radar","provider":"codex","tier":"community","operator_group":"network",
                    "domain":"example.org","status":"ok","last_success_at":999,"stale":false,"item_count":42},
                  "google":{"name":"Google Cloud","provider":"antigravity","tier":"official","status":"error",
                    "stale":true,"last_error":"timeout"}
                },
                "service_status":{
                  "codex":{"status":"operational","label":"正常","source":"openai","scope":"CLI","observed_at":998},
                  "antigravity":{"status":"degraded","label":"降级","source":"google","scope":"Gemini Code Assist",
                    "active_incidents":1,"observed_at":990}
                },
                "tracks":[{"id":"codex:hard_reset","provider":"codex","track":"hard_reset","state":"completed",
                  "headline":"重置","detail":"已到账","verification":"corroborated","independent_evidence_count":2,
                  "reported_by":["home","two"],"url":"https://example.org/reset","updated_at":"08:12"}],
                "incidents":[{"id":"incident","provider":"antigravity","product":"antigravity_enterprise",
                  "title":"延迟","status":"investigating","impact":"major","summary":"调查中","source":"google",
                  "source_name":"Google Cloud","verification":"official","started_at":"08:20","updated_at":"08:40",
                  "kind":"incident","reported_by":["google"],"updated_at_epoch":990,
                  "resolved_at":null,"started_at_epoch":900,"active":true,"url":"https://example.org/status"}],
                "reset_ledger":[{"id":"reset","title":"额度恢复","date":"12-29","detail":"示例",
                  "url":"https://example.org/reset","importance":"high","provider":"codex","product":"codex",
                  "kind":"direct_reset","phase":"confirmed","verification":"corroborated","source":"home",
                  "ledger_event":"stationmaster:sample","ledger_kind":"direct","date_basis":"ledger","confirmation":"owner",
                  "source_name":"Codex Radar","reported_by":["home","two","mirror"],"independent_evidence_count":2,
                  "primary_verified":true,"evidence_urls":["https://example.org/reset","javascript:alert(1)"],
                  "published_at":"08:10","published_at_epoch":880}],
                "news":[{"id":"notice","title":"发卡","provider":"antigravity","product":"gemini_app",
                  "kind":"banked_reset","phase":"announced","verification":"official","importance":"high",
                  "source":"google","source_name":"Google","reported_by":["google"],"independent_evidence_count":1,
                  "primary_verified":true,"published_at_epoch":910,"evidence_urls":["https://example.org/notice","bad"]}],
                "ratings":[
                  {"model":"codex","score":8.8,"sample_count":8,"provider":"codex","source":"ratings",
                    "source_name":"社区评分","scale":10,"metric":"community_rating"},
                  {"model":"gemini","score":150.0,"sample_count":60,"provider":"antigravity","source":"iq",
                    "source_name":"基准","scale":150,"metric":"benchmark_iq"}
                ],
                "speed":[
                  {"model":"codex","tokens_per_second":35.56,"window":"5m","provider":"codex","source":"speed",
                    "source_name":"Agent Speed","samples":2480,"devices":148,"low_sample":false},
                  {"model":"codex","tokens_per_second":40.40,"window":"24h","provider":"codex","source":"tokrate_speed",
                    "source_name":"Tokrate","samples":12,"devices":2,"low_sample":true}
                ]
              }
            }
        """.trimIndent()).radar
        assertEquals(999L, radar.updatedAt)
        assertEquals(2, radar.sources.size)
        val home = radar.sources.single { it.name == "home" }
        assertEquals("ok", home.status)
        assertEquals("Codex Radar", home.displayName)
        assertEquals("network", home.operatorGroup)
        assertEquals("example.org", home.domain)
        assertEquals(42, home.itemCount)
        assertTrue(radar.sources.single { it.tier == "official" }.stale)
        val service = radar.serviceStatus.single { it.provider == "antigravity" }
        assertEquals("degraded", service.status)
        assertEquals("Gemini Code Assist", service.scope)
        assertEquals(1, service.activeIncidents)
        assertEquals(990L, service.observedAt)
        val track = radar.tracks.single()
        assertEquals("hard_reset", track.track)
        assertEquals("completed", track.state)
        assertEquals(2, track.independentEvidenceCount)
        assertEquals(listOf("home", "two"), track.reportedBy)
        val incident = radar.incidents.single()
        assertEquals("incident", incident.kind)
        assertEquals(listOf("google"), incident.reportedBy)
        assertEquals(990L, incident.updatedAtEpoch)
        assertEquals("antigravity_enterprise", incident.product)
        assertTrue(incident.active)
        assertEquals("major", incident.impact)
        assertEquals(900L, incident.startedAtEpoch)
        assertNull(incident.resolvedAt)
        val entry = radar.resetLedger.single()
        assertEquals("reset", entry.id)
        assertEquals("direct_reset", entry.kind)
        assertEquals("stationmaster:sample", entry.ledgerEvent)
        assertEquals("direct", entry.ledgerKind)
        assertEquals("ledger", entry.dateBasis)
        assertEquals("owner", entry.confirmation)
        assertEquals("confirmed", entry.phase)
        assertEquals("corroborated", entry.verification)
        assertEquals(listOf("home", "two", "mirror"), entry.reportedBy)
        assertEquals(2, entry.independentEvidenceCount)
        assertTrue(entry.primaryVerified)
        assertEquals(listOf("https://example.org/reset"), entry.evidenceUrls)
        assertEquals(880L, entry.publishedAtEpoch)
        val news = radar.news.single()
        assertEquals("antigravity", news.provider)
        assertEquals("official", news.verification)
        assertEquals("Google", news.sourceName)
        assertEquals(listOf("google"), news.reportedBy)
        assertTrue(news.primaryVerified)
        assertEquals(listOf("https://example.org/notice"), news.evidenceUrls)
        assertEquals(910L, news.publishedAtEpoch)
        assertEquals(listOf(10.0, 150.0), radar.ratings.map { it.scale })
        assertEquals(150.0, radar.ratings.last().score, 0.0)
        assertEquals("benchmark_iq", radar.ratings.last().metric)
        assertEquals(listOf("Agent Speed", "Tokrate"), radar.speed.map { it.sourceName })
        assertEquals(listOf("5m", "24h"), radar.speed.map { it.window })
        assertEquals(2480, radar.speed.first().samples)
        assertEquals(2, radar.speed.last().devices)
        assertTrue(radar.speed.last().lowSample)
    }

    @Test
    fun radarLabelsSeparateSourceNamesEvidenceAndResetPhase() {
        val demo = DemoSnapshotFactory.create().radar
        val names = demo.sources.associate { it.name to it.displayName }
        assertEquals("Codex Radar · Codex Reset", reportingSources(names, demo.resetLedger.single().reportedBy))
        assertEquals("Codex Radar · extra", reportingSources(names, listOf("home", "extra", "home")))
        assertEquals("OpenAI 官方状态", reportingSources(names, emptyList(), "openai_status", "OpenAI 官方状态"))
        val labels = mapOf(
            "official" to "官方确认", "corroborated" to "多源核验 · 2 份证据", "curated" to "站方确认",
            "community" to "社区消息", "unverified" to "待核验", "conflicted" to "证据冲突",
        )
        labels.forEach { (value, label) -> assertEquals(label, radarVerificationLabel(value, 2, false)) }
        assertEquals("社区消息 · 原帖已验", radarVerificationLabel("community", 1, true))
        assertEquals("待核验", radarVerificationLabel("unknown", 0, false))
        val phases = listOf("scheduled", "announced", "in_progress", "observed", "confirmed", "completed", "retracted")
        assertEquals(listOf("预告", "已公告", "进行中", "已观测", "已确认", "已完成", "已撤回"), phases.map(::radarPhaseLabel))
    }

    @Test
    fun radarProviderFilterPrecedesCountsAndLimitsAndRemovesMirroredIncidents() {
        val demo = DemoSnapshotFactory.create().radar
        val incident = demo.incidents.single().copy(active = true, resolvedAt = null)
        val news = demo.news.single()
        val ledger = demo.resetLedger.single()
        val radar = demo.copy(
            incidents = listOf(incident),
            resetLedger = List(12) { ledger.copy(id = "c$it") } +
                ledger.copy(id = "ag", provider = "antigravity"),
            news = List(22) { news.copy(id = "n$it", provider = "codex") } + listOf(
                news.copy(id = incident.id, importance = "high"),
                news.copy(id = "important", importance = "high"),
                news.copy(id = "daily"),
                news.copy(id = "shared", provider = "both"),
            ),
        )
        val important = RadarFeed(radar, "antigravity", onlyHigh = true)
        assertEquals(3, important.highCount)
        assertEquals("ag", important.ledger.single().id)
        assertEquals("important", important.highNews.single().id)
        assertEquals(incident, important.incidents.single())
        assertTrue(important.tracks.isEmpty())
        assertTrue(important.speed.isEmpty() && important.ratings.isEmpty() && important.normalNews.isEmpty())
        val all = RadarFeed(radar, "antigravity", onlyHigh = false)
        assertEquals(important.highCount, all.highCount)
        assertEquals(listOf("daily", "shared"), all.normalNews.map { it.id })
        assertEquals("antigravity", all.tracks.single().provider)
        assertEquals("antigravity", all.speed.single().provider)
        assertEquals(150.0, all.ratings.single().scale, 0.0)
        assertEquals(12, RadarFeed(radar, "codex", onlyHigh = true).highCount)
        assertEquals(15, RadarFeed(radar, "all", onlyHigh = false).highCount)
    }

    @Test
    fun recentIncidentPreviewKeepsEveryActiveIncidentAndSortsHistoryNewestFirst() {
        val demo = DemoSnapshotFactory.create().radar
        val example = demo.incidents.single()
        val history = List(8) { example.copy(id = "r$it", startedAtEpoch = 100L + it) }
        val active = List(5) { example.copy(id = "a$it", active = true, resolvedAt = null, startedAtEpoch = 50L + it) }
        val radar = demo.copy(incidents = history + active)
        val feed = RadarFeed(radar, "antigravity", onlyHigh = false)
        assertEquals(13, feed.incidents.size)
        assertEquals(active.reversed() + history.reversed().take(3), feed.recentIncidents)
        assertEquals(5, feed.highCount)
        assertTrue(RadarFeed(demo, "antigravity", onlyHigh = true).isEmpty)
    }

    @Test
    fun parseNtfyNdjsonFiltersNonMessagesAndClassifies() {
        val ndjson = """
            {"id":"k1","time":1795580000,"event":"keepalive"}
            {"id":"m1","time":1795589000,"event":"message","title":"Codex 额度下降提醒","message":"20% -> 19%","priority":4}
            {"id":"m2","time":1795589100,"event":"message","title":"Gemini 额度已重置","message":"Gemini 4 已满","priority":3}
        """.trimIndent()

        val events = ManaJson.parseNtfyNdjson(ndjson)
        assertEquals(2, events.size)
        assertEquals("antigravity", events[0].provider)
        assertEquals("reset", events[0].kind)
        assertEquals("codex", events[1].provider)
        assertEquals("drop", events[1].kind)
        assertTrue(events.all { it.deliveredNtfy })
    }

    @Test
    fun settingsPatchSerializesNtfyModeCleanly() {
        val previous = ManaJson.parseSettings(SETTINGS)
        val json = ManaJson.buildSettingsPatchJson(
            previous, previous.copy(ntfyMode = NtfyMode.OFF, fallbackTimeoutSeconds = 240),
        )
        val obj = JSONObject(json)
        assertFalse(obj.has("rules"))
        assertEquals("off", obj.getJSONObject("ntfy").getString("mode"))
        assertEquals(240, obj.getJSONObject("ntfy").getInt("fallback_timeout_seconds"))
    }

    @Test
    fun manualCalibrationBuildsValidIngestPayload() {
        val json = ManaJson.buildManualCalibrationJson(
            ManualCalibrationRequest(
                bucketId = "gemini-5h",
                label = "Gemini 4 · 5 小时池",
                group = "Gemini",
                durationMinutes = 300,
                remainingPercent = 76.5,
                resetsAtEpochSeconds = 1795608000L,
                aiCreditsRemaining = 50.0,
            )
        )
        val obj = JSONObject(json)
        assertEquals("manual", obj.getString("source"))
        assertEquals(50.0, obj.getDouble("ai_credits_remaining"), 0.001)
        val bucket = obj.getJSONArray("buckets").getJSONObject(0)
        assertEquals("gemini-5h", bucket.getString("bucket_id"))
        assertEquals(76.5, bucket.getDouble("remaining_percent"), 0.001)
    }

    @Test
    fun timeFormattersProduceExpectedCountdowns() {
        val now = 1_700_000_000L
        assertEquals("待更新", TimeFormatters.formatCountdown(null, now))
        assertEquals("已到点·等待刷新", TimeFormatters.formatCountdown(now - 5, now))
        assertEquals("1天 2时 3分", TimeFormatters.formatCountdown(now + 86_400 + 7_200 + 180, now))
        assertEquals("≤1小时 紧急", TimeFormatters.creditUrgencyBadge(now + 1_800, now))
        assertEquals("≤24小时 提醒", TimeFormatters.creditUrgencyBadge(now + 12 * 3_600, now))
    }
}
