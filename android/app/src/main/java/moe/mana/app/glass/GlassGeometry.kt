package moe.mana.app.glass

internal object GlassGeometry {
    fun canRefract(sdk: Int, hardwareAccelerated: Boolean, enabled: Boolean): Boolean =
        sdk >= 33 && hardwareAccelerated && enabled

    fun canSample(sdk: Int, hardwareAccelerated: Boolean, enabled: Boolean, reduceMotion: Boolean): Boolean =
        canRefract(sdk, hardwareAccelerated, enabled) && !reduceMotion
}
