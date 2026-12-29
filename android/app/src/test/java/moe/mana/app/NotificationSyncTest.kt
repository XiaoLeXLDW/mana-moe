package moe.mana.app

import moe.mana.app.model.ManaEvent
import moe.mana.app.model.ManaJson
import moe.mana.app.notify.ManaNotifier
import moe.mana.app.notify.fcmEventId
import moe.mana.app.sync.shouldRetrySync
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class NotificationSyncTest {
    private val now = 1_700_000_000L

    private fun event(id: String, at: Long = now, priority: Int = 3) = ManaEvent(
        eventId = id,
        provider = "codex",
        kind = "drop",
        priority = priority,
        title = "提醒 $id",
        message = "消息 $id",
        createdAt = at,
        deliveredNtfy = true,
    )

    @Test
    fun largeBatchAcknowledgesEachSuccessfulChannelAndRetriesTheGap() {
        val events = (0..7).map {
            event("e$it", now - it, priority = if (it == 6 || it == 2) 4 else 3)
        }
        val posts = mutableListOf<ManaEvent>()
        val first = ManaNotifier.deliverUnseen(events, emptySet(), now) {
            posts += it
            it.priority == 3
        }
        assertEquals(2, posts.size)
        assertTrue(posts.single { it.priority == 3 }.title.contains("6"))
        assertEquals(setOf("e0", "e1", "e3", "e4", "e5", "e7"), first.deliveredIds)
        assertEquals(now - 8, first.ntfySince)

        val replay = events.filter { it.createdAt > first.ntfySince!! }
        val second = ManaNotifier.deliverUnseen(replay, first.deliveredIds, now) { true }
        assertEquals(setOf("e2", "e6"), second.deliveredIds)
        assertEquals(now - 1, second.ntfySince)
    }

    @Test
    fun failedSummaryLeavesTheWholeBatchPending() {
        val events = (1..8).map { event("e$it") }
        val first = ManaNotifier.deliverUnseen(events, emptySet(), now) { false }
        assertTrue(first.deliveredIds.isEmpty())
        assertNull(first.ntfySince)
        val second = ManaNotifier.deliverUnseen(events, first.deliveredIds, now) { true }
        assertEquals(events.map { it.eventId }.toSet(), second.deliveredIds)
        assertEquals(now - 1, second.ntfySince)
    }

    @Test
    fun sameSecondRetryAndLateArrivalPreserveDistinctIdsEvenWhenHashesCollide() {
        val a = event("Aa")
        val b = event("BB")
        assertEquals(a.eventId.hashCode(), b.eventId.hashCode())
        val posts = mutableListOf<String>()
        val first = ManaNotifier.deliverUnseen(listOf(a, a, b), emptySet(), now) {
            posts += it.eventId
            it != b
        }
        assertEquals(listOf("Aa", "BB"), posts)
        assertEquals(setOf("Aa"), first.deliveredIds)
        assertEquals(now - 1, first.ntfySince)
        val replay = listOf(a, b, event("late")).filter { it.createdAt > first.ntfySince!! }
        val second = ManaNotifier.deliverUnseen(replay, first.deliveredIds, now) { true }
        assertEquals(setOf("BB", "late"), second.deliveredIds)
    }

    @Test
    fun seenBusinessIdSuppressesSnapshotAndNtfyDuplicatesButConfirmsTheCursor() {
        val snapshot = ManaJson.parseEventsArray(JSONArray("""[{"event_id":"shared","created_at":$now}]"""))
        val ntfy = ManaJson.parseNtfyNdjson(
            """{"event":"message","id":"transport","event_id":"shared","time":$now}"""
        )
        val businessId = fcmEventId(" shared ", "fcm-transport")
        assertEquals("shared", businessId)
        assertEquals("fcm:transport", fcmEventId("null", "transport"))
        val fcm = ManaNotifier.deliverUnseen(listOf(event(businessId)), emptySet(), now) { true }
        val replay = ManaNotifier.deliverUnseen(snapshot + ntfy, fcm.deliveredIds, now) {
            error("Posted duplicate ${it.eventId}")
        }
        assertTrue(replay.deliveredIds.isEmpty())
        assertEquals(now - 1, replay.ntfySince)
    }

    @Test
    fun radarMarkersTakePrecedenceOverGeminiAndCodexQuotaTitles() {
        val events = ManaJson.parseNtfyNdjson("""
            {"event":"message","id":"one","time":$now,"priority":4,"title":"Radar · Gemini 重置公告"}
            {"event":"message","id":"two","time":$now,"priority":4,"title":"Antigravity RADAR","message":"重置卡已发放"}
            {"event":"message","id":"three","time":$now,"priority":4,"title":"Gemini","message":"重置雷达 · Gemini\n服务异常"}
            {"event":"message","id":"four","time":$now,"priority":4,"title":"Codex","message":"Codex 站方重置台账\n恢复"}
            {"event":"message","id":"five","time":$now,"priority":4,"title":"Gemini","tags":["bell","radar"]}
            {"event":"message","id":"six","time":$now,"priority":3,"title":"Gemini 雷达预告"}
            {"event":"message","id":"seven","time":$now,"priority":3,"title":"Gemini 额度已重置"}
            {"event":"message","id":"eight","time":$now,"priority":4,"title":"Codex 额度下降提醒"}
        """.trimIndent())
        val byId = events.associateBy { it.eventId }
        assertEquals(8, events.size)
        assertEquals(6, events.count { it.provider == "radar" })
        assertEquals("radar", byId.getValue("ntfy:one").provider)
        assertEquals("reset_ledger", byId.getValue("ntfy:one").kind)
        assertEquals("antigravity", byId.getValue("ntfy:seven").provider)
        assertEquals("codex", byId.getValue("ntfy:eight").provider)
        assertEquals("mana_radar", ManaNotifier.CHANNEL_RADAR)
        val delivery = ManaNotifier.deliverUnseen(events, emptySet(), now) { true }
        assertEquals(byId.keys - "ntfy:six", delivery.deliveredIds)
    }

    @Test
    fun geminiRadarFromCompanionHasOneIdentityAcrossNtfyFcmAndSnapshot() {
        val wire = JSONObject(File("../../server/fixtures/radar-notification.json").readText())
        val published = wire.getJSONObject("ntfy")
        val event = wire.getJSONObject("event").put("created_at", published.getLong("time"))
        val expected = ManaJson.parseEventsArray(JSONArray().put(event)).single()
        val received = ManaJson.parseNtfyNdjson(published.toString()).single()
        assertEquals("radar", received.provider)
        assertEquals(expected.copy(deliveredNtfy = true), received)
        val fcm = fcmEventId(event.getString("event_id"), "transport")
        val replay = ManaNotifier.deliverUnseen(listOf(expected, received), setOf(fcm), expected.createdAt) {
            error("Duplicate notification")
        }
        assertEquals(expected.createdAt - 1, replay.ntfySince)
        published.put("sequence_id", "unrelated")
        assertEquals("ntfy:example12345", ManaJson.parseNtfyNdjson(published.toString()).single().eventId)
    }

    @Test
    fun pcRadarHeaderKeepsTheProviderAndInfersTheKindFromTheOriginalTitle() {
        val events = ManaJson.parseNtfyNdjson("""
            {"event":"message","id":"reset","time":$now,"priority":4,"title":"Mana Moe Radar","message":"Radar · Antigravity 重置卡（原帖已验）\n示例"}
            {"event":"message","id":"incident","time":$now,"priority":4,"title":"Mana Moe Radar","message":"Radar · Gemini 官方服务异常\n示例"}
            {"event":"message","id":"digest","time":$now,"priority":4,"title":"Mana Moe Radar","message":"Radar · 重要情报（2 条）\n示例"}
        """.trimIndent())
        assertEquals(3, events.size)
        assertTrue(events.all { it.provider == "radar" && it.priority == 4 })
        assertEquals(
            mapOf("ntfy:reset" to "reset_ledger", "ntfy:incident" to "news", "ntfy:digest" to "radar_digest"),
            events.associate { it.eventId to it.kind },
        )
    }

    @Test
    fun stillFiltersOldMessagesAndLowPriorityRadar() {
        val events = listOf(
            event("old", now - 6 * 3600 - 1),
            event("boundary", now - 6 * 3600),
            event("normal").copy(provider = "radar"),
            event("high", priority = 4).copy(provider = "radar"),
        )
        val result = ManaNotifier.deliverUnseen(events, emptySet(), now) { true }
        assertEquals(setOf("boundary", "high"), result.deliveredIds)
    }

    @Test
    fun onlyTransientFailuresGetUpToThreeRetries() {
        assertFalse(shouldRetrySync(retryable = false, runAttemptCount = 0))
        for (attempt in 0..2) assertTrue(shouldRetrySync(retryable = true, runAttemptCount = attempt))
        assertFalse(shouldRetrySync(retryable = true, runAttemptCount = 3))
        assertFalse(shouldRetrySync(retryable = true, runAttemptCount = 10))
    }
}
