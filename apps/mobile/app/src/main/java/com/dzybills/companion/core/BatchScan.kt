package com.dzybills.companion.core

import java.time.LocalDate
import java.time.YearMonth

/** Printed-pack fields read by OCR. Null means the pack did not label the field. */
data class BatchScanResult(val batchNo: String?, val expiryIso: String?)

/**
 * Extracts only explicitly labelled batch/expiry values from pack OCR text.
 * Unlabelled numbers are never guessed to be a batch or an expiry.
 */
object BatchScan {
    private val batchPattern = Regex(
        """(?i)(?:\bB\.?\s*No\.?|\bBatch\s*No\.?|\bBatch)\s*[:#\-]?\s*([A-Za-z0-9][A-Za-z0-9\-/]{2,39})""",
    )
    private val isoExpiryPattern = Regex(
        """(?i)(?:\bEXP\.?|\bExpiry)\s*[:#\-]?\s*(\d{4})-(\d{1,2})-(\d{1,2})""",
    )
    private val monthExpiryPattern = Regex(
        """(?i)(?:\bEXP\.?|\bExpiry)\s*[:#\-]?\s*(0?[1-9]|1[0-2])\s*[/\-]\s*(\d{4}|\d{2})""",
    )

    fun parse(text: String): BatchScanResult =
        BatchScanResult(batchPattern.find(text)?.groupValues?.get(1), expiry(text))

    private fun expiry(text: String): String? {
        isoExpiryPattern.find(text)?.let { match ->
            val (year, month, day) = match.destructured
            return runCatching { LocalDate.of(year.toInt(), month.toInt(), day.toInt()).toString() }.getOrNull()
        }
        val match = monthExpiryPattern.find(text) ?: return null
        val (monthText, yearText) = match.destructured
        val year = yearText.toInt().let { if (yearText.length == 2) 2000 + it else it }
        if (year !in 1900..2999) return null
        return YearMonth.of(year, monthText.toInt()).atEndOfMonth().toString()
    }
}
