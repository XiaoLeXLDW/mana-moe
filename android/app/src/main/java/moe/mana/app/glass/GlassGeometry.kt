package moe.mana.app.glass

import kotlin.math.roundToInt

internal fun settleGlassDrag(
    selectedIndex: Int,
    tabsCount: Int,
    targetValue: Float?,
    onSelected: (Int) -> Unit,
): Int {
    if (targetValue == null || !targetValue.isFinite()) return selectedIndex
    val target = targetValue.roundToInt().coerceIn(0, tabsCount - 1)
    if (target != selectedIndex) onSelected(target)
    return target
}

internal object GlassGeometry {
    fun canRefract(sdk: Int, hardwareAccelerated: Boolean, enabled: Boolean): Boolean =
        sdk >= 33 && hardwareAccelerated && enabled

    fun canSample(sdk: Int, hardwareAccelerated: Boolean, enabled: Boolean, reduceMotion: Boolean): Boolean =
        canRefract(sdk, hardwareAccelerated, enabled) && !reduceMotion
}
