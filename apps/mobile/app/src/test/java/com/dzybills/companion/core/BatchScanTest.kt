package com.dzybills.companion.core

import org.junit.Assert.*
import org.junit.Test

class BatchScanTest {
    @Test fun labelledBatchAndMonthYearExpiry() {
        val parsed = BatchScan.parse("Dolo 650\nB.No: AB1234 EXP 02/27\nMRP 25.00")
        assertEquals("AB1234", parsed.batchNo)
        assertEquals("2027-02-28", parsed.expiryIso)
    }
    @Test fun batchLabelWithDashKeepsHyphenInside() {
        val parsed = BatchScan.parse("Batch No - XK-991")
        assertEquals("XK-991", parsed.batchNo)
        assertNull(parsed.expiryIso)
    }
    @Test fun unlabelledNumbersAreNeverGuessed() {
        val parsed = BatchScan.parse("8901234567890 1234 02/27")
        assertNull(parsed.batchNo)
        assertNull(parsed.expiryIso)
    }
    @Test fun fourDigitYearExpiryUsesMonthEnd() {
        val parsed = BatchScan.parse("Batch AB12 Expiry 11/2026")
        assertEquals("AB12", parsed.batchNo)
        assertEquals("2026-11-30", parsed.expiryIso)
    }
    @Test fun fullIsoExpiryIsKeptAndTrailingPunctuationTrimmed() {
        val parsed = BatchScan.parse("Batch: QW77, EXP: 2028-01-15.")
        assertEquals("QW77", parsed.batchNo)
        assertEquals("2028-01-15", parsed.expiryIso)
    }
    @Test fun leapYearFebruaryMonthEnd() {
        assertEquals("2028-02-29", BatchScan.parse("B.No ZZ1 EXP 02/28").expiryIso)
    }
}
