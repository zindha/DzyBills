package com.dzybills.companion.core

import java.net.URI
import java.net.URLDecoder
import java.util.Base64

class Pairing private constructor(val baseUrl: String, val token: String, val pin: String) {
    val code: String get() = "$token.$pin"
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
            require(query["v"] == "2") { "Update the desktop and scan a new HTTPS pairing code." }
            return manual(query["url"] ?: "", query["token"] ?: "")
        }

        fun manual(baseUrl: String, token: String): Pairing {
            val clean = token.trim()
            require(clean.isNotBlank() && clean.length <= 4096 && clean.none { it.isISOControl() }) { "Enter a valid one-time pairing token." }
            val secret = clean.substringBefore('.')
            val pin = clean.substringAfter('.', "")
            require(secret.isNotBlank() && validPin(pin)) { "Copy the entire code, including the desktop fingerprint after the dot." }
            return Pairing(validateBaseUrl(baseUrl), secret, pin)
        }

        fun validPin(pin: String): Boolean = pin.matches(Regex("[A-Za-z0-9_-]{43}")) &&
            Base64.getUrlEncoder().withoutPadding().encodeToString(Base64.getUrlDecoder().decode(pin)) == pin

        fun sameEndpoint(previous: String, current: String): Boolean =
            previous == current || (previous.startsWith("http://") && previous.replaceFirst("http://", "https://") == current)

        fun validateBaseUrl(raw: String): String {
            val uri = try { URI(raw.trim()) } catch (_: Exception) { throw IllegalArgumentException("Enter the desktop URL, for example https://192.168.1.12:7345.") }
            require(uri.scheme?.lowercase() == "https" && !uri.host.isNullOrBlank() && uri.userInfo == null &&
                uri.path in listOf("", "/") && uri.query == null && uri.fragment == null && (uri.port == -1 || uri.port in 1..65535)) {
                "Use an HTTPS desktop URL with a host and optional port, without a path, query, or password."
            }
            return URI(uri.scheme.lowercase(), null, uri.host.lowercase(), uri.port, "", null, null).toASCIIString()
        }
    }
}
