package com.dzybills.companion.core

import java.net.URI
import java.net.URLDecoder

data class Pairing(val baseUrl: String, val token: String) {
    companion object {
        fun parse(raw: String): Pairing {
            require(raw.length <= 8192) { "Pairing QR is too long." }
            val uri = try { URI(raw.trim()) } catch (_: Exception) { throw IllegalArgumentException("Invalid pairing QR URL.") }
            require(uri.scheme == "dzybills" && uri.host == "pair" && uri.port == -1 && uri.userInfo == null && uri.path.isNullOrEmpty() && uri.fragment == null) {
                "Scan the DzyBills pairing QR shown on the desktop."
            }
            val query = mutableMapOf<String, String>()
            try {
                (uri.rawQuery ?: "").split('&').forEach { entry ->
                    val pair = entry.split('=', limit = 2)
                    require(pair.size == 2)
                    val key = URLDecoder.decode(pair[0], "UTF-8")
                    require(key !in query) { "Duplicate pairing parameter." }
                    query[key] = URLDecoder.decode(pair[1], "UTF-8")
                }
            } catch (_: Exception) { throw IllegalArgumentException("Invalid or duplicate pairing parameters.") }
            require(query["v"] == "1") { "This pairing QR version is not supported. Use a v1 desktop QR." }
            return manual(query["url"] ?: "", query["token"] ?: "")
        }

        fun manual(baseUrl: String, token: String): Pairing {
            val clean = token.trim()
            require(clean.isNotBlank() && clean.length <= 4096 && clean.none { it.isISOControl() }) { "Enter a valid one-time pairing token." }
            return Pairing(validateBaseUrl(baseUrl), clean)
        }

        fun validateBaseUrl(raw: String): String {
            val uri = try { URI(raw.trim()) } catch (_: Exception) { throw IllegalArgumentException("Enter the desktop URL, for example http://192.168.1.12:8787.") }
            require(uri.scheme?.lowercase() in setOf("http", "https") && !uri.host.isNullOrBlank() && uri.userInfo == null &&
                uri.path in listOf("", "/") && uri.query == null && uri.fragment == null && (uri.port == -1 || uri.port in 1..65535)) {
                "Use an HTTP(S) desktop URL with a host and optional port, without a path, query, or password."
            }
            return URI(uri.scheme.lowercase(), null, uri.host.lowercase(), uri.port, "", null, null).toASCIIString()
        }
    }
}
