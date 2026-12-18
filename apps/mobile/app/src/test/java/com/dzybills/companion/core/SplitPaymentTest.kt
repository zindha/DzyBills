package com.dzybills.companion.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SplitPaymentTest {
    @Test
    fun tendersKeepModeOrderAndDropEmptyModes() {
        val lines = SplitPayment.tenders(mapOf("credit" to 100L, "cash" to 500L, "upi" to 0L))
        assertEquals(listOf("cash", "credit"), lines.map { it.mode })
        assertEquals(600L, SplitPayment.total(mapOf("cash" to 500L, "upi" to 100L)))
    }

    @Test
    fun exactSumPassesAndMismatchExplainsTheDifference() {
        assertNull(SplitPayment.error(500, mapOf("cash" to 200, "upi" to 300), false))
        val wrong = SplitPayment.error(500, mapOf("cash" to 200, "upi" to 200), false)
        assertNotNull(wrong)
        assertTrue(wrong!!.contains("₹4.00") && wrong.contains("₹5.00"))
        assertEquals(100L, SplitPayment.remaining(500, mapOf("cash" to 400)))
    }

    @Test
    fun creditPortionNeedsACustomer() {
        assertNotNull(SplitPayment.error(500, mapOf("cash" to 200, "credit" to 300), false))
        assertNull(SplitPayment.error(500, mapOf("cash" to 200, "credit" to 300), true))
    }

    @Test
    fun emptyAndNegativeAmountsAreRejected() {
        assertNotNull(SplitPayment.error(500, emptyMap(), true))
        assertNotNull(SplitPayment.error(500, mapOf("cash" to -1), true))
        assertEquals("upi", SplitPayment.primaryMode(mapOf("card" to 10, "upi" to 20)))
        assertEquals("cash", SplitPayment.primaryMode(emptyMap()))
    }
}
