package com.dzybills.companion.core

import org.junit.Assert.*
import org.junit.Test

class OcrAndScanTest {
    @Test fun normalizesOcrWhitespaceWithoutInventingNumbers() {
        assertEquals("Invoice 104\nMRP 10.50\n\nGST 5%", normalizeOcr("  Invoice\u00a0104\r\nMRP\t10.50  \r\n\r\n\r\nGST 5%  "))
    }
    @Test fun preservesTamilAndMedicinePunctuation() {
        assertEquals("மருந்து\nParacetamol 500-mg / 10's", normalizeOcr("மருந்து\nParacetamol 500-mg / 10's"))
    }
    @Test fun sameBarcodeIncrementsQty() {
        val line = ScanSelection().record("890123").record("890123")
        assertEquals("890123", line.barcode)
        assertEquals(2, line.qty)
    }
    @Test fun differentBarcodeStartsNewQty() {
        val line = ScanSelection().record("890123").record("890123").record("890124")
        assertEquals("890124", line.barcode)
        assertEquals(1, line.qty)
    }
    @Test fun quantityIsBoundedAndLeadingZerosPreserved() {
        assertEquals(9999, ScanSelection("00012", 9999).record("00012").qty)
        assertEquals("00012", ScanSelection().record("00012").barcode)
        assertThrows(IllegalArgumentException::class.java) { ScanSelection().record(" ") }
    }
}
