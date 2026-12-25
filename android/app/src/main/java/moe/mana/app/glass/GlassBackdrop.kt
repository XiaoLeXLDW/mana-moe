package moe.mana.app.glass

import android.os.Build
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import top.yukonga.miuix.kmp.blur.LayerBackdrop
import top.yukonga.miuix.kmp.blur.layerBackdrop
import top.yukonga.miuix.kmp.blur.rememberLayerBackdrop

@Stable
class GlassBackdrop internal constructor(internal val source: LayerBackdrop?) {
    internal var samplingConsumers by mutableIntStateOf(0)
}

@Composable
fun rememberGlassBackdrop(): GlassBackdrop {
    val source = if (Build.VERSION.SDK_INT >= 33) rememberLayerBackdrop() else null
    return remember(source) { GlassBackdrop(source) }
}

fun Modifier.glassBackdrop(backdrop: GlassBackdrop, enabled: Boolean = true): Modifier {
    if (Build.VERSION.SDK_INT < 33) return this
    val source = backdrop.source
    return if (enabled && source != null && backdrop.samplingConsumers > 0) layerBackdrop(source) else this
}
