package com.dzybills.companion.ui

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import com.dzybills.companion.CompanionState
import com.dzybills.companion.CompanionViewModel
import com.dzybills.companion.data.BillPage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
fun BillScreen(state: CompanionState, model: CompanionViewModel, camera: () -> Unit, photo: () -> Unit) {
    val enabled = state.busy == null
    Text("Turn pages into a draft", style = MaterialTheme.typography.headlineMedium)
    Text("Photograph the whole page in good light. Text is read on this phone; the desktop prepares a purchase draft for review.", style = MaterialTheme.typography.bodyLarge)
    PrimaryAction("Take bill photo", enabled && state.pages.size < 5 && state.acceptedBillId == null, camera)
    SecondaryAction("Choose bill photo", enabled && state.pages.size < 5 && state.acceptedBillId == null, photo)
    Text("${state.pages.size} of 5 pages · English print and numbers work best", style = MaterialTheme.typography.labelLarge)
    if (state.pages.isEmpty()) {
        Surface(shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.surfaceVariant) {
            Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Start with the first bill page", style = MaterialTheme.typography.titleMedium)
                Text("Keep the paper flat and avoid glare. Add all pages from one invoice before uploading.", style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
    state.pages.forEachIndexed { index, page -> key(page.id) {
        BillPageCard(index, page, enabled, model)
    } }
    if (state.pages.isNotEmpty()) {
        HorizontalDivider()
        OutlinedTextField(value = state.supplierHint, onValueChange = { model.setHints(supplier = it) }, enabled = enabled, modifier = Modifier.fillMaxWidth(), label = { Text("Supplier hint (optional)") }, singleLine = true)
        OutlinedTextField(value = state.invoiceHint, onValueChange = { model.setHints(invoice = it) }, enabled = enabled, modifier = Modifier.fillMaxWidth(), label = { Text("Invoice number hint (optional)") }, singleLine = true)
        PrimaryAction("Upload ${state.pages.size} page(s) to desktop", enabled && state.pages.all { it.ocrDone } && state.acceptedBillId == null, model::uploadBill)
        if (state.pages.any { !it.ocrDone }) Text("Retry OCR or remove unread pages before uploading.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error)
        Text("Tamil handwriting may not be recognized. Check the draft on desktop before accepting any stock.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    UploadHistory(state, model)
}

@Composable
private fun BillPageCard(index: Int, page: BillPage, enabled: Boolean, model: CompanionViewModel) {
    var review by rememberSaveable(page.id) { mutableStateOf(false) }
    var thumbnail by remember(page.id) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(page.id) {
        thumbnail = withContext(Dispatchers.IO) {
            runCatching {
                val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                BitmapFactory.decodeFile(page.file.absolutePath, bounds)
                var sample = 1
                while (maxOf(bounds.outWidth / sample, bounds.outHeight / sample) > 240) sample *= 2
                BitmapFactory.decodeFile(page.file.absolutePath, BitmapFactory.Options().apply { inSampleSize = sample })?.asImageBitmap()
            }.getOrNull()
        }
    }
    OutlinedCard(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.Top) {
                val image = thumbnail
                if (image != null) Image(bitmap = image, contentDescription = "Bill page ${index + 1} thumbnail", modifier = Modifier.size(72.dp, 96.dp), contentScale = ContentScale.Fit)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("Page ${index + 1}", style = MaterialTheme.typography.titleMedium)
                    Text(when { page.ocrError != null -> "OCR needs retry"; page.ocrDone && page.ocrText.isBlank() -> "OCR finished · no text found"; page.ocrDone -> "OCR finished · ${page.blocks.size} blocks"; else -> "OCR not finished" }, style = MaterialTheme.typography.bodyMedium)
                    Text("JPEG · ${(page.file.length() + 1023) / 1024} KB", style = MaterialTheme.typography.bodySmall)
                }
            }
            page.ocrError?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium) }
            SecondaryAction(if (review) "Hide extracted text" else "Review extracted text", enabled && page.ocrDone) { review = !review }
            if (review) {
                OutlinedTextField(value = page.ocrText, onValueChange = { model.editText(page.id, it) }, enabled = enabled, modifier = Modifier.fillMaxWidth().heightIn(min = 160.dp),
                    label = { Text("Extracted text (editable)") }, minLines = 4, maxLines = 10)
                Text("Edits change full-page text. Original OCR block text and coordinates are retained for desktop review.", style = MaterialTheme.typography.bodySmall)
            }
            if (!page.ocrDone) SecondaryAction("Retry OCR", enabled) { model.retryOcr(page.id) }
            TextButton(onClick = { model.removePage(page.id) }, enabled = enabled, modifier = Modifier.heightIn(min = 48.dp)) { Text("Remove page ${index + 1}") }
        }
    }
}
