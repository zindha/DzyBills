package com.dzybills.companion.core

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class HeldBillsTest {
    private fun cart() = HeldBillCart(
        lines = listOf(SaleCartLine("m1", "Dolo 650", 2, 2500)),
        customerId = "c1",
        customerName = "Meena",
        customerPhone = "9876543210",
        paymentMode = "cash",
        loyaltyPoints = 2,
        tenders = listOf(TenderAmount("cash", 4000), TenderAmount("upi", 1000)),
    )

    @Test
    fun draftCarriesIdsUnitsTendersAndCustomer() {
        val draft = HeldBills.draftJson(cart())
        assertEquals("cash", draft.getString("payment_mode_code"))
        assertEquals(2, draft.getLong("loyalty_points"))
        assertEquals("c1", draft.getString("customer_id"))
        val line = draft.getJSONArray("lines").getJSONObject(0)
        assertEquals("m1", line.getString("medicine_id"))
        assertEquals(2, line.getInt("units"))
        assertEquals(0, line.getInt("discount_bp"))
        val tender = draft.getJSONArray("tenders").getJSONObject(0)
        assertEquals("cash", tender.getString("mode_code"))
        assertEquals(4000, tender.getLong("amount_paise"))
    }

    @Test
    fun draftRoundTripKeepsCartWithoutStaleNames() {
        val back = HeldBills.cartFromDraft(HeldBills.draftJson(cart()))
        assertEquals("m1", back.lines.single().medicineId)
        assertEquals("", back.lines.single().name)
        assertEquals(2, back.loyaltyPoints)
        assertEquals("Meena", back.customerName)
        assertEquals(listOf(TenderAmount("cash", 4000), TenderAmount("upi", 1000)), back.tenders)
    }

    @Test
    fun emptyCartCannotBeHeld() {
        assertThrows(IllegalArgumentException::class.java) {
            HeldBills.draftJson(HeldBillCart(lines = emptyList()))
        }
    }

    @Test
    fun parseReadsAListedHeldBill() {
        val json = JSONObject()
            .put("id", "h1")
            .put("label", "Meena 🕘 morning")
            .put("created_at", 42)
            .put("draft", HeldBills.draftJson(cart()))
        val bill = HeldBills.parse(json)
        assertEquals("h1", bill.id)
        assertEquals("Meena 🕘 morning", bill.label)
        assertEquals(1, bill.lineCount)
        assertEquals(2, bill.itemCount)
        assertEquals("c1", bill.cart.customerId)
        assertEquals("cash", bill.cart.paymentMode)
    }

    @Test
    fun localCopyKeepsNamesForRepeat() {
        val back = HeldBills.parseLocal(HeldBills.localJson(cart()))
        assertEquals("Dolo 650", back.lines.single().name)
        assertEquals(2500, back.lines.single().mrpPaise)
        assertEquals("Meena", back.customerName)
        assertEquals("cash", back.paymentMode)
        assertEquals(listOf(TenderAmount("cash", 4000), TenderAmount("upi", 1000)), back.tenders)
    }

    @Test
    fun quoteFillsOnlyBlankNames() {
        val quote = SaleQuote(
            lines = listOf(SaleQuoteLine("m1", "Dolo 650", 2, 0, null, 0, 2500, 0, 5000)),
            taxablePaise = 4464, cgstPaise = 267, sgstPaise = 269, roundOffPaise = 0,
            subtotalPaise = 5000, loyaltyDiscountPaise = 0, payablePaise = 5000,
        )
        val resumed = HeldBillCart(lines = listOf(SaleCartLine("m1", "", 2, 0)))
        assertEquals("Dolo 650", HeldBills.applyQuote(resumed, quote).lines.single().name)
        val named = HeldBillCart(lines = listOf(SaleCartLine("m1", "Dolo", 2, 2500)))
        assertEquals("Dolo", HeldBills.applyQuote(named, quote).lines.single().name)
    }

    @Test
    fun blankOptionalFieldsTravelAsNull() {
        val draft = HeldBills.draftJson(HeldBillCart(lines = listOf(SaleCartLine("m1", "", 1, 0))))
        assertTrue(draft.isNull("customer_id"))
        assertTrue(draft.isNull("customer_name"))
        assertNull(HeldBills.cartFromDraft(draft).customerId)
    }
}
