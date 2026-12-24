package com.dzybills.companion.core

import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.Base64
import javax.net.ssl.X509TrustManager

/** The locally scanned desktop public key is the sole trust anchor for this connection. */
internal class DesktopTrust(pin: String) : X509TrustManager {
    init { require(Pairing.validPin(pin)) { "Scan a new desktop pairing code." } }
    private val expected = Base64.getUrlDecoder().decode(pin)

    override fun checkServerTrusted(chain: Array<out X509Certificate>, authType: String) {
        val leaf = chain.singleOrNull() ?: throw CertificateException("Expected one desktop certificate")
        leaf.checkValidity()
        val actual = MessageDigest.getInstance("SHA-256").digest(leaf.publicKey.encoded)
        if (!MessageDigest.isEqual(expected, actual)) throw CertificateException("Desktop key does not match the pairing code")
    }

    override fun checkClientTrusted(chain: Array<out X509Certificate>, authType: String): Unit =
        throw CertificateException("Client certificates are unsupported")

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}
