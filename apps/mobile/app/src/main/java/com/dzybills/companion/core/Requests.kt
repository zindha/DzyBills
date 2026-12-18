package com.dzybills.companion.core

import org.json.JSONArray
import org.json.JSONObject

object Requests {
    fun pair(token: String, deviceId: String, deviceName: String): JSONObject {
        require(token.isNotBlank() && deviceId.isNotBlank() && deviceName.isNotBlank()) { "Token, device ID and device name are required." }
        return JSONObject().put("token", token).put("device_id", deviceId).put("device_name", deviceName)
    }
    fun scan(barcode: String, mode: String): JSONObject {
        require(mode in setOf("sale", "stock")) { "Invalid scan mode." }
        return JSONObject().put("barcode", validBarcode(barcode)).put("mode", mode)
    }
    fun registerBarcode(barcode: String, medicineId: String): JSONObject {
        require(medicineId.isNotBlank() && medicineId.length <= 200) { "Choose a medicine first." }
        return JSONObject().put("barcode", validBarcode(barcode)).put("medicine_id", medicineId.trim())
    }
    fun scanBatch(batchNumber: String): JSONObject {
        val batch = batchNumber.trim()
        require(batch.isNotBlank() && batch.length <= 40 && batch.none { it.isISOControl() }) {
            "Batch number must contain 1 to 40 characters."
        }
        return JSONObject().put("batch_number", batch)
    }
    fun sale(barcode: String, qty: Int): JSONObject {
        require(qty in 1..9999) { "Quantity must be between 1 and 9999." }
        return JSONObject().put("barcode", validBarcode(barcode)).put("qty", qty)
    }

    fun saleQuote(
        paymentMode: String, lines: List<SaleCartLine>, customerId: String?,
        loyaltyPoints: Long, tenders: List<TenderAmount> = emptyList(),
    ): JSONObject = saleBody(paymentMode, lines, customerId, loyaltyPoints, tenders)

    fun returnSale(clientReturnId: String, invoiceNumber: String, invoiceLineId: String, units: Int, reason: String): JSONObject {
        require(clientReturnId.length in 8..128 && clientReturnId.all { it.isLetterOrDigit() || it == '-' || it == '_' }) { "Invalid return identity." }
        require(invoiceNumber.isNotBlank() && invoiceNumber.length <= 100) { "Enter an invoice number." }
        require(invoiceLineId.isNotBlank()) { "Choose an invoice line." }
        require(units in 1..9999) { "Units must be between 1 and 9999." }
        require(reason.length <= 200 && reason.none { it.isISOControl() }) { "Reason must be at most 200 printable characters." }
        return JSONObject().put("client_return_id", clientReturnId)
            .put("invoice_number", invoiceNumber.trim())
            .put("invoice_line_id", invoiceLineId)
            .put("units", units)
            .apply { if (reason.isNotBlank()) put("reason", reason.trim()) }
    }

    fun createSale(
        clientSaleId: String, paymentMode: String, lines: List<SaleCartLine>,
        customerId: String?, loyaltyPoints: Long, customerName: String, customerPhone: String,
        patientAddress: String, doctorName: String, prescriberRegistration: String,
        prescriptionNumber: String, doctorId: String?, tenders: List<TenderAmount> = emptyList(),
    ): JSONObject {
        require(clientSaleId.length in 8..128 && clientSaleId.all { it.isLetterOrDigit() || it == '-' || it == '_' }) {
            "Invalid sale identity."
        }
        return saleBody(paymentMode, lines, customerId, loyaltyPoints, tenders)
            .put("client_sale_id", clientSaleId)
            .put("customer_name", customerName.trim())
            .put("customer_phone", customerPhone.trim())
            .put("patient_address", patientAddress.trim())
            .put("doctor_name", doctorName.trim())
            .put("prescriber_registration", prescriberRegistration.trim())
            .put("prescription_number", prescriptionNumber.trim())
            .apply { if (doctorId != null) put("doctor_id", doctorId) }
    }

    fun holdBill(label: String, cart: HeldBillCart): JSONObject {
        require(label.length <= 80 && label.none { it.isISOControl() }) {
            "Label must be at most 80 printable characters."
        }
        return JSONObject().put("label", label.trim()).put("draft", HeldBills.draftJson(cart))
    }

    private fun saleBody(
        paymentMode: String, lines: List<SaleCartLine>, customerId: String?,
        loyaltyPoints: Long, tenders: List<TenderAmount> = emptyList(),
    ): JSONObject {
        require(paymentMode in setOf("cash", "upi", "card", "credit")) { "Choose a payment mode." }
        require(lines.isNotEmpty() && lines.size <= 100) { "Add between 1 and 100 medicines." }
        require(lines.all { it.qty in 1..9999 }) { "Each quantity must be between 1 and 9999." }
        require(customerId == null || customerId.length <= 200) { "Invalid customer." }
        require(loyaltyPoints in 0..1_000_000) { "Enter a valid loyalty point count." }
        if (tenders.isNotEmpty()) {
            require(tenders.size <= SplitPayment.MODES.size) { "Each payment mode can appear once." }
            require(tenders.all { it.amountPaise > 0 }) { "Each payment must be positive." }
            require(tenders.map { it.mode }.toSet().size == tenders.size) { "Each payment mode can appear once." }
            require(tenders.first().mode == paymentMode) { "The first payment must match the bill mode." }
        }
        return JSONObject().put("payment_mode", paymentMode)
            .put("lines", JSONArray(lines.map { line ->
                JSONObject().put("medicine_id", line.medicineId).put("units", line.qty).put("discount_bp", 0)
            }))
            .apply {
                if (customerId != null) put("customer_id", customerId)
                if (loyaltyPoints > 0) put("loyalty_points", loyaltyPoints)
                if (tenders.isNotEmpty()) put("tenders", JSONArray(tenders.map { tender ->
                    JSONObject().put("mode", tender.mode).put("amount_paise", tender.amountPaise)
                }))
            }
    }

    fun audit(lines: List<AuditBasketLine>): JSONObject {
        require(lines.size in 1..500) { "Count at least one batch before submitting the audit." }
        return JSONObject().put("lines", JSONArray(lines.map { line ->
            JSONObject().put("medicine_id", line.medicineId).put("batch_number", line.batchNumber)
                .put("counted_units", line.countedUnits)
        }))
    }
    fun stock(barcode: String, stock: StockInput): JSONObject = JSONObject()
        .put("barcode", validBarcode(barcode)).put("qty", stock.qty).put("batch_no", stock.batchNo)
        .put("expiry", stock.expiry).put("mrp_paise", stock.mrpPaise).put("cost_paise", stock.costPaise)

    fun bill(pages: List<BillPayload>, supplierHint: String = "", invoiceHint: String = "", clientUploadId: String? = null): JSONObject {
        require(pages.size in 1..5) { "Add between one and five bill pages." }
        return JSONObject().put("pages", JSONArray(pages.map { page ->
            require(page.imageB64.isNotBlank() && page.imageB64.length <= 1_024_000) { "A bill image is too large. Recapture this page." }
            JSONObject().put("image_b64", page.imageB64).put("mime", "image/jpeg").put("ocr_text", page.ocrText)
                .put("blocks", JSONArray(page.blocks.map { it.json() }))
        })).apply {
            if (supplierHint.isNotBlank()) put("supplier_hint", supplierHint.trim())
            if (invoiceHint.isNotBlank()) put("invoice_no_hint", invoiceHint.trim())
            if (clientUploadId != null) {
                require(clientUploadId.matches(Regex("[A-Za-z0-9_-]{1,128}"))) { "Invalid upload identity." }
                put("client_upload_id", clientUploadId)
            }
        }
    }
}

fun validBarcode(raw: String): String {
    val barcode = raw.trim()
    require(barcode.isNotBlank() && barcode.length <= 256 && barcode.none { it.isISOControl() }) { "Enter a valid product barcode (up to 256 characters)." }
    return barcode
}
