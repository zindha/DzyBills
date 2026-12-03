package com.dzybills.companion.core

data class ScanSelection(val barcode: String = "", val qty: Int = 1) {
    fun record(raw: String): ScanSelection {
        val next = validBarcode(raw)
        return ScanSelection(next, if (next == barcode) (qty + 1).coerceAtMost(9999) else 1)
    }
}
