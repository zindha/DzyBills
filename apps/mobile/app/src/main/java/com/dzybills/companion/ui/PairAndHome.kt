package com.dzybills.companion.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import com.dzybills.companion.BuildConfig
import com.dzybills.companion.CompanionState
import com.dzybills.companion.CompanionViewModel
import com.dzybills.companion.Screen

@Composable
fun PairScreen(state: CompanionState, model: CompanionViewModel, scan: () -> Unit, photo: () -> Unit) {
    val enabled = state.busy == null
    Heading("Connect to your counter")
    Text("Open companion pairing on the desktop. Keep both devices on the same trusted Wi-Fi.", style = MaterialTheme.typography.bodyLarge)
    PrimaryAction("Scan desktop QR", enabled, scan)
    SecondaryAction("Read QR from a photo", enabled, photo)
    HorizontalDivider()
    Text("Or enter pairing details", style = MaterialTheme.typography.titleMedium)
    OutlinedTextField(value = state.baseUrl, onValueChange = model::setPairUrl, enabled = enabled, modifier = Modifier.fillMaxWidth(), label = { Text("Desktop URL") },
        placeholder = { Text("https://192.168.1.12:7345") }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri))
    OutlinedTextField(value = state.pairingToken, onValueChange = model::setPairToken, enabled = enabled, modifier = Modifier.fillMaxWidth(), label = { Text("One-time pairing token") },
        singleLine = true, visualTransformation = PasswordVisualTransformation(), keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password))
    OutlinedTextField(value = state.deviceName, onValueChange = model::setDeviceName, enabled = enabled, modifier = Modifier.fillMaxWidth(), label = { Text("This phone's name") }, singleLine = true)
    PrimaryAction("Pair with desktop", enabled && state.baseUrl.isNotBlank() && state.pairingToken.isNotBlank() && state.deviceName.isNotBlank(), model::pair)
    Text("Scan directly from your desktop or copy the full code including the fingerprint after the dot. Check the HTTPS address before pairing.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
fun HomeScreen(state: CompanionState, model: CompanionViewModel) {
    val enabled = state.busy == null
    Heading("Camera companion")
    ConnectionCard(state)
    SecondaryAction(if (state.connected == false) "Retry connection" else "Check connection", enabled, model::checkConnection)
    if (state.pendingWrites.isNotEmpty()) {
        Text("${state.pendingWrites.size} offline write(s) waiting for the desktop", style = MaterialTheme.typography.titleMedium)
        SecondaryAction("Sync pending sales/returns", enabled, model::syncPendingWrites)
        state.pendingWrites.forEach { write ->
            OutlinedCard(Modifier.fillMaxWidth()) {
                Row(Modifier.fillMaxWidth().padding(12.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                    Text(write.label.ifBlank { write.kind }, modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                    TextButton(onClick = { model.discardPendingWrite(write.id) }, enabled = enabled) { Text("Discard") }
                }
            }
        }
    }
    HomeAction("Start phone sale", "விற்பனை · Build a bill and post it from this phone", enabled) { model.navigate(Screen.SALE) }
    HomeAction("Add stock", "இருப்பு · Barcode, batch, expiry and cost", enabled) { model.navigate(Screen.STOCK) }
    HomeAction("Stock audit", "சரிபார்ப்பு · Count batches from the shelf", enabled) { model.navigate(Screen.AUDIT) }
    HomeAction("Scan purchase bill", "பில் · Photograph pages and read text on phone", enabled) { model.navigate(Screen.BILL) }
    HomeAction("Return a sale", "திரும்புதல் · Load an invoice and restore stock", enabled) { model.navigate(Screen.RETURNS) }
    if (state.pages.isNotEmpty()) Text("${state.pages.size} bill page(s) saved on this phone. Open Bill to continue.", style = MaterialTheme.typography.bodyMedium)
    UploadHistory(state, model)
}

@Composable
private fun HomeAction(title: String, description: String, enabled: Boolean, onClick: () -> Unit) {
    OutlinedCard(onClick = onClick, enabled = enabled, modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(title, style = MaterialTheme.typography.titleLarge, color = MaterialTheme.colorScheme.primary)
            Text(description, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

@Composable
fun ConnectionCard(state: CompanionState) {
    val session = state.session ?: return
    Surface(shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.surfaceVariant) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(session.tenantName, style = MaterialTheme.typography.titleMedium)
            Text(session.branchName, style = MaterialTheme.typography.bodyLarge)
            Text(when (state.connected) { true -> "Desktop reachable"; false -> "Desktop offline or unavailable"; null -> "Paired · connection not checked" }, style = MaterialTheme.typography.labelLarge)
            Text(session.baseUrl, style = MaterialTheme.typography.bodySmall)
        }
    }
}

@Composable
fun UploadHistory(state: CompanionState, model: CompanionViewModel) {
    Heading("Recent bill uploads", MaterialTheme.typography.titleLarge)
    if (state.uploads.isEmpty()) Text("No bills uploaded yet. Accepted uploads and their desktop status appear here.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    else {
        SecondaryAction("Refresh bill status", state.busy == null, model::refreshUploads)
        state.uploads.forEach { receipt ->
            OutlinedCard(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(receipt.status.replace('_', ' '), style = MaterialTheme.typography.titleMedium)
                    Text("Upload ${receipt.uploadId}", style = MaterialTheme.typography.bodySmall)
                    if (receipt.message.isNotBlank()) Text(receipt.message, style = MaterialTheme.typography.bodyMedium)
                    receipt.lineCount?.let { Text("$it draft line(s) · Review on desktop", style = MaterialTheme.typography.bodyMedium) }
                }
            }
        }
    }
}

@Composable
fun SettingsScreen(state: CompanionState, model: CompanionViewModel) {
    val enabled = state.busy == null
    var confirmUnpair by remember { mutableStateOf(false) }
    Heading("Paired desktop")
    ConnectionCard(state)
    Text("To change server URL, unpair and pair with the new desktop.", style = MaterialTheme.typography.bodyMedium)
    OutlinedTextField(value = state.deviceName, onValueChange = model::setDeviceName, enabled = enabled, label = { Text("Device name") }, singleLine = true, modifier = Modifier.fillMaxWidth(),
        supportingText = { Text("Sent to the desktop the next time you pair.") })
    Text("DzyBills Companion ${BuildConfig.VERSION_NAME}", style = MaterialTheme.typography.titleMedium)
    state.session?.expiresAt?.let { Text("Pairing expiry: $it", style = MaterialTheme.typography.bodySmall) }
    HorizontalDivider()
    Heading("Your bill stays in your pharmacy", MaterialTheme.typography.titleLarge)
    Text("OCR runs on this phone. Images, extracted text and barcode requests go only to the paired desktop. Draft pages are held in private phone storage until accepted or removed.", style = MaterialTheme.typography.bodyLarge)
    Text("English print and numbers work best. Tamil handwriting is not reliably recognized. Review every purchase draft on the desktop.", style = MaterialTheme.typography.bodyMedium)
    Text("Google Play services is needed for camera barcode scanning and may download its scanner module. Pair over trusted Wi-Fi using the HTTPS code shown on your desktop.", style = MaterialTheme.typography.bodyMedium)
    SecondaryAction("Unpair this phone", enabled) { confirmUnpair = true }
    if (confirmUnpair) AlertDialog(onDismissRequest = { confirmUnpair = false }, title = { Text("Unpair this phone?") },
        text = { Text("This removes its local device token, saved bill pages and upload history. Revoke the device on desktop if needed.") },
        confirmButton = { TextButton(onClick = { confirmUnpair = false; model.unpair() }) { Text("Unpair") } },
        dismissButton = { TextButton(onClick = { confirmUnpair = false }) { Text("Keep pairing") } })
}
