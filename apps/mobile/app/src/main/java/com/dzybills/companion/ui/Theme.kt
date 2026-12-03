package com.dzybills.companion.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

private val CompanionColors = lightColorScheme(
    primary = Color(0xFF166534),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFDCF1DF),
    onPrimaryContainer = Color(0xFF163C22),
    secondary = Color(0xFF245E77),
    secondaryContainer = Color(0xFFDCECF3),
    onSecondaryContainer = Color(0xFF173B4D),
    background = Color(0xFFF5F8F5),
    onBackground = Color(0xFF18251C),
    surface = Color.White,
    onSurface = Color(0xFF18251C),
    surfaceVariant = Color(0xFFE8EFE8),
    onSurfaceVariant = Color(0xFF455348),
    outline = Color(0xFF718274),
    error = Color(0xFFB3261E),
    errorContainer = Color(0xFFFCE5E1),
    onErrorContainer = Color(0xFF641A15),
)

@Composable
fun CompanionTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = CompanionColors, typography = Typography(), content = content)
}
