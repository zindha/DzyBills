package com.dzybills.companion.core

/**
 * Builds WhatsApp/SMS share links. Messages open in the operator's own
 * WhatsApp or SMS app for review; nothing is sent by this app.
 * Mirrors the desktop domain `whatsapp_share_url` rules.
 */
object ShareLinks {
    fun normalizeIndianMobile(phone: String?): String? {
        if (phone.isNullOrBlank()) return null
        var digits = phone.filter { it in '0'..'9' }
        if (digits.length == 11 && digits.startsWith("0")) digits = digits.substring(1)
        return when {
            digits.length == 10 -> "91$digits"
            digits.length == 12 && digits.startsWith("91") -> digits
            else -> null
        }
    }

    fun whatsappUrl(phone: String?, text: String): String {
        val encoded = percentEncode(text)
        val number = normalizeIndianMobile(phone)
        return if (number != null) "https://wa.me/$number?text=$encoded" else "https://wa.me/?text=$encoded"
    }

    fun smsUri(phone: String?, text: String): String {
        val number = normalizeIndianMobile(phone)
        val target = if (number != null) "+$number" else ""
        return "smsto:$target?body=${percentEncode(text)}"
    }

    fun reminderText(pharmacyName: String, customerName: String, outstandingPaise: Long): String =
        "Hello $customerName, this is $pharmacyName. Your outstanding balance is " +
            "${Money.display(outstandingPaise)}. Please visit the store or contact us to pay. Thank you."

    fun percentEncode(text: String): String {
        val out = StringBuilder()
        for (byte in text.toByteArray(Charsets.UTF_8)) {
            val value = byte.toInt() and 0xFF
            val ch = value.toChar()
            if (ch in 'A'..'Z' || ch in 'a'..'z' || ch in '0'..'9' || ch == '-' || ch == '_' || ch == '.' || ch == '~') {
                out.append(ch)
            } else {
                out.append('%').append(String.format("%02X", value))
            }
        }
        return out.toString()
    }
}
