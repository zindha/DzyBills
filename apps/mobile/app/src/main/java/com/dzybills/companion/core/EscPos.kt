package com.dzybills.companion.core

import java.io.ByteArrayOutputStream

/**
 * Encodes already-rendered receipt text as ESC/POS bytes, mirroring the
 * desktop encoder: PC437 init, bold TOTAL line, feed and cut. The rupee
 * sign becomes `Rs.` and glyphs outside the printer code page become `?`
 * (thermal printers have no rupee or Tamil fonts).
 */
object EscPos {
    private const val ESC: Byte = 0x1B
    private const val GS: Byte = 0x1D

    fun receipt(text: String): ByteArray {
        val out = ByteArrayOutputStream(text.length + 64)
        out.write(byteArrayOf(ESC, '@'.code.toByte()))
        out.write(byteArrayOf(ESC, 't'.code.toByte(), 0))
        for (line in text.lines()) {
            if (line.startsWith("TOTAL")) {
                out.write(byteArrayOf(ESC, 'E'.code.toByte(), 1))
                pushLine(out, line)
                out.write(byteArrayOf(ESC, 'E'.code.toByte(), 0))
            } else {
                pushLine(out, line)
            }
        }
        out.write(byteArrayOf(ESC, 'd'.code.toByte(), 3))
        out.write(byteArrayOf(GS, 'V'.code.toByte(), 1))
        return out.toByteArray()
    }

    private fun pushLine(out: ByteArrayOutputStream, line: String) {
        for (ch in line) {
            when {
                ch == '₹' -> out.write("Rs.".toByteArray(Charsets.US_ASCII))
                ch == '—' || ch == '–' -> out.write('-'.code)
                ch == '·' -> out.write('.'.code)
                ch == '…' -> out.write("...".toByteArray(Charsets.US_ASCII))
                ch == '\t' -> out.write(' '.code)
                ch.code in 32..126 -> out.write(ch.code)
                else -> out.write('?'.code)
            }
        }
        out.write('\n'.code)
    }
}
