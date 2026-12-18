package com.dzybills.companion.core

import org.junit.Assert.*
import org.junit.Test

class ShareLinksTest {
    @Test fun indianMobilesAreNormalised() {
        for (phone in listOf("9876543210", "+91 98765-43210", "09876543210", "919876543210")) {
            assertEquals(phone, "919876543210", ShareLinks.normalizeIndianMobile(phone))
        }
        assertNull(ShareLinks.normalizeIndianMobile(""))
        assertNull(ShareLinks.normalizeIndianMobile(null))
        assertNull(ShareLinks.normalizeIndianMobile("12345"))
        assertNull(ShareLinks.normalizeIndianMobile("+1 555 0100"))
    }
    @Test fun whatsappUrlEncodesTextAsUtf8() {
        assertEquals(
            "https://wa.me/919876543210?text=Bill%20%E2%82%B9100%0ATotal%20a%2Bb%20%26%20c%3F",
            ShareLinks.whatsappUrl("9876543210", "Bill ₹100\nTotal a+b & c?"),
        )
        assertEquals(
            "https://wa.me/?text=Hi",
            ShareLinks.whatsappUrl(null, "Hi"),
        )
    }
    @Test fun smsUriCarriesNumberAndEncodedBody() {
        assertEquals(
            "smsto:+919876543210?body=Hello%20Meena",
            ShareLinks.smsUri("9876543210", "Hello Meena"),
        )
        assertEquals("smsto:?body=Hi", ShareLinks.smsUri("", "Hi"))
    }
    @Test fun reminderWordingMatchesDesktop() {
        assertEquals(
            "Hello Meena, this is Dzy Pharmacy. Your outstanding balance is ₹250.50. Please visit the store or contact us to pay. Thank you.",
            ShareLinks.reminderText("Dzy Pharmacy", "Meena", 25_050),
        )
    }
}
