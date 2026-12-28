package moe.mana.app

import com.sun.net.httpserver.HttpServer
import moe.mana.app.data.Endpoint
import moe.mana.app.data.MAX_RESPONSE_BYTES
import moe.mana.app.data.ManaApiClient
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
import moe.mana.app.ui.lowestDisplayQuota
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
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
