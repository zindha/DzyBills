package com.dzybills.companion.core

/** One portion of a bill paid with a single mode. */
data class TenderAmount(val mode: String, val amountPaise: Long)

/**
 * Split-tender rules shared by the phone checkout and its tests.
 *
 * The desktop requires unique modes, a positive amount per mode, and an
 * exact sum; the first tender's mode becomes the bill's headline mode.
 */
object SplitPayment {
    val MODES = listOf("cash", "upi", "card", "credit")

    fun tenders(amounts: Map<String, Long>): List<TenderAmount> =
        MODES.mapNotNull { mode -> amounts[mode]?.takeIf { it > 0 }?.let { TenderAmount(mode, it) } }

    fun total(amounts: Map<String, Long>): Long =
        MODES.sumOf { mode -> (amounts[mode] ?: 0L).coerceAtLeast(0L) }

    fun remaining(payablePaise: Long, amounts: Map<String, Long>): Long =
        payablePaise - total(amounts)

    /** Null when these amounts can be posted; otherwise the message to show. */
    fun error(payablePaise: Long, amounts: Map<String, Long>, hasCustomer: Boolean): String? {
        require(payablePaise >= 0) { "Payable cannot be negative." }
        if (amounts.values.any { it < 0 }) return "Payment amounts cannot be negative."
        val lines = tenders(amounts)
        if (lines.isEmpty()) return "Enter at least one payment amount."
        if (lines.any { it.amountPaise > 999_999_999 }) return "Each payment must be below ₹1 crore."
        if (lines.any { it.mode == "credit" } && !hasCustomer) {
            return "A credit payment needs a selected customer account."
        }
        val sum = lines.sumOf { it.amountPaise }
        return if (sum == payablePaise) null else
            "Payments total ${Money.display(sum)} but the bill payable is ${Money.display(payablePaise)}."
    }

    /** The bill's headline mode: the first tender, or cash when there are none. */
    fun primaryMode(amounts: Map<String, Long>): String = tenders(amounts).firstOrNull()?.mode ?: "cash"
}
