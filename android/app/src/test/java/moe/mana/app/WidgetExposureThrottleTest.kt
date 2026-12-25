package moe.mana.app

import moe.mana.app.widget.WidgetExposureThrottle
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WidgetExposureThrottleTest {
    @Test
    fun onlySyncsWhenCacheIsOlderThanThirtySeconds() {
        val throttle = WidgetExposureThrottle()

        assertFalse(throttle.shouldEnqueue(lastSyncAtSeconds = 1_000, nowSeconds = 1_029, elapsedMillis = 0))
        assertFalse(throttle.shouldEnqueue(lastSyncAtSeconds = 1_000, nowSeconds = 1_030, elapsedMillis = 1_000))
        assertTrue(throttle.shouldEnqueue(lastSyncAtSeconds = 1_000, nowSeconds = 1_031, elapsedMillis = 2_000))
    }

    @Test
    fun throttlesRepeatedExposureEvenWhenNoSyncHasSucceeded() {
        val throttle = WidgetExposureThrottle()

        assertTrue(throttle.shouldEnqueue(lastSyncAtSeconds = 0, nowSeconds = 1_000, elapsedMillis = 0))
        assertFalse(throttle.shouldEnqueue(lastSyncAtSeconds = 0, nowSeconds = 1_000, elapsedMillis = 1))
        assertFalse(throttle.shouldEnqueue(lastSyncAtSeconds = 0, nowSeconds = 1_029, elapsedMillis = 29_999))
        assertTrue(throttle.shouldEnqueue(lastSyncAtSeconds = 0, nowSeconds = 1_030, elapsedMillis = 30_000))
    }

    @Test
    fun canRecoverWhenWallClockMovesBehindLastSync() {
        val throttle = WidgetExposureThrottle()

        assertTrue(throttle.shouldEnqueue(lastSyncAtSeconds = 1_100, nowSeconds = 1_000, elapsedMillis = 5_000))
        assertFalse(throttle.shouldEnqueue(lastSyncAtSeconds = 1_100, nowSeconds = 990, elapsedMillis = 6_000))
    }
}
