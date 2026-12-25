package moe.mana.app

import moe.mana.app.data.ManaApiClient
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
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL

class ManaContractTest {

    private class StubConnection(url: URL, private val status: Int) : HttpURLConnection(url) {
        override fun connect() = Unit
        override fun disconnect() = Unit
        override fun usingProxy() = false
        override fun getResponseCode() = status
        override fun getInputStream() = "{}".byteInputStream()
        override fun getOutputStream() = ByteArrayOutputStream()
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
        assertFalse(ManaJson.parseSnapshot("{}").daemon.ntfyEnabled)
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
        val json = ManaJson.buildSettingsPatchJson(
            DaemonSettings(ntfyMode = NtfyMode.OFF, fallbackTimeoutSeconds = 240)
        )
        val obj = JSONObject(json)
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
