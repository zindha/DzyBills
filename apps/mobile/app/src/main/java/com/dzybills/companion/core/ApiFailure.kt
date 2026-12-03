package com.dzybills.companion.core

import org.json.JSONObject

class ApiFailure(val status: Int, val code: String, message: String, val rePair: Boolean = false) : Exception(message) {
    companion object {
        fun from(status: Int, body: String): ApiFailure {
            val json = runCatching { JSONObject(body) }.getOrNull()
            val code = json?.optString("error")?.ifBlank { null } ?: "http_$status"
            val message = when (status) {
                401 -> "Pairing expired or was revoked. Pair this phone with the desktop again."
                413 -> "Bill images are too large for this desktop. Remove some pages or recapture smaller images, then retry."
                else -> json?.optString("message")?.takeIf { it.isNotBlank() }?.take(1000)
                    ?: "Desktop request failed (HTTP $status). Check the desktop and retry."
            }
            return ApiFailure(status, code, message, rePair = status == 401)
        }
    }
}
