package com.dzybills.companion.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import com.dzybills.companion.CompanionViewModel
import com.dzybills.companion.R
import com.dzybills.companion.Screen

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CompanionApp(model: CompanionViewModel, onScan: (String) -> Unit, onBarcodePhoto: (String) -> Unit, onCamera: () -> Unit, onPhoto: () -> Unit, onPackPhoto: (String) -> Unit) {
    val state = model.state
    val enabled = state.busy == null
    val title = when (state.screen) {
        Screen.PAIR -> "Pair phone"
        Screen.HOME -> "DzyBills"
        Screen.SALE -> "Phone sale · விற்பனை"
        Screen.STOCK -> "Add stock · இருப்பு"
        Screen.AUDIT -> "Stock audit · சரிபார்ப்பு"
        Screen.BILL -> "Scan bill · பில்"
        Screen.RETURNS -> "Return a sale · திரும்புதல்"
        Screen.SETTINGS -> "Settings"
    }
    BackHandler(state.screen !in setOf(Screen.PAIR, Screen.HOME)) { if (enabled) model.navigate(Screen.HOME) }
    Scaffold(
        topBar = {
            TopAppBar(title = { Heading(title, MaterialTheme.typography.titleLarge) }, navigationIcon = {
                if (state.screen !in setOf(Screen.PAIR, Screen.HOME)) TextButton(onClick = { model.navigate(Screen.HOME) }, enabled = enabled) { Text("Back") }
            }, colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background))
        },
        bottomBar = {
            if (state.session != null) NavigationBar(containerColor = MaterialTheme.colorScheme.surface) {
                listOf(Triple(Screen.HOME, "Home", R.drawable.ic_home), Triple(Screen.BILL, "Bill", R.drawable.ic_bill), Triple(Screen.SETTINGS, "Settings", R.drawable.ic_settings)).forEach { (screen, label, icon) ->
                    NavigationBarItem(selected = state.screen == screen || screen == Screen.HOME && state.screen in setOf(Screen.SALE, Screen.STOCK, Screen.RETURNS),
                        onClick = { model.navigate(screen) }, enabled = enabled, label = { Text(label) }, icon = { Icon(painterResource(icon), contentDescription = null) })
                }
            }
        },
        containerColor = MaterialTheme.colorScheme.background,
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding).imePadding(), contentAlignment = Alignment.TopCenter) {
            Column(Modifier.widthIn(max = 640.dp).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 16.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp)) {
                if (state.busy != null) Surface(shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.surfaceVariant) {
                    Column(Modifier.padding(16.dp).fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(state.busy, style = MaterialTheme.typography.bodyMedium)
                        val progress = state.progress
                        if (progress == null) LinearProgressIndicator(Modifier.fillMaxWidth())
                        else {
                            LinearProgressIndicator(progress = { progress.coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth())
                            Text(if (progress >= 1f) "Bytes sent · waiting for desktop response" else "${(progress * 100).toInt()}% sent", style = MaterialTheme.typography.labelMedium)
                        }
                    }
                }
                state.error?.let { MessageBox(it, error = true, onDismiss = model::clearMessage) }
                state.notice?.let { MessageBox(it, error = false, onDismiss = model::clearMessage) }
                when (state.screen) {
                    Screen.PAIR -> PairScreen(state, model, { onScan("pair") }, { onBarcodePhoto("pair") })
                    Screen.HOME -> HomeScreen(state, model)
                    Screen.SALE -> SaleScreen(state, model, { onScan("sale") }, { onBarcodePhoto("sale") }, onPackPhoto)
                    Screen.STOCK -> StockScreen(state, model, { onScan("stock") }, { onBarcodePhoto("stock") }, onPackPhoto)
                    Screen.AUDIT -> AuditScreen(state, model, { onScan("stock") }, { onBarcodePhoto("stock") })
                    Screen.BILL -> BillScreen(state, model, onCamera, onPhoto)
                    Screen.RETURNS -> ReturnScreen(state, model)
                    Screen.SETTINGS -> SettingsScreen(state, model)
                }
                Spacer(Modifier.height(8.dp))
            }
        }
    }
}

@Composable
fun Heading(text: String, style: TextStyle = MaterialTheme.typography.headlineMedium) {
    Text(text, modifier = Modifier.semantics { heading() }, style = style)
}

@Composable
fun MessageBox(message: String, error: Boolean, onDismiss: (() -> Unit)? = null) {
    Surface(color = if (error) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.primaryContainer,
        contentColor = if (error) MaterialTheme.colorScheme.onErrorContainer else MaterialTheme.colorScheme.onPrimaryContainer,
        shape = MaterialTheme.shapes.medium) {
        Column(Modifier.fillMaxWidth().padding(16.dp).semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(message, style = MaterialTheme.typography.bodyMedium)
            if (onDismiss != null) TextButton(onClick = onDismiss, contentPadding = PaddingValues(horizontal = 0.dp)) { Text("Dismiss") }
        }
    }
}

@Composable
fun PrimaryAction(label: String, enabled: Boolean = true, onClick: () -> Unit) {
    Button(onClick = onClick, enabled = enabled, modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp), shape = MaterialTheme.shapes.medium,
        contentPadding = PaddingValues(16.dp)) { Text(label, style = MaterialTheme.typography.titleSmall) }
}

@Composable
fun SecondaryAction(label: String, enabled: Boolean = true, onClick: () -> Unit) {
    OutlinedButton(onClick = onClick, enabled = enabled, modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp), shape = MaterialTheme.shapes.medium,
        contentPadding = PaddingValues(16.dp)) { Text(label) }
}
