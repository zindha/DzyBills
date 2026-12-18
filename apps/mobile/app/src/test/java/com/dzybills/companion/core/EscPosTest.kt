package com.dzybills.companion.core

import org.junit.Assert.*
import org.junit.Test

class EscPosTest {
    @Test fun receiptStartsWithInitAndPc437() {
        val bytes = EscPos.receipt("Hello")
        assertArrayEquals(byteArrayOf(0x1B, '@'.code.toByte(), 0x1B, 't'.code.toByte(), 0), bytes.copyOfRange(0, 5))
    }
    @Test fun rupeeAndUnsupportedGlyphsAreTransliterated() {
        val bytes = EscPos.receipt("Bill ₹100\nதமிழ் ok")
        val text = bytes.toString(Charsets.ISO_8859_1)
        assertTrue(text.contains("Rs.100"))
        assertTrue(text.contains("???? ok"))
        assertFalse(text.contains("₹"))
    }
    @Test fun totalLineIsBoldAndReceiptEndsWithFeedAndCut() {
        val bytes = EscPos.receipt("Items\nTOTAL 550.00")
        val boldOn = byteArrayOf(0x1B, 'E'.code.toByte(), 1)
        assertTrue(bytes.toList().windowed(3).any { it == boldOn.toList() })
        assertArrayEquals(byteArrayOf(0x1B, 'd'.code.toByte(), 3, 0x1D, 'V'.code.toByte(), 1), bytes.copyOfRange(bytes.size - 6, bytes.size))
    }
    @Test fun linesEndWithLf() {
        val bytes = EscPos.receipt("One\nTwo")
        assertTrue(bytes.contains('\n'.code.toByte()))
    }
}
