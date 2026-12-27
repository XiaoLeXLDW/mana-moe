package moe.mana.app

import moe.mana.app.glass.settleGlassDrag
import org.junit.Assert.assertEquals
import org.junit.Test

class GlassGestureTest {
    @Test
    fun cancellationRestoresSelectionWithoutNavigating() {
        val target = settleGlassDrag(selectedIndex = 2, tabsCount = 4, targetValue = null) {
            error("Cancelled drag selected tab $it")
        }
        assertEquals(2, target)
    }

    @Test
    fun dragWithinCurrentTabDoesNotReselectIt() {
        val target = settleGlassDrag(selectedIndex = 2, tabsCount = 4, targetValue = 2.49f) {
            error("Short drag reselected tab $it")
        }
        assertEquals(2, target)
    }

    @Test
    fun dragAcrossMidpointSelectsDestinationOnce() {
        val selections = mutableListOf<Int>()
        val target = settleGlassDrag(selectedIndex = 2, tabsCount = 4, targetValue = 2.51f) {
            selections.add(it)
        }
        assertEquals(3, target)
        assertEquals(listOf(3), selections)
    }
}
