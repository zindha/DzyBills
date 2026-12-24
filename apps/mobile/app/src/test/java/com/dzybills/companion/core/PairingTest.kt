package com.dzybills.companion.core

import org.junit.Assert.*
import org.junit.Test

class PairingTest {
    private val pin = "A".repeat(43)
    @Test fun rejectsLegacyHttpAndUnpinnedCodes() {
        invalid("dzybills://pair?v=1&url=http%3A%2F%2F192.168.1.12&token=once")
        invalid("dzybills://pair?v=2&url=https%3A%2F%2F192.168.1.12&token=once")
        assertThrows(IllegalArgumentException::class.java) { Pairing.manual("http://desktop", "once.$pin") }
    }
    @Test fun parsesEncodedDesktopAndToken() {
        val result = Pairing.parse("dzybills://pair?v=2&url=https%3A%2F%2F192.168.1.12%3A8787&token=one%2Btime.$pin")
        assertEquals("https://192.168.1.12:8787", result.baseUrl)
        assertEquals("one+time", result.token)
        assertEquals(pin, result.pin)
        assertEquals("one+time.$pin", result.code)
    }
    @Test fun normalizesTrailingSlash() {
        assertEquals("https://desktop.local:8787", Pairing.manual("https://desktop.local:8787/", " token.$pin ").baseUrl)
    }
    @Test fun acceptsIpv6LanAddress() {
        assertEquals("https://[fd00::1]:8787", Pairing.manual("https://[fd00::1]:8787", "token.$pin").baseUrl)
    }
    @Test fun preservesDraftScopeOnlyForSameAddressOnUpgrade() {
        assertTrue(Pairing.sameEndpoint("http://desktop:7345", "https://desktop:7345"))
        assertFalse(Pairing.sameEndpoint("http://desktop:7345", "https://other:7345"))
        assertFalse(Pairing.sameEndpoint("http://desktop:7345", "https://desktop:7346"))
    }
    @Test fun rejectsWrongVersion() = invalid("dzybills://pair?v=1&url=https%3A%2F%2Flocalhost&token=x.$pin")
    @Test fun rejectsOtherScheme() = invalid("https://pair?v=2&url=https%3A%2F%2Flocalhost&token=x.$pin")
    @Test fun rejectsMissingToken() = invalid("dzybills://pair?v=2&url=https%3A%2F%2Flocalhost")
    @Test fun rejectsDuplicateParameters() = invalid("dzybills://pair?v=2&v=2&url=https%3A%2F%2Flocalhost&token=x.$pin")
    @Test fun rejectsCredentials() = assertThrows(IllegalArgumentException::class.java) { Pairing.manual("https://user:pass@desktop.local", "x.$pin") }.let { Unit }
    @Test fun rejectsPathQueryAndFragment() {
        listOf("https://desktop/a", "https://desktop?x=y", "https://desktop#f", "file:///local", "https://desktop:99999").forEach {
            assertThrows(IllegalArgumentException::class.java) { Pairing.manual(it, "x.$pin") }
        }
    }
    @Test fun rejectsBlankAndControlToken() {
        listOf(" ", "a\nb").forEach { assertThrows(IllegalArgumentException::class.java) { Pairing.manual("https://desktop", "$it.$pin") } }
    }
    private fun invalid(uri: String) { assertThrows(IllegalArgumentException::class.java) { Pairing.parse(uri) } }
}
