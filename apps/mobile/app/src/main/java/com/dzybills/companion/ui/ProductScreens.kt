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
    val receipt = state.saleReceipt
    var prescriptionOpen by rememberSaveable { mutableStateOf(false) }
    var patientName by rememberSaveable(state.saleCustomer?.id) { mutableStateOf(state.saleCustomer?.name ?: "") }
    var patientPhone by rememberSaveable(state.saleCustomer?.id) { mutableStateOf(state.saleCustomer?.phone ?: "") }
    var patientAddress by rememberSaveable { mutableStateOf("") }
    var doctorName by rememberSaveable { mutableStateOf("") }
    var prescriberRegistration by rememberSaveable { mutableStateOf("") }
    var prescriptionNumber by rememberSaveable { mutableStateOf("") }
    if (receipt != null) {
        Text("Sale posted", style = MaterialTheme.typography.headlineSmall)
        OutlinedCard(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(receipt.invoiceNumber, style = MaterialTheme.typography.titleLarge)
                Text("Paid ${Money.display(receipt.totalPaise)} · ${receipt.loyaltyPointsEarned} point(s) earned", style = MaterialTheme.typography.bodyMedium)
                if (receipt.loyaltyPointsRedeemed > 0) Text("${receipt.loyaltyPointsRedeemed} point(s) redeemed · ${Money.display(receipt.loyaltyDiscountPaise)}", style = MaterialTheme.typography.bodyMedium)
                HorizontalDivider()
                Text(receipt.receiptText, style = MaterialTheme.typography.bodySmall, fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace)
            }
        }
        PrimaryAction("Start a new sale", enabled) { model.newSale() }
        return
    }
    Text("Phone sale", style = MaterialTheme.typography.headlineSmall)
    Text("Scan or type each medicine, add it to this phone's bill, then post the sale to the desktop.", style = MaterialTheme.typography.bodyMedium)
    BarcodeEntry(state, scan, photo) { model.acceptBarcode(it, "sale") }
    MedicineMatch(state)
    if (state.selection.barcode.isNotBlank()) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedButton(onClick = { model.changeQty(-1) }, enabled = enabled && state.selection.qty > 1, modifier = Modifier.sizeIn(minWidth = 56.dp, minHeight = 52.dp)) { Text("−", style = MaterialTheme.typography.titleLarge) }
            Text("Qty ${state.selection.qty}", style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
            OutlinedButton(onClick = { model.changeQty(1) }, enabled = enabled && state.selection.qty < 9999, modifier = Modifier.sizeIn(minWidth = 56.dp, minHeight = 52.dp)) { Text("+", style = MaterialTheme.typography.titleLarge) }
        }
        PrimaryAction("Add to phone bill", enabled && state.lookup?.found == true && state.lookup.needsBatch == false, model::addSaleLine)
    }
    HorizontalDivider()
    Text("Bill lines", style = MaterialTheme.typography.titleLarge)
    if (state.saleLines.isEmpty()) {
        Text("No medicines on this phone bill yet.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    } else {
        state.saleLines.forEach { line ->
            val quoted = state.saleQuote?.lines?.firstOrNull { it.medicineId == line.medicineId }
            SaleLineRow(line, quoted, enabled, model)
        }
        state.saleQuote?.let { QuoteSummary(it) }
    }
    CustomerSection(state, model, enabled)
    DoctorSection(state, model, enabled)
    PaymentSection(state, model, enabled)
    TextButton(onClick = { prescriptionOpen = !prescriptionOpen }) {
        Text(if (prescriptionOpen) "Hide patient / prescriber details" else "Add patient / prescriber details")
    }
    if (prescriptionOpen) {
        OutlinedTextField(value = patientName, onValueChange = { patientName = it.take(200) }, enabled = enabled, label = { Text("Patient name") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
        OutlinedTextField(value = patientPhone, onValueChange = { patientPhone = it.take(20) }, enabled = enabled, label = { Text("Patient mobile") }, modifier = Modifier.fillMaxWidth(), singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Phone))
        OutlinedTextField(value = patientAddress, onValueChange = { patientAddress = it.take(200) }, enabled = enabled, label = { Text("Patient address") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
        OutlinedTextField(value = doctorName, onValueChange = { doctorName = it.take(200) }, enabled = enabled, label = { Text("Prescriber name") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
        OutlinedTextField(value = prescriberRegistration, onValueChange = { prescriberRegistration = it.take(200) }, enabled = enabled, label = { Text("Prescriber registration") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
        OutlinedTextField(value = prescriptionNumber, onValueChange = { prescriptionNumber = it.take(200) }, enabled = enabled, label = { Text("Prescription number") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
    }
    val total = state.saleQuote?.payablePaise
    PrimaryAction(if (total == null) "Complete sale" else "Complete sale · ${Money.display(total)}",
        enabled && total != null && state.saleLines.isNotEmpty()) {
        model.submitSale(patientName, patientPhone, patientAddress, doctorName, prescriberRegistration, prescriptionNumber)
    }
    SecondaryAction("Clear phone bill", enabled && (state.saleLines.isNotEmpty() || state.saleCustomer != null)) { model.clearSale() }
    Text("The quote and stock check come from the desktop. A sale is posted only after the desktop confirms an invoice number.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun SaleLineRow(line: com.dzybills.companion.core.SaleCartLine, quoted: com.dzybills.companion.core.SaleQuoteLine?, enabled: Boolean, model: CompanionViewModel) {
    OutlinedCard(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(line.name, style = MaterialTheme.typography.titleMedium)
            Text("MRP ${Money.display(line.mrpPaise)} · ${quoted?.let { if (it.freeUnits > 0) "${it.units}+${it.freeUnits} free" else "${it.units}" } ?: line.qty} unit(s)" + (quoted?.offerName?.takeIf { it.isNotBlank() }?.let { " · $it" } ?: ""), style = MaterialTheme.typography.bodySmall)
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = { model.changeSaleLineQty(line.medicineId, -1) }, enabled = enabled && line.qty > 1) { Text("−") }
                Text("${line.qty}", style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                OutlinedButton(onClick = { model.changeSaleLineQty(line.medicineId, 1) }, enabled = enabled && line.qty < 9999) { Text("+") }
                Text(quoted?.let { Money.display(it.totalPaise) } ?: Money.display(line.mrpPaise * line.qty), style = MaterialTheme.typography.titleMedium)
                TextButton(onClick = { model.removeSaleLine(line.medicineId) }, enabled = enabled) { Text("Remove") }
            }
        }
    }
}

@Composable
private fun QuoteSummary(quote: com.dzybills.companion.core.SaleQuote) {
    OutlinedCard(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("Quote from desktop", style = MaterialTheme.typography.titleMedium)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) { Text("Taxable", style = MaterialTheme.typography.bodyMedium); Text(Money.display(quote.taxablePaise)) }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) { Text("CGST + SGST", style = MaterialTheme.typography.bodyMedium); Text(Money.display(quote.cgstPaise + quote.sgstPaise)) }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) { Text("Round-off", style = MaterialTheme.typography.bodyMedium); Text(Money.display(quote.roundOffPaise)) }
            if (quote.loyaltyDiscountPaise > 0) Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) { Text("Loyalty", style = MaterialTheme.typography.bodyMedium); Text("-${Money.display(quote.loyaltyDiscountPaise)}") }
            HorizontalDivider()
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) { Text("Payable", style = MaterialTheme.typography.titleLarge); Text(Money.display(quote.payablePaise), style = MaterialTheme.typography.titleLarge) }
        }
    }
}

@Composable
private fun CustomerSection(state: CompanionState, model: CompanionViewModel, enabled: Boolean) {
    HorizontalDivider()
    Text("Customer · optional except Credit", style = MaterialTheme.typography.titleLarge)
    var query by rememberSaveable(state.saleReceipt?.clientSaleId) { mutableStateOf("") }
    OutlinedTextField(value = query, onValueChange = { query = it.take(100) }, enabled = enabled, label = { Text("Search name or mobile") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
    SecondaryAction("Search customers", enabled && query.isNotBlank()) { model.searchSaleCustomers(query) }
    state.saleCustomers.forEach { customer ->
        OutlinedCard(onClick = { model.selectSaleCustomer(customer) }, enabled = enabled, modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp)) {
                Text(customer.name, style = MaterialTheme.typography.titleMedium)
                Text("${customer.phone.ifBlank { "no mobile" }} · owes ${Money.display(customer.outstandingPaise)} · ${customer.points} points", style = MaterialTheme.typography.bodySmall)
            }
        }
    }
    state.saleCustomer?.let { customer ->
        OutlinedCard(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(customer.name, style = MaterialTheme.typography.titleMedium)
                Text("${customer.phone.ifBlank { "no mobile" }} · ${customer.points} points", style = MaterialTheme.typography.bodyMedium)
                TextButton(onClick = { model.selectSaleCustomer(null) }, enabled = enabled) { Text("Remove customer") }
            }
        }
    }
}

@Composable
private fun DoctorSection(state: CompanionState, model: CompanionViewModel, enabled: Boolean) {
    HorizontalDivider()
    Text("Referral doctor · optional", style = MaterialTheme.typography.titleLarge)
    var query by rememberSaveable(state.saleReceipt?.clientSaleId) { mutableStateOf("") }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedTextField(value = query, onValueChange = { query = it.take(100) }, enabled = enabled,
            label = { Text("Search doctor or registration") }, modifier = Modifier.weight(1f), singleLine = true)
        OutlinedButton(onClick = { model.searchSaleDoctors(query) }, enabled = enabled && query.isNotBlank()) { Text("Search") }
    }
    state.saleDoctors.forEach { doctor ->
        OutlinedCard(onClick = { model.selectSaleDoctor(doctor) }, enabled = enabled, modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp)) {
                Text("Dr. ${doctor.name}", style = MaterialTheme.typography.titleMedium)
                Text(listOf(doctor.registration, doctor.specialty).filter { it.isNotBlank() }.joinToString(" · "), style = MaterialTheme.typography.bodySmall)
            }
        }
    }
    state.saleDoctor?.let { doctor ->
        OutlinedCard(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("Dr. ${doctor.name}", style = MaterialTheme.typography.titleMedium)
                Text(listOf(doctor.registration, doctor.specialty).filter { it.isNotBlank() }.joinToString(" · "), style = MaterialTheme.typography.bodySmall)
                TextButton(onClick = { model.selectSaleDoctor(null) }, enabled = enabled) { Text("Remove doctor") }
            }
        }
    }
}

@Composable
private fun PaymentSection(state: CompanionState, model: CompanionViewModel, enabled: Boolean) {
    Text("Payment", style = MaterialTheme.typography.titleLarge)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        listOf("cash" to "Cash", "upi" to "UPI", "card" to "Card", "credit" to "Credit").forEach { (code, label) ->
            FilterChip(selected = state.paymentMode == code, onClick = { model.setPaymentMode(code) }, enabled = enabled, label = { Text(label) })
        }
    }
    if (state.paymentMode == "credit" && state.saleCustomer == null) {
        Text("Credit requires a selected customer account.", color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
    }
    if (state.saleCustomer != null) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(value = state.loyaltyPoints, onValueChange = model::setLoyaltyPoints, enabled = enabled,
                label = { Text("Redeem points") }, modifier = Modifier.weight(1f), singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
            OutlinedButton(onClick = model::applyLoyaltyPoints, enabled = enabled) { Text("Apply") }
        }
    }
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

@Composable
fun ReturnScreen(state: CompanionState, model: CompanionViewModel) {
    val enabled = state.busy == null
    val receipt = state.returnReceipt
    if (receipt != null) {
        Text("Customer return posted", style = MaterialTheme.typography.headlineSmall)
        OutlinedCard(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(receipt.creditNoteNumber, style = MaterialTheme.typography.titleLarge)
                Text("${receipt.medicineName} · ${receipt.units} unit(s) · ${Money.display(receipt.totalPaise)}", style = MaterialTheme.typography.bodyMedium)
                Text("Invoice ${receipt.invoiceNumber}", style = MaterialTheme.typography.bodySmall)
                Text("Stock and the customer credit note were restored by the desktop.", style = MaterialTheme.typography.bodySmall)
            }
        }
        PrimaryAction("Start another return", enabled) { model.clearReturn() }
        return
    }
    var invoice by rememberSaveable { mutableStateOf(state.returnInvoice) }
    var selectedLine by rememberSaveable { mutableStateOf("") }
    var units by rememberSaveable { mutableStateOf("1") }
    var reason by rememberSaveable { mutableStateOf("") }
    Text("Return a sale", style = MaterialTheme.typography.headlineSmall)
    Text("Load a completed invoice from this desktop, choose a line and post the return. The desktop restores stock and issues a credit note. Retry the same return after a connection failure; it is idempotent.", style = MaterialTheme.typography.bodyMedium)
    OutlinedTextField(value = invoice, onValueChange = { invoice = it.take(100) }, enabled = enabled, label = { Text("Invoice number") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
    PrimaryAction("Load invoice", enabled && invoice.isNotBlank()) { model.loadReturnInvoice(invoice) }
    if (state.returnLines.isNotEmpty()) {
        Text("Returnable lines", style = MaterialTheme.typography.titleLarge)
        state.returnLines.forEach { line ->
            val selected = selectedLine == line.invoiceLineId
            OutlinedCard(onClick = { if (line.returnableUnits > 0) { selectedLine = line.invoiceLineId; units = "1" } },
                enabled = enabled && line.returnableUnits > 0, modifier = Modifier.fillMaxWidth()) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(line.medicineName, style = MaterialTheme.typography.titleMedium)
                    Text("Batch ${line.batchNumber} · Exp ${line.expiry}", style = MaterialTheme.typography.bodySmall)
                    Text("Sold ${line.soldUnits} · returned ${line.returnedUnits} · returnable ${line.returnableUnits}", style = MaterialTheme.typography.bodyMedium)
                    Text(Money.display(line.lineTotalPaise), style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
        val line = state.returnLines.firstOrNull { it.invoiceLineId == selectedLine }
        if (line != null) {
            OutlinedTextField(value = units, onValueChange = { units = it.filter(Char::isDigit).take(4) }, enabled = enabled, label = { Text("Units to return (max ${line.returnableUnits})") }, modifier = Modifier.fillMaxWidth(), singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
            OutlinedTextField(value = reason, onValueChange = { reason = it.take(200) }, enabled = enabled, label = { Text("Reason (optional)") }, modifier = Modifier.fillMaxWidth(), singleLine = true)
            val unitCount = units.toIntOrNull() ?: 0
            PrimaryAction("Post return", enabled && unitCount in 1..line.returnableUnits) {
                model.submitReturn(line.invoiceLineId, unitCount, reason)
            }
        }
    }
    SecondaryAction("Clear return", enabled && (state.returnLines.isNotEmpty() || invoice.isNotBlank())) { model.clearReturn() }
}
