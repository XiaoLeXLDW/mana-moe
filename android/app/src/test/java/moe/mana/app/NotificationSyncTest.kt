package moe.mana.app

import moe.mana.app.model.ManaEvent
import moe.mana.app.model.ManaJson
import moe.mana.app.notify.ManaNotifier
import moe.mana.app.notify.fcmEventId
import moe.mana.app.sync.shouldRetrySync
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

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
