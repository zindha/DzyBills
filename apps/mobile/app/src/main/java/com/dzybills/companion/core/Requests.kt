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
    fun sale(barcode: String, qty: Int): JSONObject {
        require(qty in 1..9999) { "Quantity must be between 1 and 9999." }
        return JSONObject().put("barcode", validBarcode(barcode)).put("qty", qty)
    }
    fun stock(barcode: String, stock: StockInput): JSONObject = JSONObject()
        .put("barcode", validBarcode(barcode)).put("qty", stock.qty).put("batch_no", stock.batchNo)
        .put("expiry", stock.expiry).put("mrp_paise", stock.mrpPaise).put("cost_paise", stock.costPaise)

    fun bill(pages: List<BillPayload>, supplierHint: String = "", invoiceHint: String = ""): JSONObject {
        require(pages.size in 1..5) { "Add between one and five bill pages." }
        return JSONObject().put("pages", JSONArray(pages.map { page ->
            require(page.imageB64.isNotBlank() && page.imageB64.length <= 1_024_000) { "A bill image is too large. Recapture this page." }
            JSONObject().put("image_b64", page.imageB64).put("mime", "image/jpeg").put("ocr_text", page.ocrText)
                .put("blocks", JSONArray(page.blocks.map { it.json() }))
        })).apply {
            if (supplierHint.isNotBlank()) put("supplier_hint", supplierHint.trim())
            if (invoiceHint.isNotBlank()) put("invoice_no_hint", invoiceHint.trim())
        }
    }
}

fun validBarcode(raw: String): String {
    val barcode = raw.trim()
    require(barcode.isNotBlank() && barcode.length <= 256 && barcode.none { it.isISOControl() }) { "Enter a valid product barcode (up to 256 characters)." }
    return barcode
}
