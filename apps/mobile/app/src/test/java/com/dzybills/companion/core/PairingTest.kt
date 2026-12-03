package com.dzybills.companion.core

import org.junit.Assert.*
import org.junit.Test

class PairingTest {
    @Test fun parsesEncodedDesktopAndToken() {
        val result = Pairing.parse("dzybills://pair?v=1&url=http%3A%2F%2F192.168.1.12%3A8787&token=one%2Btime")
        assertEquals("http://192.168.1.12:8787", result.baseUrl)
        assertEquals("one+time", result.token)
    }
    @Test fun normalizesTrailingSlash() {
        assertEquals("https://desktop.local:8787", Pairing.manual("https://desktop.local:8787/", " token ").baseUrl)
    }
    @Test fun acceptsIpv6LanAddress() {
        assertEquals("http://[fd00::1]:8787", Pairing.manual("http://[fd00::1]:8787", "token").baseUrl)
    }
    @Test fun rejectsWrongVersion() = invalid("dzybills://pair?v=2&url=http%3A%2F%2Flocalhost&token=x")
    @Test fun rejectsOtherScheme() = invalid("https://pair?v=1&url=http%3A%2F%2Flocalhost&token=x")
    @Test fun rejectsMissingToken() = invalid("dzybills://pair?v=1&url=http%3A%2F%2Flocalhost")
    @Test fun rejectsDuplicateParameters() = invalid("dzybills://pair?v=1&v=1&url=http%3A%2F%2Flocalhost&token=x")
    @Test fun rejectsCredentials() = assertThrows(IllegalArgumentException::class.java) { Pairing.manual("http://user:pass@desktop.local", "x") }.let { Unit }
    @Test fun rejectsPathQueryAndFragment() {
        listOf("http://desktop/a", "http://desktop?x=y", "http://desktop#f", "file:///local", "http://desktop:99999").forEach {
            assertThrows(IllegalArgumentException::class.java) { Pairing.manual(it, "x") }
        }
    }
    @Test fun rejectsBlankAndControlToken() {
        listOf(" ", "a\nb").forEach { assertThrows(IllegalArgumentException::class.java) { Pairing.manual("http://desktop", it) } }
    }
    private fun invalid(uri: String) { assertThrows(IllegalArgumentException::class.java) { Pairing.parse(uri) } }
}
