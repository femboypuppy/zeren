package sh.zeren.link.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.background
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.shape.RoundedCornerShape

/**
 * Zeren's calm look: warm paper in light, near-black in dark, one violet accent, generous spacing and soft corners.
 * Contrast pairs are chosen to clear WCAG AA (4.5:1) for body text in both themes.
 */
private val LightColors = lightColorScheme(
    primary = Color(0xFF4B36D6), onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFE6E2FB), onPrimaryContainer = Color(0xFF1E1470),
    background = Color(0xFFFAF9F6), onBackground = Color(0xFF141418),
    surface = Color(0xFFFAF9F6), onSurface = Color(0xFF141418),
    surfaceVariant = Color(0xFFF0EEE8), onSurfaceVariant = Color(0xFF55555C),
    surfaceContainer = Color(0xFFF3F1EB), surfaceContainerHigh = Color(0xFFECE9E1), surfaceContainerLowest = Color(0xFFFFFFFF),
    outline = Color(0xFF8A8A92), outlineVariant = Color(0xFFDDDAD1),
    error = Color(0xFFB3261E), onError = Color(0xFFFFFFFF), errorContainer = Color(0xFFF9DEDC), onErrorContainer = Color(0xFF410E0B),
)

private val DarkColors = darkColorScheme(
    primary = Color(0xFFB4A9FF), onPrimary = Color(0xFF21176B),
    primaryContainer = Color(0xFF33297F), onPrimaryContainer = Color(0xFFE6E2FB),
    background = Color(0xFF0E0E10), onBackground = Color(0xFFF1EFE9),
    surface = Color(0xFF0E0E10), onSurface = Color(0xFFF1EFE9),
    surfaceVariant = Color(0xFF1B1B1F), onSurfaceVariant = Color(0xFFB8B8BE),
    surfaceContainer = Color(0xFF161619), surfaceContainerHigh = Color(0xFF212125), surfaceContainerLowest = Color(0xFF09090A),
    outline = Color(0xFF8D8D95), outlineVariant = Color(0xFF2E2E33),
    error = Color(0xFFF2B8B5), onError = Color(0xFF601410), errorContainer = Color(0xFF8C1D18), onErrorContainer = Color(0xFFF9DEDC),
)

@Immutable
class Spacing(val xs: Dp = 4.dp, val s: Dp = 8.dp, val m: Dp = 16.dp, val l: Dp = 24.dp, val xl: Dp = 32.dp)

/** Never below the 48 dp touch target the Material and Android guidelines ask for. */
val MinTouch = 48.dp

val LocalSpacing = staticCompositionLocalOf { Spacing() }

private val Sans = FontFamily.Default

private val Type = Typography(
    headlineLarge = TextStyle(fontFamily = Sans, fontWeight = FontWeight.SemiBold, fontSize = 30.sp, lineHeight = 38.sp, letterSpacing = (-0.4).sp),
    headlineMedium = TextStyle(fontFamily = Sans, fontWeight = FontWeight.SemiBold, fontSize = 24.sp, lineHeight = 32.sp, letterSpacing = (-0.2).sp),
    titleLarge = TextStyle(fontFamily = Sans, fontWeight = FontWeight.SemiBold, fontSize = 20.sp, lineHeight = 28.sp),
    titleMedium = TextStyle(fontFamily = Sans, fontWeight = FontWeight.Medium, fontSize = 16.sp, lineHeight = 24.sp),
    bodyLarge = TextStyle(fontFamily = Sans, fontSize = 16.sp, lineHeight = 25.sp),
    bodyMedium = TextStyle(fontFamily = Sans, fontSize = 14.sp, lineHeight = 21.sp),
    bodySmall = TextStyle(fontFamily = Sans, fontSize = 12.sp, lineHeight = 17.sp),
    labelLarge = TextStyle(fontFamily = Sans, fontWeight = FontWeight.Medium, fontSize = 14.sp, lineHeight = 20.sp),
    labelMedium = TextStyle(fontFamily = Sans, fontWeight = FontWeight.Medium, fontSize = 12.sp, lineHeight = 16.sp),
)

val Mono = TextStyle(fontFamily = FontFamily.Monospace, fontSize = 13.sp, lineHeight = 19.sp)

private val Soft = Shapes(
    extraSmall = RoundedCornerShape(8.dp), small = RoundedCornerShape(12.dp), medium = RoundedCornerShape(16.dp),
    large = RoundedCornerShape(24.dp), extraLarge = RoundedCornerShape(32.dp),
)

@Composable
fun ZerenTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = if (dark) DarkColors else LightColors, typography = Type, shapes = Soft, content = content)
}

/** Zeren's mark: a three-by-three grid of dots. */
@Composable
fun ZerenMark(size: Dp = 48.dp, color: Color = MaterialTheme.colorScheme.onBackground, description: String? = null) {
    val dot = size / 6
    val cell = Modifier.size(dot).background(color, CircleShape)
    Column(
        Modifier.size(size).semantics { description?.let { contentDescription = it } },
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        repeat(3) {
            Row(Modifier.size(size, dot), horizontalArrangement = Arrangement.SpaceBetween) {
                repeat(3) { Box(cell) }
            }
        }
    }
}
