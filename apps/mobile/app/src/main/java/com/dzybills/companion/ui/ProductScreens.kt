package com.dzybills.companion.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.dzybills.companion.CompanionState
import com.dzybills.companion.CompanionViewModel
import com.dzybills.companion.core.Money
import java.time.LocalDate

@Composable
fun SaleScreen(state: CompanionState, model: CompanionViewModel, scan: () -> Unit, photo: () -> Unit) {
    val enabled = state.busy == null
    Text("Add to the desktop cart", style = MaterialTheme.typography.headlineSmall)
    Text("Scan a product. Repeating the same barcode adds one to its pending quantity. Tap Send when ready.", style = MaterialTheme.typography.bodyMedium)
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
        Text("Keep scanning", modifier = Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
        Switch(checked = state.continuous, onCheckedChange = model::setContinuous, enabled = enabled)
    }
    Text("With Keep scanning on, the Google scanner opens again after each match. Cancel the scanner to review quantity and send.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    BarcodeEntry(state, scan, photo) { model.acceptBarcode(it, "sale") }
    MedicineMatch(state)
    if (state.selection.barcode.isNotBlank()) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedButton(onClick = { model.changeQty(-1) }, enabled = enabled && state.selection.qty > 1, modifier = Modifier.sizeIn(minWidth = 56.dp, minHeight = 52.dp)) { Text("−", style = MaterialTheme.typography.titleLarge) }
            Text("Qty ${state.selection.qty}", style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
            OutlinedButton(onClick = { model.changeQty(1) }, enabled = enabled && state.selection.qty < 9999, modifier = Modifier.sizeIn(minWidth = 56.dp, minHeight = 52.dp)) { Text("+", style = MaterialTheme.typography.titleLarge) }
        }
        PrimaryAction("Send ${state.selection.qty} to sale cart", enabled && state.lookup?.found == true && state.lookup.needsBatch == false, model::sendSale)
        SecondaryAction("Check selected barcode again", enabled) { model.acceptBarcode(state.selection.barcode, "sale", incrementQuantity = false) }
    }
    Text("A sale is only added after the desktop accepts it. Complete payment and batch decisions at the counter.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun BarcodeEntry(state: CompanionState, scan: () -> Unit, photo: () -> Unit, manual: (String) -> Unit) {
    val enabled = state.busy == null
    var typed by rememberSaveable(state.screen) { mutableStateOf("") }
    PrimaryAction("Scan product barcode", enabled, scan)
    SecondaryAction("Read barcode from photo", enabled, photo)
    OutlinedTextField(value = typed, onValueChange = { typed = it.take(256) }, enabled = enabled, label = { Text("Or type barcode") },
        modifier = Modifier.fillMaxWidth(), singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Ascii))
    SecondaryAction("Check typed barcode", enabled && typed.isNotBlank()) { manual(typed) }
}

@Composable
private fun MedicineMatch(state: CompanionState) {
    if (state.selection.barcode.isBlank()) return
    OutlinedCard(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(state.selection.barcode, style = MaterialTheme.typography.labelLarge)
            val medicine = state.lookup?.medicine
            Text(medicine?.name ?: when (state.lookup?.found) { true -> "Medicine matched"; false -> "No matching medicine"; null -> "Medicine not checked" }, style = MaterialTheme.typography.titleLarge)
            if (medicine != null) {
                Text("${medicine.pack} · MRP ${Money.display(medicine.mrpPaise)}", style = MaterialTheme.typography.bodyMedium)
                if (medicine.composition.isNotBlank()) Text(medicine.composition, style = MaterialTheme.typography.bodyMedium)
                if (medicine.manufacturer.isNotBlank()) Text(medicine.manufacturer, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun StockScreen(state: CompanionState, model: CompanionViewModel, scan: () -> Unit, photo: () -> Unit) {
    val enabled = state.busy == null
    Text("Receive stock by batch", style = MaterialTheme.typography.headlineSmall)
    Text("Scan a medicine, then enter the details printed on its pack. Amounts are in rupees.", style = MaterialTheme.typography.bodyMedium)
    BarcodeEntry(state, scan, photo) { model.acceptBarcode(it, "stock") }
    MedicineMatch(state)
    if (state.lookup?.found == true) {
        var qty by rememberSaveable(state.selection.barcode) { mutableStateOf("1") }
        var batch by rememberSaveable(state.selection.barcode) { mutableStateOf("") }
        var expiry by rememberSaveable(state.selection.barcode) { mutableStateOf("") }
        var mrp by rememberSaveable(state.selection.barcode) { mutableStateOf(state.lookup.medicine?.mrpPaise?.let { java.math.BigDecimal.valueOf(it, 2).toPlainString() } ?: "") }
        var cost by rememberSaveable(state.selection.barcode) { mutableStateOf("") }
        var attempted by rememberSaveable(state.selection.barcode) { mutableStateOf(false) }
        var datePicker by remember { mutableStateOf(false) }
        val qtyError = qty.toIntOrNull() !in 1..9999
        val batchError = batch.isBlank()
        val expiryError = runCatching { LocalDate.parse(expiry) }.isFailure
        val mrpError = runCatching { Money.paise(mrp) }.isFailure
        val costError = runCatching { Money.paise(cost) }.isFailure
        HorizontalDivider()
        Text("Batch details", style = MaterialTheme.typography.titleLarge)
        StockField(qty, { qty = it.take(4) }, "Quantity", enabled, attempted && qtyError, "Use 1 to 9999", KeyboardType.Number)
        StockField(batch, { batch = it.take(100) }, "Batch number", enabled, attempted && batchError, "Batch number is required", KeyboardType.Ascii)
        OutlinedTextField(value = expiry, onValueChange = {}, readOnly = true, enabled = enabled, label = { Text("Expiry (YYYY-MM-DD)") }, modifier = Modifier.fillMaxWidth(),
            isError = attempted && expiryError, supportingText = { Text(if (attempted && expiryError) "Choose the expiry date" else "For month-only packs, choose the last day of the expiry month.") })
        SecondaryAction("Choose expiry date", enabled) { datePicker = true }
        StockField(mrp, { mrp = it.take(12) }, "MRP (₹)", enabled, attempted && mrpError, "Enter rupees, for example 105.50", KeyboardType.Decimal)
        StockField(cost, { cost = it.take(12) }, "Landed cost per unit (₹)", enabled, attempted && costError, "Enter rupees, for example 80.25", KeyboardType.Decimal)
        PrimaryAction("Send stock to desktop", enabled) {
            attempted = true
            if (!qtyError && !batchError && !expiryError && !mrpError && !costError) model.sendStock(qty, batch, expiry, mrp, cost)
        }
        if (datePicker) {
            val picker = rememberDatePickerState(initialSelectedDateMillis = runCatching { LocalDate.parse(expiry).toEpochDay() * 86_400_000L }.getOrNull())
            DatePickerDialog(onDismissRequest = { datePicker = false }, confirmButton = {
                TextButton(onClick = {
                    picker.selectedDateMillis?.let { expiry = LocalDate.ofEpochDay(it / 86_400_000L).toString() }
                    datePicker = false
                }, enabled = picker.selectedDateMillis != null) { Text("Use date") }
            }, dismissButton = { TextButton(onClick = { datePicker = false }) { Text("Cancel") } }) { DatePicker(picker) }
        }
    }
}

@Composable
private fun StockField(value: String, onValueChange: (String) -> Unit, label: String, enabled: Boolean, error: Boolean, hint: String, keyboard: KeyboardType) {
    OutlinedTextField(value = value, onValueChange = onValueChange, label = { Text(label) }, modifier = Modifier.fillMaxWidth(), enabled = enabled,
        singleLine = true, isError = error, supportingText = if (error) { { Text(hint) } } else null, keyboardOptions = KeyboardOptions(keyboardType = keyboard))
}
