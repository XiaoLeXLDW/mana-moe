package moe.mana.app.ui.theme

import android.os.Build
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import moe.mana.app.glass.GlassBackdrop
import moe.mana.app.glass.glassBackdrop
import moe.mana.app.glass.liquid.lens
import moe.mana.app.glass.liquid.vibrancy
import top.yukonga.miuix.kmp.blur.blur
import top.yukonga.miuix.kmp.blur.drawBackdrop

data class ManaPalette(
    val isDark: Boolean,
    val glassEnabled: Boolean,
    val bgTop: Color,
    val bgBottom: Color,
    val cardSurface: Color,
    val cardElevated: Color,
    val borderTop: Color,
    val borderBottom: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val manaCyan: Color,
    val codexGreen: Color,
    val geminiGold: Color,
    val warnAmber: Color,
    val critRed: Color,
    val chipBg: Color,
)

private val DarkManaPalette = ManaPalette(
    isDark = true,
    glassEnabled = true,
    bgTop = Color(0xFF0A101A),
    bgBottom = Color(0xFF070C14),
    cardSurface = Color(0xFF172030),
    cardElevated = Color(0xFF1D283C),
    borderTop = Color(0x4AD4EBFF),
    borderBottom = Color(0x169FB8DF),
    textPrimary = Color(0xFFF4F8FD),
    textSecondary = Color(0xFF9FB0C8),
    manaCyan = Color(0xFF00D4FF),
    codexGreen = Color(0xFF2FE5A7),
    geminiGold = Color(0xFFFFC13B),
    warnAmber = Color(0xFFFFA931),
    critRed = Color(0xFFFF5678),
    chipBg = Color(0x22FFFFFF),
)

private val LightManaPalette = ManaPalette(
    isDark = false,
    glassEnabled = true,
    bgTop = Color(0xFFEAF1FB),
    bgBottom = Color(0xFFE1EAF7),
    cardSurface = Color(0xFFFAFCFF),
    cardElevated = Color(0xFFFFFFFF),
    borderTop = Color(0xF0FFFFFF),
    borderBottom = Color(0x4580A0C9),
    textPrimary = Color(0xFF141D2A),
    textSecondary = Color(0xFF52647D),
    manaCyan = Color(0xFF008DC2),
    codexGreen = Color(0xFF10966B),
    geminiGold = Color(0xFFD68600),
    warnAmber = Color(0xFFD97706),
    critRed = Color(0xFFD93255),
    chipBg = Color(0x140D1A2B),
)

val LocalManaPalette = staticCompositionLocalOf { DarkManaPalette }
val LocalCardBackdrop = staticCompositionLocalOf<GlassBackdrop?> { null }

@Composable
fun ManaMoeTheme(
    followSystem: Boolean,
    forceDark: Boolean,
    glassEnabled: Boolean = true,
    content: @Composable () -> Unit,
) {
    val useDark = if (followSystem) isSystemInDarkTheme() else forceDark
    val base = if (useDark) DarkManaPalette else LightManaPalette
    val palette = base.copy(glassEnabled = glassEnabled && Build.VERSION.SDK_INT >= 33)
    val scheme = if (useDark) {
        darkColorScheme(
            primary = palette.manaCyan,
            secondary = palette.geminiGold,
            tertiary = palette.codexGreen,
            background = palette.bgBottom,
            surface = palette.cardSurface,
            onPrimary = Color(0xFF04131A),
            onBackground = palette.textPrimary,
            onSurface = palette.textPrimary,
            error = palette.critRed,
        )
    } else {
        lightColorScheme(
            primary = palette.manaCyan,
            secondary = palette.geminiGold,
            tertiary = palette.codexGreen,
            background = palette.bgBottom,
            surface = palette.cardSurface,
            onPrimary = Color.White,
            onBackground = palette.textPrimary,
            onSurface = palette.textPrimary,
            error = palette.critRed,
        )
    }
    CompositionLocalProvider(LocalManaPalette provides palette) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}

/** Luminous ambient aurora mesh captured into `skyBackdrop` so frosted glass cards visibly refract color. */
@Composable
fun ManaAmbientBackdrop(skyBackdrop: GlassBackdrop, glassActive: Boolean) {
    val p = LocalManaPalette.current
    Canvas(
        modifier = Modifier
            .fillMaxSize()
            .glassBackdrop(skyBackdrop, glassActive)
    ) {
        drawRect(Brush.verticalGradient(listOf(p.bgTop, p.bgBottom)))
        // Mana Cyan aurora orb (upper-left)
        val c1 = Offset(size.width * 0.08f, size.height * 0.20f)
        drawCircle(
            brush = Brush.radialGradient(
                listOf(p.manaCyan.copy(alpha = if (p.isDark) 0.24f else 0.30f), Color.Transparent),
                center = c1,
                radius = size.width * 0.85f,
            ),
            radius = size.width * 0.85f,
            center = c1,
        )
        // Gemini Star Gold glow (mid-right)
        val c2 = Offset(size.width * 0.96f, size.height * 0.46f)
        drawCircle(
            brush = Brush.radialGradient(
                listOf(p.geminiGold.copy(alpha = if (p.isDark) 0.18f else 0.26f), Color.Transparent),
                center = c2,
                radius = size.width * 0.78f,
            ),
            radius = size.width * 0.78f,
            center = c2,
        )
        // Codex Emerald / Deep Indigo orb (lower-left / bottom)
        val c3 = Offset(size.width * 0.22f, size.height * 0.88f)
        drawCircle(
            brush = Brush.radialGradient(
                listOf(p.codexGreen.copy(alpha = if (p.isDark) 0.17f else 0.24f), Color.Transparent),
                center = c3,
                radius = size.width * 0.88f,
            ),
            radius = size.width * 0.88f,
            center = c3,
        )
    }
}

/** True optical frosted Liquid Glass panel (API 33+ real backdrop blur + lens refraction; crisp fallback below 33). */
@Composable
fun Modifier.manaGlassCard(radiusDp: Int = 24, elevated: Boolean = false): Modifier {
    val p = LocalManaPalette.current
    val backdrop = LocalCardBackdrop.current
    val source = backdrop?.source
    val useOpticalGlass = Build.VERSION.SDK_INT >= 33 && p.glassEnabled && source != null
    val shape = RoundedCornerShape(radiusDp.dp)
    val base = if (elevated) p.cardElevated else p.cardSurface

    DisposableEffect(backdrop, useOpticalGlass) {
        if (useOpticalGlass && backdrop != null) backdrop.samplingConsumers++
        onDispose { if (useOpticalGlass && backdrop != null) backdrop.samplingConsumers-- }
    }

    val material = if (useOpticalGlass && source != null) {
        Modifier.drawBackdrop(
            backdrop = source,
            shape = { shape },
            effects = {
                vibrancy()
                blur(14.dp.toPx(), 14.dp.toPx())
                lens(8.dp.toPx(), 4.dp.toPx())
            },
            onDrawSurface = {
                drawRect(base.copy(alpha = if (p.isDark) (if (elevated) 0.56f else 0.48f) else (if (elevated) 0.62f else 0.54f)))
            },
        )
    } else {
        Modifier.background(base.copy(alpha = if (p.isDark) 0.90f else 0.94f), shape)
    }

    val rim = Brush.linearGradient(
        listOf(
            p.borderTop,
            p.manaCyan.copy(alpha = if (p.isDark) 0.22f else 0.16f),
            p.borderBottom,
        )
    )
    return this
        .shadow(
            elevation = if (p.isDark) 10.dp else 6.dp,
            shape = shape,
            ambientColor = Color.Black.copy(alpha = if (p.isDark) 0.20f else 0.05f),
            spotColor = Color.Black.copy(alpha = if (p.isDark) 0.26f else 0.08f),
        )
        .then(material)
        .border(1.dp, rim, shape)
}
