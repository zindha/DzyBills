package com.dzybills.companion

import android.app.Application
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.viewModelScope
import com.dzybills.companion.core.*
import com.dzybills.companion.data.*
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.io.IOException
import java.util.Base64
import java.util.UUID

enum class Screen { PAIR, HOME, SALE, STOCK, BILL, RETURNS, SETTINGS }

data class CompanionState(
    val screen: Screen = Screen.PAIR,
    val session: Session? = null,
    val baseUrl: String = "",
    val pairingToken: String = "",
    val deviceName: String = "",
    val health: Health? = null,
    val connected: Boolean? = null,
    val busy: String? = null,
    val error: String? = null,
    val notice: String? = null,
    val selection: ScanSelection = ScanSelection(),
    val lookup: ScanLookup? = null,
    val continuous: Boolean = false,
    val pages: List<BillPage> = emptyList(),
    val uploads: List<UploadReceipt> = emptyList(),
    val progress: Float? = null,
    val supplierHint: String = "",
    val invoiceHint: String = "",
    val acceptedBillId: String? = null,
    val saleLines: List<SaleCartLine> = emptyList(),
    val saleQuote: SaleQuote? = null,
    val saleReceipt: SaleReceipt? = null,
    val paymentMode: String = "cash",
    val saleCustomers: List<SaleCustomer> = emptyList(),
    val saleCustomer: SaleCustomer? = null,
    val saleDoctors: List<SaleDoctor> = emptyList(),
    val saleDoctor: SaleDoctor? = null,
    val loyaltyPoints: String = "",
    val returnInvoice: String = "",
    val returnLines: List<ReturnLine> = emptyList(),
    val returnReceipt: ReturnReceipt? = null,
    val pendingWrites: List<PendingWrite> = emptyList(),
)

class CompanionViewModel(application: Application, private val saved: SavedStateHandle) : AndroidViewModel(application) {
    private val store = CompanionStore(application)
    private val images = ImageProcessor(application, store.pagesDir)
    private var saveJob: Job? = null
    private var pendingReturnId: String? = null
    private val connectivity = application.getSystemService(ConnectivityManager::class.java)
    private var networkCallbackRegistered = false
    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            viewModelScope.launch { attemptAutoSync() }
        }
    }
    var state by mutableStateOf(CompanionState(deviceName = store.deviceName, baseUrl = store.lastBaseUrl))
        private set

    init {
        val session = runCatching { store.readSession() }.getOrElse {
            store.forgetCredential()
            state = state.copy(error = "Saved pairing could not be unlocked. Pair this phone again.")
            null
        }
        val pages = runCatching { store.readPages() }.getOrElse {
            state = state.copy(error = "The saved bill draft could not be read. Recapture its pages.")
            emptyList()
        }
        val uploads = runCatching { store.readUploads() }.getOrDefault(emptyList())
        val pendingWrites = runCatching { store.readPendingWrites() }.getOrDefault(emptyList())
        state = state.copy(session = session, pages = pages, uploads = uploads, pendingWrites = pendingWrites, acceptedBillId = runCatching { store.acceptedBillId(pages) }.getOrNull(),
            screen = if (session == null) Screen.PAIR else Screen.HOME)
        if (session != null) {
            checkConnection()
            startAutoSync()
        }
    }

    private fun startAutoSync() {
        if (networkCallbackRegistered || state.session == null) return
        val manager = connectivity ?: return
        runCatching { manager.registerDefaultNetworkCallback(networkCallback) }
            .onSuccess {
                networkCallbackRegistered = true
                viewModelScope.launch {
                    delay(500)
                    attemptAutoSync()
                }
            }
    }

    private fun stopAutoSync() {
        if (!networkCallbackRegistered) return
        runCatching { connectivity?.unregisterNetworkCallback(networkCallback) }
        networkCallbackRegistered = false
    }

    override fun onCleared() {
        stopAutoSync()
        super.onCleared()
    }

    private suspend fun attemptAutoSync() {
        if (state.session == null || state.busy != null) return
        val pending = io { store.readPendingWrites() }
        if (pending.isEmpty()) return
        val capabilities = connectivity?.getNetworkCapabilities(connectivity.activeNetwork)
        if (capabilities?.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) != true) return
        syncPendingWritesInternal(automatic = true)
    }

    fun navigate(screen: Screen) {
        if (state.busy != null) return
        val resetScan = screen in setOf(Screen.SALE, Screen.STOCK) && state.screen != screen
        state = state.copy(screen = if (state.session == null) Screen.PAIR else screen, error = null, notice = null, continuous = false,
            selection = if (resetScan) ScanSelection() else state.selection, lookup = if (resetScan) null else state.lookup)
    }

    fun setPairUrl(value: String) { state = state.copy(baseUrl = value) }
    fun setPairToken(value: String) { state = state.copy(pairingToken = value) }
    fun setDeviceName(value: String) { state = state.copy(deviceName = value.take(80)); store.deviceName = value }
    fun setHints(supplier: String = state.supplierHint, invoice: String = state.invoiceHint) {
        state = state.copy(supplierHint = supplier.take(200), invoiceHint = invoice.take(100))
    }
    fun clearMessage() { state = state.copy(error = null, notice = null) }
    fun scannerError() { state = state.copy(busy = null, continuous = false, error = "Scanner unavailable. Check Google Play services and its scanner download, or type a barcode / import a barcode photo.") }
    fun scannerCancelled() { state = state.copy(continuous = false) }
    fun barcodePhotoError(empty: Boolean) {
        state = state.copy(busy = null, error = if (empty) "No readable barcode was found in this photo. Use a clear, closer image or type the barcode."
            else "This photo contains several barcodes. Crop it to one barcode and try again.", continuous = false)
    }
    fun beginBarcodePhoto() { state = state.copy(busy = "Reading barcode photo…", error = null, notice = null) }
    fun finishBarcodePhoto() { state = state.copy(busy = null) }
    fun setContinuous(enabled: Boolean) { state = state.copy(continuous = enabled) }

    fun reviewPairing(raw: String) {
        try {
            val pairing = Pairing.parse(raw)
            state = state.copy(baseUrl = pairing.baseUrl, pairingToken = pairing.token, error = null, notice = "Check this desktop URL, then tap Pair with desktop.")
        } catch (error: IllegalArgumentException) { state = state.copy(error = error.message ?: "This is not a valid DzyBills pairing QR.") }
    }

    fun pair() = operation("Pairing with desktop…") {
        val candidate = Pairing.manual(state.baseUrl, state.pairingToken)
        require(state.deviceName.isNotBlank()) { "Enter a device name." }
        val paired = io { ApiClient(candidate.baseUrl).pair(candidate.token, store.deviceId, state.deviceName.trim()) }
        val session = Session(candidate.baseUrl, paired.deviceToken, paired.tenantName, paired.branchName, paired.expiresAt)
        if (store.lastBaseUrl.isNotBlank() && (store.lastBaseUrl != candidate.baseUrl || store.lastTenantName != paired.tenantName || store.lastBranchName != paired.branchName)) {
            saveJob?.cancel()
            io { store.clearAllBillData(); store.clearPendingWrites(); store.saveUploads(emptyList()) }
            state = state.copy(pages = emptyList(), uploads = emptyList(), pendingWrites = emptyList(), acceptedBillId = null)
        }
        io { store.saveSession(session) }
        state = state.copy(session = session, baseUrl = session.baseUrl, pairingToken = "", screen = Screen.HOME,
            connected = null, notice = "Paired with ${session.tenantName} · ${session.branchName}.")
        startAutoSync()
        // Pairing success is not a health response; the home screen can check it separately.
    }

    fun unpair() = operation("Removing pairing…") {
        stopAutoSync()
        saveJob?.cancel()
        io { store.forgetCredential(); store.clearAllBillData(); store.clearPendingWrites(); store.saveUploads(emptyList()) }
        state = CompanionState(baseUrl = store.lastBaseUrl, deviceName = store.deviceName, notice = "Phone unpaired. Revoke this device on the desktop if needed.")
    }

    fun checkConnection() = operation("Checking desktop…") {
        val health = io { api().health() }
        state = state.copy(health = health, connected = health.status.lowercase() in setOf("ok", "healthy", "ready", "up"),
            notice = "Desktop: ${health.status} · ${health.version}")
        if (state.pendingWrites.isNotEmpty() && state.connected == true) {
            viewModelScope.launch { delay(250); attemptAutoSync() }
        }
    }

    fun acceptBarcode(raw: String, mode: String, incrementQuantity: Boolean = true, afterLookup: (() -> Unit)? = null) = operation("Looking up medicine…") {
        require(mode in setOf("sale", "stock"))
        val selection = if (mode == "sale" && !incrementQuantity && state.selection.barcode == raw) state.selection
            else if (mode == "sale") state.selection.record(raw) else ScanSelection().record(raw)
        state = state.copy(selection = selection, lookup = null, error = null, notice = null)
        val found = io { api().scan(selection.barcode, mode) }
        state = state.copy(lookup = found, connected = true, notice = when {
            !found.found -> "No medicine matches this barcode. Check it or add the medicine on the desktop."
            mode == "sale" && found.needsBatch -> "Select an available batch on the desktop, then check this barcode again."
            else -> null
        })
        if (mode == "sale" && found.found && !found.needsBatch) afterLookup?.invoke()
        else state = state.copy(continuous = false)
    }

    fun changeQty(delta: Int) { state = state.copy(selection = state.selection.copy(qty = (state.selection.qty + delta).coerceIn(1, 9999))) }

    fun addSaleLine() = operation("Adding to the phone bill…") {
        val selection = state.selection
        val lookup = state.lookup
        val medicine = lookup?.medicine
        require(lookup?.found == true && lookup.needsBatch == false && medicine != null) {
            "Scan and match a medicine with an available batch first."
        }
        require(selection.qty in 1..9999) { "Quantity must be between 1 and 9999." }
        invalidateSaleAttempt()
        val existing = state.saleLines.firstOrNull { it.medicineId == medicine.id }
        val lines = if (existing == null) {
            state.saleLines + SaleCartLine(medicine.id, medicine.name, selection.qty, medicine.mrpPaise)
        } else {
            state.saleLines.map { if (it.medicineId == medicine.id) it.copy(qty = (it.qty + selection.qty).coerceAtMost(9999)) else it }
        }
        state = state.copy(saleLines = lines,
            selection = ScanSelection(), lookup = null, continuous = false, connected = true)
        quoteSaleNow()
    }

    fun removeSaleLine(medicineId: String) = operation("Updating the phone bill…") {
        invalidateSaleAttempt()
        state = state.copy(saleLines = state.saleLines.filterNot { it.medicineId == medicineId })
        quoteSaleNow()
    }

    fun changeSaleLineQty(medicineId: String, delta: Int) = operation("Updating the phone bill…") {
        invalidateSaleAttempt()
        state = state.copy(saleLines = state.saleLines.map {
            if (it.medicineId == medicineId) it.copy(qty = (it.qty + delta).coerceIn(1, 9999)) else it
        })
        quoteSaleNow()
    }

    fun clearSale() {
        if (state.busy != null) return
        invalidateSaleAttempt()
        state = state.copy(saleLines = emptyList(), saleQuote = null, saleReceipt = null,
            saleCustomers = emptyList(), saleCustomer = null, saleDoctors = emptyList(),
            saleDoctor = null, loyaltyPoints = "", paymentMode = "cash",
            selection = ScanSelection(), lookup = null)
    }

    fun newSale() {
        if (state.busy != null) return
        invalidateSaleAttempt()
        state = state.copy(saleLines = emptyList(), saleQuote = null, saleReceipt = null,
            saleCustomers = emptyList(), saleCustomer = null, loyaltyPoints = "", paymentMode = "cash",
            selection = ScanSelection(), lookup = null, notice = null, error = null)
    }

    fun setPaymentMode(mode: String) = operation("Updating payment…") {
        require(mode in setOf("cash", "upi", "card", "credit")) { "Choose a payment mode." }
        invalidateSaleAttempt()
        state = state.copy(paymentMode = mode)
        quoteSaleNow()
    }

    fun setLoyaltyPoints(value: String) {
        invalidateSaleAttempt()
        state = state.copy(loyaltyPoints = value.filter(Char::isDigit).take(7), saleQuote = null)
    }

    fun applyLoyaltyPoints() = operation("Applying loyalty points…") {
        invalidateSaleAttempt()
        quoteSaleNow()
    }

    fun searchSaleCustomers(query: String) = operation("Searching customers…") {
        val found = io { api().customers(query) }
        state = state.copy(saleCustomers = found, connected = true)
    }

    fun selectSaleCustomer(customer: SaleCustomer?) = operation("Selecting customer…") {
        invalidateSaleAttempt()
        state = state.copy(saleCustomer = customer, saleCustomers = emptyList(), loyaltyPoints = "")
        quoteSaleNow()
    }

    fun searchSaleDoctors(query: String) = operation("Searching doctors…") {
        val found = io { api().doctors(query) }
        state = state.copy(saleDoctors = found, connected = true)
    }

    fun selectSaleDoctor(doctor: SaleDoctor?) {
        if (state.busy != null) return
        invalidateSaleAttempt()
        state = state.copy(saleDoctor = doctor, saleDoctors = emptyList())
    }

    fun submitSale(patientName: String, patientPhone: String, address: String, doctor: String, registration: String, prescription: String) =
        operation("Posting the sale…", write = true, saleWrite = true) {
            require(state.saleLines.isNotEmpty()) { "Add at least one medicine to the phone bill." }
            require(state.saleQuote != null) { "Wait for the desktop quote before posting this sale." }
            val customer = state.saleCustomer
            if (state.paymentMode == "credit" && customer == null) {
                throw IllegalArgumentException("Search and select a credit customer before posting this sale.")
            }
            val clientSaleId = store.saleAttemptId ?: UUID.randomUUID().toString().also { store.saveSaleAttemptId(it) }
            val loyalty = state.loyaltyPoints.toLongOrNull() ?: 0L
            val name = patientName.ifBlank { customer?.name ?: "" }
            val phone = patientPhone.ifBlank { customer?.phone ?: "" }
            val request = Requests.createSale(
                clientSaleId, state.paymentMode, state.saleLines, customer?.id, loyalty,
                name, phone, address, doctor, registration, prescription, state.saleDoctor?.id,
            )
            val receipt = try {
                io { api().createSale(request) }
            } catch (error: IOException) {
                queueOffline(PendingWrite(clientSaleId, "sale", request.toString(),
                    "Sale · ${state.saleLines.size} item(s) · ₹${Money.display(state.saleQuote?.payablePaise ?: 0L)}",
                    System.currentTimeMillis()))
                store.clearSaleAttemptId()
                state = state.copy(saleLines = emptyList(), saleQuote = null,
                    saleCustomers = emptyList(), saleCustomer = null, saleDoctors = emptyList(),
                    saleDoctor = null, loyaltyPoints = "", paymentMode = "cash", connected = false,
                    notice = "Sale saved offline. It will post with the same client identity when you sync.")
                return@operation
            } catch (error: ApiFailure) {
                if (error.status < 500) throw error
                queueOffline(PendingWrite(clientSaleId, "sale", request.toString(),
                    "Sale · ${state.saleLines.size} item(s) · ₹${Money.display(state.saleQuote?.payablePaise ?: 0L)}",
                    System.currentTimeMillis()))
                store.clearSaleAttemptId()
                state = state.copy(saleLines = emptyList(), saleQuote = null,
                    saleCustomers = emptyList(), saleCustomer = null, saleDoctors = emptyList(),
                    saleDoctor = null, loyaltyPoints = "", paymentMode = "cash",
                    notice = "Desktop did not confirm the sale. It is queued and will retry with the same client identity.")
                return@operation
            }
            store.clearSaleAttemptId()
            state = state.copy(saleReceipt = receipt, saleLines = emptyList(), saleQuote = null,
                saleCustomers = emptyList(), saleCustomer = null, saleDoctors = emptyList(),
                saleDoctor = null, loyaltyPoints = "", paymentMode = "cash",
                connected = true, notice = "Invoice ${receipt.invoiceNumber} posted · ${Money.display(receipt.totalPaise)}",
                selection = ScanSelection(), lookup = null)
        }

    private fun invalidateSaleAttempt() { store.clearSaleAttemptId() }

    private suspend fun quoteSaleNow() {
        val lines = state.saleLines
        if (lines.isEmpty()) {
            state = state.copy(saleQuote = null)
            return
        }
        if (state.paymentMode == "credit" && state.saleCustomer == null) {
            state = state.copy(saleQuote = null)
            return
        }
        val quote = io { api().quoteSale(Requests.saleQuote(
            state.paymentMode, lines, state.saleCustomer?.id, state.loyaltyPoints.toLongOrNull() ?: 0L,
        )) }
        state = state.copy(saleQuote = quote, connected = true)
    }

    fun sendStock(qty: String, batch: String, expiry: String, mrp: String, cost: String) = operation("Sending stock…", write = true) {
        require(state.lookup?.found == true) { "Scan and match a medicine first." }
        val input = StockInput(qty.toIntOrNull() ?: 0, batch.trim(), expiry, Money.paise(mrp), Money.paise(cost))
        val result = io { api().stock(state.selection.barcode, input) }
        if (!result.ok) throw ApiFailure(422, "stock_rejected", result.message.ifBlank { "Desktop did not add this stock." })
        state = state.copy(selection = ScanSelection(), lookup = null, connected = true,
            notice = "${result.medicineName}: ${result.message.ifBlank { "Stock accepted by desktop" }}")
    }

    fun createCapture(): Uri {
        check(state.pages.size < 5) { "Upload or remove a page before adding more." }
        val file = File(store.capturesDir, "${UUID.randomUUID()}.jpg")
        saved["capture_path"] = file.absolutePath
        return androidx.core.content.FileProvider.getUriForFile(getApplication(), "${BuildConfig.APPLICATION_ID}.files", file)
    }

    fun cameraReturned(success: Boolean) {
        val path = saved.get<String>("capture_path") ?: return
        saved.remove<String>("capture_path")
        val file = File(path)
        if (success) addPage(Uri.fromFile(file), deleteSource = file) else file.delete()
    }

    fun captureFailed() {
        cameraReturned(false)
        state = state.copy(error = "No camera app could capture a page. Use Choose photo instead.")
    }

    fun addPage(uri: Uri, deleteSource: File? = null) = operation("Preparing bill page…") {
        require(state.pages.size < 5) { "Use at most five pages per upload." }
        val page = try { images.import(uri) } finally { deleteSource?.delete() }
        state = state.copy(pages = state.pages + page)
        io { store.savePages(state.pages) }
        recognizePage(page)
    }

    fun retryOcr(id: String) = operation("Reading bill on this phone…") {
        val page = state.pages.firstOrNull { it.id == id } ?: return@operation
        recognizePage(page)
    }

    private suspend fun recognizePage(page: BillPage) {
        state = state.copy(busy = "Reading bill on this phone…")
        val recognized = try { images.recognize(page) } catch (error: Exception) {
            if (error is CancellationException) throw error
            page.copy(ocrDone = false, ocrError = "OCR could not read this page. Retry in good light, or remove and recapture it.")
        }
        state = state.copy(pages = state.pages.map { if (it.id == page.id) recognized else it })
        io { store.savePages(state.pages) }
    }

    fun editText(id: String, text: String) {
        state = state.copy(pages = state.pages.map { if (it.id == id) it.copy(ocrText = text.take(100_000)) else it })
        saveJob?.cancel()
        val snapshot = state.pages
        saveJob = viewModelScope.launch {
            delay(250)
            try { io { store.savePages(snapshot) } } catch (_: IOException) {
                state = state.copy(error = "Could not save the bill draft. Free phone storage before continuing.")
            }
        }
    }

    fun removePage(id: String) = operation("Removing page…") {
        saveJob?.cancel()
        val removed = state.pages.firstOrNull { it.id == id } ?: return@operation
        val remaining = state.pages.filterNot { it.id == id }
        state = state.copy(pages = remaining, acceptedBillId = if (remaining.isEmpty()) null else state.acceptedBillId)
        io { store.savePages(state.pages); removed.file.delete() }
    }

    fun uploadBill() = operation("Uploading bill to desktop…", write = true) {
        saveJob?.cancel()
        val pages = state.pages
        require(state.acceptedBillId == null) { "This bill was already accepted by the desktop. Remove its local pages before starting another bill." }
        require(pages.isNotEmpty() && pages.all { it.ocrDone }) { "Add pages and finish OCR before uploading." }
        io { store.savePages(pages) }
        val payload = io {
            Requests.bill(pages.map { page ->
                BillPayload(Base64.getEncoder().encodeToString(page.file.readBytes()), page.ocrText, page.blocks)
            }, state.supplierHint, state.invoiceHint)
        }
        val api = api()
        val receipt = io {
            api.upload(payload) { sent, total ->
                viewModelScope.launch { state = state.copy(progress = if (total > 0) sent.toFloat() / total else null) }
            }
        }
        // Only the desktop response creates a receipt; byte progress alone never marks success.
        val uploads = (listOf(receipt) + state.uploads.filterNot { it.uploadId == receipt.uploadId }).take(15)
        state = state.copy(uploads = uploads, connected = true, acceptedBillId = receipt.uploadId,
            notice = "Desktop accepted upload ${receipt.uploadId}. Status: ${receipt.status}. Review the draft on desktop.")
        try {
            io { store.markBillAccepted(receipt, pages); store.saveUploads(uploads); store.clearPages(pages) }
            state = state.copy(pages = emptyList(), supplierHint = "", invoiceHint = "", acceptedBillId = null)
        } catch (_: Exception) {
            state = state.copy(error = "Desktop accepted upload ${receipt.uploadId}, but this phone could not save its receipt or clear the local draft. Do not upload it again. Free phone storage and remove the local pages.")
        }
    }

    fun refreshUploads() = operation("Refreshing desktop bill status…") {
        val api = api()
        // Save after each receipt so a later failed request does not hide earlier status updates.
        state.uploads.forEach { receipt ->
            val updated = io { api.billStatus(receipt.uploadId) }
            state = state.copy(uploads = state.uploads.map { if (it.uploadId == updated.uploadId) updated else it }, connected = true)
            io { store.saveUploads(state.uploads) }
        }
    }

    fun loadReturnInvoice(invoiceNumber: String) = operation("Loading invoice for return…") {
        val invoiced = invoiceNumber.trim()
        val lookup = io { api().lookupReturn(invoiced) }
        pendingReturnId = UUID.randomUUID().toString()
        state = state.copy(returnInvoice = lookup.invoiceNumber, returnLines = lookup.lines, returnReceipt = null)
    }

    fun submitReturn(lineId: String, units: Int, reason: String) = operation("Posting customer return…", saleWrite = true) {
        val invoice = state.returnInvoice
        require(invoice.isNotBlank()) { "Load an invoice first." }
        val clientReturnId = pendingReturnId ?: UUID.randomUUID().toString().also { pendingReturnId = it }
        val request = Requests.returnSale(clientReturnId, invoice, lineId, units, reason)
        val receipt = try {
            io { api().createReturn(request) }
        } catch (error: IOException) {
            queueOffline(PendingWrite(clientReturnId, "return", request.toString(),
                "Return · $invoice · $units unit(s)", System.currentTimeMillis()))
            pendingReturnId = null
            state = state.copy(returnInvoice = "", returnLines = emptyList(), connected = false,
                notice = "Return saved offline. It will post with the same client identity when you sync.")
            return@operation
        } catch (error: ApiFailure) {
            if (error.status < 500) throw error
            queueOffline(PendingWrite(clientReturnId, "return", request.toString(),
                "Return · $invoice · $units unit(s)", System.currentTimeMillis()))
            pendingReturnId = null
            state = state.copy(returnInvoice = "", returnLines = emptyList(),
                notice = "Desktop did not confirm the return. It is queued and will retry with the same client identity.")
            return@operation
        }
        state = state.copy(returnReceipt = receipt, returnLines = state.returnLines.map { line ->
            if (line.invoiceLineId == lineId) line.copy(returnedUnits = line.returnedUnits + units, returnableUnits = line.returnableUnits - units) else line
        })
        pendingReturnId = null
    }

    fun clearReturn() {
        pendingReturnId = null
        state = state.copy(returnInvoice = "", returnLines = emptyList(), returnReceipt = null)
    }

    fun discardPendingWrite(id: String) = operation("Discarding offline write…") {
        io { store.removePendingWrite(id) }
        state = state.copy(pendingWrites = io { store.readPendingWrites() },
            notice = "Offline write discarded from this phone.")
    }

    private suspend fun queueOffline(write: PendingWrite) {
        runCatching { io { store.addPendingWrite(write) } }.getOrElse {
            state = state.copy(error = "Could not save this sale/return on the phone. Keep the page open and retry.")
            throw it
        }
        state = state.copy(pendingWrites = io { store.readPendingWrites() }, error = null)
    }

    fun syncPendingWrites() = syncPendingWritesInternal(automatic = false)

    private fun syncPendingWritesInternal(automatic: Boolean) =
        operation("Syncing offline writes…", write = true, saleWrite = true) {
            val pending = io { store.readPendingWrites() }
            if (pending.isEmpty()) {
                if (!automatic) state = state.copy(notice = "No offline sales or returns are waiting.")
                return@operation
            }
            var posted = 0
            var failed = 0
            var failure: String? = null
            for (write in pending) {
                try {
                    if (write.kind == "sale") {
                        api().createSale(org.json.JSONObject(write.payload))
                    } else {
                        api().createReturn(org.json.JSONObject(write.payload))
                    }
                } catch (error: IOException) {
                    state = state.copy(
                        connected = false,
                        pendingWrites = io { store.readPendingWrites() },
                        error = if (automatic) null else "$posted pending write(s) posted. ${pending.size - posted} still waiting; the desktop is unreachable.",
                    )
                    return@operation
                } catch (error: ApiFailure) {
                    if (error.rePair) throw error
                    failed++
                    failure = error.message
                    continue
                }
                io { store.removePendingWrite(write.id) }
                posted++
                state = state.copy(pendingWrites = io { store.readPendingWrites() }, connected = true)
            }
            state = if (automatic) {
                if (posted > 0) state.copy(notice = "Auto-synced $posted offline write(s) to the desktop.", error = null)
                else state
            } else if (failed > 0) {
                state.copy(error = "$posted offline write(s) posted. $failed still waiting: ${failure ?: "desktop rejected the write"}")
            } else {
                state.copy(notice = "$posted offline write(s) posted to the desktop.", connected = true)
            }
        }

    private fun api(): ApiClient {
        val session = state.session ?: throw IllegalArgumentException("Pair this phone with a desktop first.")
        return ApiClient(session.baseUrl, session.deviceToken)
    }

    private suspend fun <T> io(block: () -> T): T = withContext(Dispatchers.IO) { block() }

    private fun operation(label: String, write: Boolean = false, saleWrite: Boolean = false, block: suspend () -> Unit) {
        if (state.busy != null) return
        state = state.copy(busy = label, error = null, notice = null, progress = null)
        viewModelScope.launch {
            try { block() }
            catch (error: CancellationException) { throw error }
            catch (error: ApiFailure) {
                if (error.rePair) {
                    stopAutoSync()
                    io { store.forgetCredential() }
                    state = state.copy(session = null, pairingToken = "", screen = Screen.PAIR, continuous = false, connected = false)
                }
                state = state.copy(error = error.message, continuous = false)
            } catch (error: IllegalArgumentException) {
                state = state.copy(error = error.message ?: "Check the entered values.", continuous = false)
            } catch (error: IOException) {
                state = state.copy(connected = false, continuous = false,
                    error = when {
                        saleWrite -> "Connection interrupted. The sale may already be on the desktop. Retry the same sale; its client identity prevents a duplicate."
                        write -> "Connection interrupted. The desktop may already have received this. Check the desktop before sending again. Your unsent bill pages stay here."
                        else -> "Could not reach or save data. Check Wi-Fi, the desktop URL/firewall, and free phone storage, then retry."
                    })
            } catch (_: Exception) {
                state = state.copy(continuous = false, error = "Could not finish this action. Check the desktop and retry. Bill pages are kept on this phone.")
            } finally { state = state.copy(busy = null, progress = null) }
        }
    }
}
