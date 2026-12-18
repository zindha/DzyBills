package com.dzybills.companion.core

import org.json.JSONArray
import org.json.JSONObject
import java.math.BigDecimal
import java.time.LocalDate
import java.time.format.DateTimeParseException

data class PairedDevice(val deviceToken: String, val tenantName: String, val branchName: String, val expiresAt: String?)
data class Health(val status: String, val version: String)
data class Medicine(val id: String, val name: String, val pack: String, val mrpPaise: Long, val composition: String, val manufacturer: String) {
    companion object {
        fun parse(json: JSONObject) = Medicine(json.get("id").toString(), json.getString("name"), json.optString("pack"),
            json.optLong("mrp_paise"), json.optString("composition"), json.optString("manufacturer"))
    }
}
data class ScanLookup(val found: Boolean, val medicine: Medicine?, val needsBatch: Boolean)
data class BarcodeRegistration(val medicineId: String, val barcode: String, val alreadyRegistered: Boolean, val medicineName: String) {
    companion object {
        fun parse(json: JSONObject): BarcodeRegistration {
            require(json.optBoolean("ok")) { "Desktop did not confirm the barcode registration." }
            return BarcodeRegistration(json.getString("medicine_id"), json.getString("barcode"),
                json.optBoolean("already_registered"), json.optString("medicine_name"))
        }
    }
}
data class BatchCandidate(val medicine: Medicine, val batchNumber: String, val expiry: String, val unitsOnHand: Long, val mrpPaise: Long, val barcodes: List<String>) {
    companion object {
        fun parse(json: JSONObject): BatchCandidate {
            val barcodes = json.optJSONArray("barcodes")
            return BatchCandidate(Medicine.parse(json.getJSONObject("medicine")), json.getString("batch_number"),
                json.getString("expiry"), json.optLong("units_on_hand"), json.optLong("mrp_paise"),
                (0 until (barcodes?.length() ?: 0)).map { barcodes!!.getString(it) })
        }
    }
}
data class SaleResult(val ok: Boolean, val lineName: String, val qty: Int, val message: String)
data class StockResult(val ok: Boolean, val medicineName: String, val message: String)


data class AuditBatch(val batchId: String, val batchNumber: String, val expiry: String, val unitsOnHand: Int, val mrpPaise: Long) {
    companion object {
        fun parse(json: JSONObject) = AuditBatch(json.getString("batch_id"), json.getString("batch_number"),
            json.getString("expiry"), json.getInt("units_on_hand"), json.optLong("mrp_paise"))
    }
}
data class AuditBasketLine(val medicineId: String, val medicineName: String, val batchNumber: String, val expiry: String, val systemUnits: Int, val countedUnits: Int) {
    init {
        require(medicineId.isNotBlank()) { "Choose a medicine first." }
        require(batchNumber.isNotBlank() && batchNumber.none { it.isISOControl() }) { "Batch number is required." }
        require(countedUnits >= 0) { "Counted units cannot be negative." }
    }
}
data class AuditReceipt(val auditId: String, val auditDate: String, val lineCount: Int, val totalVariance: Int) {
    companion object {
        fun parse(json: JSONObject): AuditReceipt {
            require(json.optBoolean("ok")) { "Desktop did not confirm the stock audit." }
            return AuditReceipt(json.getString("audit_id"), json.getString("audit_date"),
                json.getInt("line_count"), json.getInt("total_variance"))
        }
    }
}
data class SaleCartLine(val medicineId: String, val name: String, val qty: Int, val mrpPaise: Long)
data class SaleQuoteLine(
    val medicineId: String, val medicineName: String, val units: Int, val freeUnits: Int,
    val offerName: String?, val discountBp: Int, val unitPricePaise: Long?, val discountPaise: Long,
    val totalPaise: Long,
)
data class SaleQuote(
    val lines: List<SaleQuoteLine>, val taxablePaise: Long, val cgstPaise: Long,
    val sgstPaise: Long, val roundOffPaise: Long, val subtotalPaise: Long,
    val loyaltyDiscountPaise: Long, val payablePaise: Long,
) {
    companion object {
        fun parse(json: JSONObject): SaleQuote {
            val lines = json.getJSONArray("lines")
            return SaleQuote(
                lines = (0 until lines.length()).map { index ->
                    val line = lines.getJSONObject(index)
                    SaleQuoteLine(
                        line.getString("medicine_id"), line.getString("medicine_name"),
                        line.getInt("units"), line.optInt("free_units", 0),
                        line.opt("offer_name")?.takeUnless { it == JSONObject.NULL || it == "" }?.toString(),
                        line.optInt("discount_bp", 0),
                        if (line.isNull("unit_price_paise")) null else line.optLong("unit_price_paise"),
                        line.optLong("discount_paise"), line.getLong("total_paise"),
                    )
                },
                json.getLong("taxable_paise"), json.getLong("cgst_paise"),
                json.getLong("sgst_paise"), json.getLong("round_off_paise"),
                json.getLong("subtotal_paise"), json.getLong("loyalty_discount_paise"),
                json.getLong("payable_paise"),
            )
        }
    }
}
data class SaleDoctor(val id: String, val name: String, val registration: String, val specialty: String) {
    companion object {
        fun parse(json: JSONObject) = SaleDoctor(json.getString("id"), json.getString("name"),
            json.optString("registration"), json.optString("specialty"))
    }
}
data class SaleCustomer(val id: String, val name: String, val phone: String, val outstandingPaise: Long, val points: Long) {
    companion object {
        fun parse(json: JSONObject) = SaleCustomer(json.getString("id"), json.getString("name"),
            json.optString("phone"), json.optLong("outstanding_paise"), json.optLong("points"))
    }
}
data class SaleReceipt(
    val clientSaleId: String, val invoiceId: String, val invoiceNumber: String,
    val totalPaise: Long, val loyaltyPointsEarned: Long, val loyaltyPointsRedeemed: Long,
    val loyaltyDiscountPaise: Long, val receiptText: String,
) {
    companion object {
        fun parse(json: JSONObject): SaleReceipt {
            require(json.optBoolean("ok")) { "Desktop did not confirm the sale." }
            val number = json.getString("invoice_number")
            require(number.isNotBlank()) { "Desktop returned an invalid invoice number." }
            return SaleReceipt(
                json.getString("client_sale_id"), json.getString("invoice_id"), number,
                json.getLong("total_paise"), json.optLong("loyalty_points_earned"),
                json.optLong("loyalty_points_redeemed"), json.optLong("loyalty_discount_paise"),
                json.optString("receipt_text"),
            )
        }
    }
}

data class UploadReceipt(val uploadId: String, val status: String, val message: String = "", val draftLines: String? = null) {
    val lineCount: Int? get() = runCatching { draftLines?.let { JSONArray(it).length() } }.getOrNull()
    fun json() = JSONObject().put("upload_id", uploadId).put("status", status).put("message", message)
        .apply { draftLines?.let { put("draft_lines", org.json.JSONTokener(it).nextValue()) } }
    companion object {
        fun parse(json: JSONObject): UploadReceipt {
            val id = json.getString("upload_id")
            val status = json.getString("status")
            require(id.isNotBlank() && status.isNotBlank()) { "Desktop returned an invalid upload receipt. Check pending bills before uploading again." }
            return UploadReceipt(id, status, json.optString("message"), json.opt("draft_lines")?.takeUnless { it == JSONObject.NULL }?.toString())
        }
    }
}

data class OcrBlock(val text: String, val x: Int, val y: Int, val w: Int, val h: Int) {
    init { require(x >= 0 && y >= 0 && w >= 0 && h >= 0) { "Invalid OCR block coordinates." } }
    fun json() = JSONObject().put("text", text).put("x", x).put("y", y).put("w", w).put("h", h)
    companion object {
        fun fromJson(array: JSONArray) = (0 until array.length()).map { index ->
            val item = array.getJSONObject(index)
            OcrBlock(item.getString("text"), item.getInt("x"), item.getInt("y"), item.getInt("w"), item.getInt("h"))
        }
    }
}
data class BillPayload(val imageB64: String, val ocrText: String, val blocks: List<OcrBlock>)

data class StockInput(val qty: Int, val batchNo: String, val expiry: String, val mrpPaise: Long, val costPaise: Long) {
    init {
        require(qty in 1..9999) { "Quantity must be between 1 and 9999." }
        require(batchNo.isNotBlank() && batchNo.length <= 100 && batchNo.none { it.isISOControl() }) { "Enter a batch number (up to 100 characters)." }
        try { LocalDate.parse(expiry) } catch (_: DateTimeParseException) { throw IllegalArgumentException("Choose a valid expiry date.") }
        require(mrpPaise in 0..999999999 && costPaise in 0..999999999) { "MRP and cost must be non-negative rupee amounts below ₹1 crore." }
    }
}

object Money {
    fun paise(rupees: String): Long {
        require(rupees.trim().matches(Regex("[0-9]+(?:\\.[0-9]{1,2})?"))) { "Enter rupees with at most two decimal places." }
        val result = try { BigDecimal(rupees.trim()).movePointRight(2).longValueExact() } catch (_: ArithmeticException) {
            throw IllegalArgumentException("Amount is too large.")
        }
        require(result in 0..999999999) { "Enter an amount below ₹1 crore." }
        return result
    }
    fun display(paise: Long): String = "₹${BigDecimal.valueOf(paise, 2).toPlainString()}"

    /** A plain rupee amount for prefilling an input field. */
    fun text(paise: Long): String =
        if (paise % 100 == 0L) (paise / 100).toString() else BigDecimal.valueOf(paise, 2).toPlainString()
}


data class ReturnLine(
    val invoiceLineId: String, val medicineName: String, val batchNumber: String,
    val expiry: String, val soldUnits: Int, val returnedUnits: Int,
    val returnableUnits: Int, val unitPricePaise: Long, val lineTotalPaise: Long,
) {
    companion object {
        fun parse(json: JSONObject) = ReturnLine(
            json.getString("invoice_line_id"), json.getString("medicine_name"),
            json.getString("batch_number"), json.getString("expiry"),
            json.getInt("sold_units"), json.getInt("returned_units"),
            json.getInt("returnable_units"), json.getLong("unit_price_paise"),
            json.getLong("line_total_paise"),
        )
    }
}

data class ReturnLookup(val invoiceNumber: String, val customerName: String, val lines: List<ReturnLine>) {
    companion object {
        fun parse(json: JSONObject): ReturnLookup {
            val lines = json.getJSONArray("lines")
            return ReturnLookup(
                json.getString("invoice_number"), json.optString("customer_name"),
                (0 until lines.length()).map { ReturnLine.parse(lines.getJSONObject(it)) },
            )
        }
    }
}

data class ReturnReceipt(
    val clientReturnId: String, val invoiceNumber: String, val creditNoteNumber: String,
    val medicineName: String, val units: Int, val totalPaise: Long,
) {
    companion object {
        fun parse(json: JSONObject): ReturnReceipt {
            require(json.optBoolean("ok")) { "Desktop did not confirm the return." }
            return ReturnReceipt(
                json.getString("client_return_id"), json.getString("invoice_number"),
                json.getString("credit_note_number"), json.getString("medicine_name"),
                json.getInt("units"), json.getLong("total_paise"),
            )
        }
    }
}
