package com.dzybills.companion.core

fun normalizeOcr(raw: String): String = raw.replace("\r\n", "\n").replace('\r', '\n').replace('\u00a0', ' ')
    .lineSequence().map { it.replace(Regex("[\\t ]+"), " ").trim() }.joinToString("\n")
    .replace(Regex("\n{3,}"), "\n\n").trim()
