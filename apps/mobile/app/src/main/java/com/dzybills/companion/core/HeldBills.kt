package com.dzybills.companion.core

import org.json.JSONArray
import org.json.JSONObject

/** A cart parked at the counter, restorable on the phone or the desktop. */
data class HeldBillCart(
    val lines: List<SaleCartLine>,
    val customerId: String? = null,
    val customerName: String = "",
    val customerPhone: String = "",
    val paymentMode: String = "cash",
    val loyaltyPoints: Long = 0,
    val tenders: List<TenderAmount> = emptyList(),
)

/** One held bill as listed by the desktop. */
data class HeldBill(val id: String, val label: String, val createdAt: Long, val cart: HeldBillCart) {
    val lineCount: Int get() = cart.lines.size
    val itemCount: Int get() = cart.lines.sumOf { it.qty }
}

/**
 * Converts between the phone cart and the desktop's held-bill draft.
 *
 * The bridge draft stores only medicine ids and units; names and MRPs are
 * re-derived from the desktop quote when the bill resumes, so a held bill
 * never fixes a stale price. The local "last bill" copy keeps names so a
 * repeat can be shown before the new quote arrives.
 */
object HeldBills {
    fun draftJson(cart: HeldBillCart): JSONObject {
        require(cart.lines.isNotEmpty()) { "Add at least one medicine before holding the bill." }
        require(cart.lines.size <= 1000) { "A held bill can hold at most 1000 lines." }
        require(cart.paymentMode in SplitPayment.MODES) { "Choose a payment mode." }
        return JSONObject()
            .put("customer_id", cart.customerId ?: JSONObject.NULL)
            .put("customer_name", text(cart.customerName))
            .put("customer_phone", text(cart.customerPhone))
            .put("patient_address", JSONObject.NULL)
            .put("doctor_id", JSONObject.NULL)
            .put("doctor_name", JSONObject.NULL)
            .put("prescriber_registration_number", JSONObject.NULL)
            .put("prescription_number", JSONObject.NULL)
            .put("place_of_supply_state", JSONObject.NULL)
            .put("payment_mode_code", cart.paymentMode)
            .put("loyalty_points", cart.loyaltyPoints)
            .put("tenders", JSONArray(cart.tenders.map {
                JSONObject().put("mode_code", it.mode).put("amount_paise", it.amountPaise)
            }))
            .put("lines", JSONArray(cart.lines.map {
                JSONObject().put("medicine_id", it.medicineId).put("units", it.qty).put("discount_bp", 0)
            }))
    }

    fun parse(json: JSONObject): HeldBill = HeldBill(
        json.getString("id"), json.optString("label"), json.optLong("created_at"),
        cartFromDraft(json.getJSONObject("draft")),
    )

    /** Reads a bridge draft; medicine names stay blank until the quote returns. */
    fun cartFromDraft(draft: JSONObject): HeldBillCart {
        val lines = draft.optJSONArray("lines") ?: JSONArray()
        val tenders = draft.optJSONArray("tenders") ?: JSONArray()
        return HeldBillCart(
            lines = (0 until lines.length()).map { index ->
                val line = lines.getJSONObject(index)
                SaleCartLine(line.getString("medicine_id"), "", line.getInt("units"), 0)
            },
            customerId = draft.opt("customer_id")?.takeUnless { it == JSONObject.NULL }?.toString(),
            customerName = draft.optString("customer_name"),
            customerPhone = draft.optString("customer_phone"),
            paymentMode = draft.optString("payment_mode_code", "cash"),
            loyaltyPoints = draft.optLong("loyalty_points"),
            tenders = (0 until tenders.length()).map { index ->
                val tender = tenders.getJSONObject(index)
                TenderAmount(tender.getString("mode_code"), tender.getLong("amount_paise"))
            },
        )
    }

    /** Local full-fidelity copy kept for "repeat last bill". */
    fun localJson(cart: HeldBillCart): JSONObject = JSONObject()
        .put("customer_id", cart.customerId ?: JSONObject.NULL)
        .put("customer_name", cart.customerName)
        .put("customer_phone", cart.customerPhone)
        .put("payment_mode", cart.paymentMode)
        .put("loyalty_points", cart.loyaltyPoints)
        .put("tenders", JSONArray(cart.tenders.map {
            JSONObject().put("mode", it.mode).put("amount_paise", it.amountPaise)
        }))
        .put("lines", JSONArray(cart.lines.map {
            JSONObject().put("medicine_id", it.medicineId).put("name", it.name)
                .put("qty", it.qty).put("mrp_paise", it.mrpPaise)
        }))

    fun parseLocal(json: JSONObject): HeldBillCart {
        val lines = json.getJSONArray("lines")
        val tenders = json.optJSONArray("tenders") ?: JSONArray()
        return HeldBillCart(
            lines = (0 until lines.length()).map { index ->
                val line = lines.getJSONObject(index)
                SaleCartLine(
                    line.getString("medicine_id"), line.optString("name"),
                    line.getInt("qty"), line.optLong("mrp_paise"),
                )
            },
            customerId = json.opt("customer_id")?.takeUnless { it == JSONObject.NULL }?.toString(),
            customerName = json.optString("customer_name"),
            customerPhone = json.optString("customer_phone"),
            paymentMode = json.optString("payment_mode", "cash"),
            loyaltyPoints = json.optLong("loyalty_points"),
            tenders = (0 until tenders.length()).map { index ->
                val tender = tenders.getJSONObject(index)
                TenderAmount(tender.getString("mode"), tender.getLong("amount_paise"))
            },
        )
    }

    /** Fills blank names from a fresh desktop quote after resuming or repeating. */
    fun applyQuote(cart: HeldBillCart, quote: SaleQuote): HeldBillCart = cart.copy(
        lines = cart.lines.map { line ->
            val quoted = quote.lines.firstOrNull { it.medicineId == line.medicineId }
            if (line.name.isBlank() && quoted != null) line.copy(name = quoted.medicineName) else line
        },
    )

    private fun text(value: String): Any =
        value.trim().takeIf { it.isNotEmpty() } ?: JSONObject.NULL
}
