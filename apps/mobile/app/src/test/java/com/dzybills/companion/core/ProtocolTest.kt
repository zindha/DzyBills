package com.dzybills.companion.core

import org.junit.Assert.*
import org.junit.Test

class ProtocolTest {
    @Test fun pairBodyUsesContractKeys() {
        val body = Requests.pair("once", "phone-1", "Counter phone")
        assertEquals(setOf("token", "device_id", "device_name"), body.keys().asSequence().toSet())
        assertEquals("once", body.getString("token"))
        assertEquals("phone-1", body.getString("device_id"))
        assertEquals("Counter phone", body.getString("device_name"))
    }
    @Test fun scanBodyIncludesMode() {
        assertEquals("stock", Requests.scan("890123", "stock").getString("mode"))
        assertEquals("890123", Requests.scan("890123", "sale").getString("barcode"))
        assertThrows(IllegalArgumentException::class.java) { Requests.scan("x", "invalid") }
    }
    @Test fun saleBodyUsesIntegerQty() {
        val body = Requests.sale("890123", 3)
        assertEquals(3, body.getInt("qty"))
        assertEquals(setOf("barcode", "qty"), body.keys().asSequence().toSet())
    }
    @Test fun stockBodyUsesPaiseAndIsoExpiry() {
        val body = Requests.stock("890123", StockInput(4, "B17", "2027-04-30", 10550, 8025))
        assertEquals(4, body.getInt("qty"))
        assertEquals("B17", body.getString("batch_no"))
        assertEquals("2027-04-30", body.getString("expiry"))
        assertEquals(10550, body.getInt("mrp_paise"))
        assertEquals(8025, body.getInt("cost_paise"))
    }
    @Test fun auditBodyUsesMedicineBatchAndCountedUnits() {
        val body = Requests.audit(listOf(
            AuditBasketLine("m1", "Dolo", "B17", "2027-04-30", 10, 7),
            AuditBasketLine("m2", "Crocin", "B2", "2027-01-31", 5, 5),
        ))
        val lines = body.getJSONArray("lines")
        assertEquals(2, lines.length())
        assertEquals("m1", lines.getJSONObject(0).getString("medicine_id"))
        assertEquals("B17", lines.getJSONObject(0).getString("batch_number"))
        assertEquals(7, lines.getJSONObject(0).getInt("counted_units"))
        assertThrows(IllegalArgumentException::class.java) { Requests.audit(emptyList()) }
    }
    @Test fun billsEncodeImageAndBlockCoordinates() {
        val body = Requests.bill(listOf(BillPayload("YWJj", "Invoice 1", listOf(OcrBlock("Invoice", 2, 3, 40, 10)))), "Supplier", "I-1")
        val page = body.getJSONArray("pages").getJSONObject(0)
        assertEquals("YWJj", page.getString("image_b64"))
        assertEquals("image/jpeg", page.getString("mime"))
        assertEquals("Invoice 1", page.getString("ocr_text"))
        val block = page.getJSONArray("blocks").getJSONObject(0)
        assertEquals(2, block.getInt("x"))
        assertEquals(3, block.getInt("y"))
        assertEquals(40, block.getInt("w"))
        assertEquals(10, block.getInt("h"))
        assertEquals("Supplier", body.getString("supplier_hint"))
        assertEquals("I-1", body.getString("invoice_no_hint"))
    }
    @Test fun omitsEmptyBillHints() {
        val body = Requests.bill(listOf(BillPayload("YWJj", "", emptyList())), " ", "")
        assertFalse(body.has("supplier_hint"))
        assertFalse(body.has("invoice_no_hint"))
    }
    @Test fun validatesStockAndMoneyWithoutFloatingPointRounding() {
        assertEquals(10010L, Money.paise("100.10"))
        assertEquals(29L, Money.paise("0.29"))
        listOf("-1", "10.999", "NaN", "").forEach {
            assertThrows(IllegalArgumentException::class.java) { Money.paise(it) }
        }
        assertThrows(IllegalArgumentException::class.java) { StockInput(0, "B", "2027-01-01", 1, 1) }
        assertThrows(IllegalArgumentException::class.java) { StockInput(1, " ", "2027-01-01", 1, 1) }
        assertThrows(IllegalArgumentException::class.java) { StockInput(1, "B", "2027-02-30", 1, 1) }
    }
    @Test fun maps401ToRepair() {
        val error = ApiFailure.from(401, """{"error":"revoked","message":"Expired"}""")
        assertTrue(error.rePair)
        assertEquals("revoked", error.code)
        assertTrue(error.message!!.contains("pair", ignoreCase = true))
    }
    @Test fun maps413ToImageTooLarge() {
        val error = ApiFailure.from(413, """{"error":"large","message":"proxy limit"}""")
        assertTrue(error.message!!.contains("too large", ignoreCase = true))
        assertFalse(error.rePair)
    }
    @Test fun preservesValidationConflictAndServerMessages() {
        listOf(400, 409, 422, 500).forEach { status ->
            val error = ApiFailure.from(status, """{"error":"invalid","message":"Batch is closed"}""")
            assertEquals(status, error.status)
            assertEquals("Batch is closed", error.message)
        }
    }
    @Test fun handlesNonJsonErrorResponse() {
        val error = ApiFailure.from(500, "<html>failure</html>")
        assertEquals(500, error.status)
        assertFalse(error.message!!.contains("<html>"))
    }
}
