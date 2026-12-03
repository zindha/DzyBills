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
data class SaleResult(val ok: Boolean, val lineName: String, val qty: Int, val message: String)
data class StockResult(val ok: Boolean, val medicineName: String, val message: String)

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
}
