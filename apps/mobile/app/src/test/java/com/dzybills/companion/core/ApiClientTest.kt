package com.dzybills.companion.core

import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.tls.HandshakeCertificates
import okhttp3.tls.HeldCertificate
import java.security.MessageDigest
import java.util.Base64
import javax.net.ssl.SSLException
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test

class ApiClientTest {
    private lateinit var server: MockWebServer
    private lateinit var api: ApiClient
    private lateinit var pin: String
    @Before fun start() {
        server = MockWebServer()
        val identity = HeldCertificate.Builder().addSubjectAlternativeName("127.0.0.1").build()
        pin = Base64.getUrlEncoder().withoutPadding().encodeToString(
            MessageDigest.getInstance("SHA-256").digest(identity.certificate.publicKey.encoded))
        val certificates = HandshakeCertificates.Builder().heldCertificate(identity).build()
        server.useHttps(certificates.sslSocketFactory(), false)
        server.start(java.net.InetAddress.getByName("127.0.0.1"), 0)
        api = ApiClient("https://127.0.0.1:${server.port}", pin, "device-secret")
    }
    @After fun stop() { server.shutdown() }

    @Test fun wrongKeyCannotReceivePairingSecret() {
        server.enqueue(MockResponse().setBody("{}"))
        val wrong = ApiClient("https://127.0.0.1:${server.port}", "A".repeat(43))
        assertThrows(SSLException::class.java) { wrong.pair("once", "id", "Phone") }
        assertEquals(0, server.requestCount)
    }

    @Test fun correctPinStillRequiresMatchingAddress() {
        server.enqueue(MockResponse().setBody("{}"))
        val wrong = ApiClient("https://localhost:${server.port}", pin, "device-secret")
        assertThrows(SSLException::class.java) { wrong.health() }
        assertEquals(0, server.requestCount)
    }

    @Test fun pairingHasNoBearerAndReadsIdentity() {
        server.enqueue(MockResponse().setBody("""{"device_token":"new-token","tenant_name":"Dzy Pharmacy","branch_name":"Main","expires_at":"2027-01-01T00:00:00Z"}"""))
        val result = api.pair("once", "id", "Phone")
        val request = server.takeRequest()
        assertEquals("/v1/pair", request.path)
        assertEquals("POST", request.method)
        assertNull(request.getHeader("Authorization"))
        assertEquals("once", JSONObject(request.body.readUtf8()).getString("token"))
        assertEquals("new-token", result.deviceToken)
        assertEquals("Main", result.branchName)
    }
    @Test fun healthIncludesBearerAndParsesResponse() {
        server.enqueue(MockResponse().setBody("""{"status":"ok","version":"0.1"}"""))
        assertEquals("ok", api.health().status)
        val request = server.takeRequest()
        assertEquals("/v1/health", request.path)
        assertEquals("Bearer device-secret", request.getHeader("Authorization"))
    }
    @Test fun searchEncodesQueryAndReadsArray() {
        server.enqueue(MockResponse().setBody("""[{"id":"m1","name":"Dolo","pack":"10 tab","mrp_paise":2500,"composition":"Paracetamol","manufacturer":"Micro"}]"""))
        val found = api.search("Dolo + 650")
        assertEquals("m1", found.single().id)
        assertEquals("Dolo + 650", server.takeRequest().requestUrl!!.queryParameter("q"))
    }
    @Test fun scanReadsMedicineAndNeedsBatch() {
        server.enqueue(MockResponse().setBody("""{"found":true,"medicine":{"id":"m1","name":"Dolo","pack":"10","mrp_paise":2500,"composition":"Para","manufacturer":"Micro"},"needs_batch":true}"""))
        val result = api.scan("000123", "sale")
        assertTrue(result.found)
        assertTrue(result.needsBatch)
        assertEquals("Dolo", result.medicine!!.name)
        assertEquals("/v1/scan", server.takeRequest().path)
    }
    @Test fun saleAndStockUseExactRoutes() {
        server.enqueue(MockResponse().setBody("""{"ok":true,"line_name":"Dolo","qty":2,"message":"Added"}"""))
        assertTrue(api.sale("001", 2).ok)
        assertEquals("/v1/sales/scan", server.takeRequest().path)
        server.enqueue(MockResponse().setBody("""{"ok":true,"medicine_name":"Dolo","message":"Added stock"}"""))
        assertTrue(api.stock("001", StockInput(2, "B1", "2027-01-01", 2500, 1900)).ok)
        val request = server.takeRequest()
        assertEquals("/v1/stock/scan", request.path)
        assertEquals(1900, JSONObject(request.body.readUtf8()).getInt("cost_paise"))
    }

    @Test fun quoteSaleUsesDedicatedRouteAndParsesOfferLines() {
        server.enqueue(MockResponse().setBody("""{"lines":[{"medicine_id":"m1","medicine_name":"Dolo","units":2,"free_units":1,"offer_name":"Buy 2 get 1","discount_bp":0,"unit_price_paise":2500,"discount_paise":0,"total_paise":5000}],"taxable_paise":4464,"cgst_paise":267,"sgst_paise":269,"round_off_paise":0,"subtotal_paise":5000,"loyalty_discount_paise":0,"payable_paise":5000}"""))
        val quote = api.quoteSale(Requests.saleQuote("cash", listOf(SaleCartLine("m1", "Dolo", 2, 2500)), null, 0))
        assertEquals(1, quote.lines.single().freeUnits)
        assertEquals("Buy 2 get 1", quote.lines.single().offerName)
        assertEquals(5000, quote.payablePaise)
        val request = server.takeRequest()
        assertEquals("/v1/sales/quote", request.path)
        assertTrue(request.body.readUtf8().contains("\"units\":2"))
    }


    @Test fun quoteNullOfferStaysNullInsteadOfLiteralText() {
        server.enqueue(MockResponse().setBody("""{"lines":[{"medicine_id":"m1","medicine_name":"Dolo","units":1,"free_units":0,"offer_name":null,"discount_bp":0,"unit_price_paise":2500,"discount_paise":0,"total_paise":2500}],"taxable_paise":2232,"cgst_paise":134,"sgst_paise":134,"round_off_paise":0,"subtotal_paise":2500,"loyalty_discount_paise":0,"payable_paise":2500}"""))
        val quote = api.quoteSale(Requests.saleQuote("cash", listOf(SaleCartLine("m1", "Dolo", 1, 2500)), null, 0))
        assertNull(quote.lines.single().offerName)
        assertEquals(2500, quote.payablePaise)
    }

    @Test fun createSaleUsesClientKeyAndParsesReceipt() {
        server.enqueue(MockResponse().setBody("""{"ok":true,"client_sale_id":"phone-sale-0001","invoice_id":"i1","invoice_number":"B1/26-27/0001","payment_mode":"cash","total_paise":5000,"taxable_paise":4464,"cgst_paise":267,"sgst_paise":269,"round_off_paise":0,"loyalty_points_earned":0,"loyalty_points_redeemed":0,"loyalty_discount_paise":0,"receipt_text":"Dzy\nTOTAL 50.00","lines":[]}"""))
        val receipt = api.createSale(Requests.createSale("phone-sale-0001", "cash",
            listOf(SaleCartLine("m1", "Dolo", 2, 2500)), null, 0, "", "", "", "", "", "", "doc-1"))
        assertEquals("B1/26-27/0001", receipt.invoiceNumber)
        assertEquals(5000, receipt.totalPaise)
        val request = server.takeRequest()
        assertEquals("/v1/sales", request.path)
        val body = JSONObject(request.body.readUtf8())
        assertEquals("phone-sale-0001", body.getString("client_sale_id"))
        assertEquals("doc-1", body.getString("doctor_id"))
    }

    @Test fun returnLookupAndPostUseExactRoutesAndParseCreditNote() {
        server.enqueue(MockResponse().setBody("""{"invoice_number":"B1/26-27/0001","customer_name":"Asha","lines":[{"invoice_line_id":"line-1","medicine_name":"Dolo","batch_number":"B1","expiry":"2027-01-01","sold_units":2,"returned_units":0,"returnable_units":2,"unit_price_paise":2500,"line_total_paise":5000,"gst_rate_percent":12}]}"""))
        val lookup = api.lookupReturn("B1/26-27/0001")
        assertEquals("line-1", lookup.lines.single().invoiceLineId)
        assertEquals("B1/26-27/0001", server.takeRequest().requestUrl!!.queryParameter("invoice_number"))
        server.enqueue(MockResponse().setBody("""{"ok":true,"client_return_id":"return-client-0001","invoice_number":"B1/26-27/0001","credit_note_number":"B1/26-27/0001-R01","medicine_name":"Dolo","units":1,"taxable_paise":2232,"cgst_paise":134,"sgst_paise":134,"igst_paise":0,"round_off_paise":0,"total_paise":2500}"""))
        val receipt = api.createReturn(Requests.returnSale("return-client-0001", "B1/26-27/0001", "line-1", 1, "test"))
        assertEquals("B1/26-27/0001-R01", receipt.creditNoteNumber)
        val request = server.takeRequest()
        assertEquals("/v1/returns", request.path)
        assertEquals("line-1", JSONObject(request.body.readUtf8()).getString("invoice_line_id"))
    }

    @Test fun doctorSearchEncodesQueryAndReadsRegistration() {
        server.enqueue(MockResponse().setBody("""[{"id":"doc-1","name":"Priya","registration":"TN-MC-1234","specialty":"General"}]"""))
        val doctors = api.doctors("Pri ya")
        assertEquals("TN-MC-1234", doctors.single().registration)
        val request = server.takeRequest()
        assertEquals("/v1/doctors/search", request.requestUrl!!.encodedPath)
        assertEquals("Pri ya", request.requestUrl!!.queryParameter("q"))
    }

    @Test fun customerSearchEncodesQueryAndReadsPoints() {
        server.enqueue(MockResponse().setBody("""[{"id":"c1","name":"Meena","phone":"9876543210","outstanding_paise":1500,"points":4}]"""))
        val customers = api.customers("Mee na")
        assertEquals(4, customers.single().points)
        val request = server.takeRequest()
        assertEquals("/v1/customers/search", request.requestUrl!!.encodedPath)
        assertEquals("Mee na", request.requestUrl!!.queryParameter("q"))
    }

    @Test fun uploadReportsBytesAndReadsStatusWithoutClaimingDraftReady() {
        server.enqueue(MockResponse().setBody("""{"upload_id":"u1","status":"queued"}"""))
        var bytes = 0L
        var total = 0L
        val result = api.upload(Requests.bill(listOf(BillPayload("YWJj", "Invoice", emptyList())))) { sent, size -> bytes = sent; total = size }
        assertEquals("queued", result.status)
        assertTrue(bytes > 0)
        assertEquals(total, bytes)
        assertEquals("/v1/bills", server.takeRequest().path)
        server.enqueue(MockResponse().setBody("""{"upload_id":"u1","status":"ready","message":"Review desktop","draft_lines":[{"name":"Dolo"}]}"""))
        assertEquals("ready", api.billStatus("u1").status)
        assertEquals("/v1/bills/u1", server.takeRequest().path)
    }
    @Test fun branchSearchRegisterAndBatchScanUseExactRoutes() {
        server.enqueue(MockResponse().setBody("""[{"id":"m1","name":"Dolo","pack":"10 tab","mrp_paise":2500,"composition":"Para","manufacturer":"Micro"}]"""))
        assertEquals("m1", api.branchMedicines("Dolo").single().id)
        assertEquals("/v1/medicines/branch-search", server.takeRequest().requestUrl!!.encodedPath)

        server.enqueue(MockResponse().setBody("""{"ok":true,"medicine_id":"m1","barcode":"009999999999","already_registered":false,"medicine_name":"Dolo"}"""))
        val registered = api.registerBarcode("009999999999", "m1")
        assertFalse(registered.alreadyRegistered)
        assertEquals("Dolo", registered.medicineName)
        val registerRequest = server.takeRequest()
        assertEquals("/v1/barcodes/register", registerRequest.path)
        val registerBody = JSONObject(registerRequest.body.readUtf8())
        assertEquals("009999999999", registerBody.getString("barcode"))
        assertEquals("m1", registerBody.getString("medicine_id"))

        server.enqueue(MockResponse().setBody("""{"found":true,"candidates":[{"medicine":{"id":"m1","name":"Dolo","pack":"10 tab","mrp_paise":2500,"composition":"Para","manufacturer":"Micro"},"batch_number":"AB1234","expiry":"2027-02-28","units_on_hand":10,"mrp_paise":2500,"barcodes":["009999999999"]}]}"""))
        val candidates = api.scanBatch("AB1234")
        assertEquals(1, candidates.size)
        assertEquals("m1", candidates.single().medicine.id)
        assertEquals("2027-02-28", candidates.single().expiry)
        assertEquals(listOf("009999999999"), candidates.single().barcodes)
        assertEquals("/v1/scan/batch", server.takeRequest().path)
    }
    @Test fun batchesAndAuditUseExactRoutesAndParseVariance() {
        server.enqueue(MockResponse().setBody("""[{"batch_id":"b1","batch_number":"B17","expiry":"2027-04-30","units_on_hand":10,"mrp_paise":10550}]"""))
        val batches = api.medicineBatches("m1")
        assertEquals(1, batches.size)
        assertEquals("B17", batches.single().batchNumber)
        assertEquals(10, batches.single().unitsOnHand)
        val batchesRequest = server.takeRequest()
        assertEquals("/v1/medicines/m1/batches", batchesRequest.path)

        server.enqueue(MockResponse().setBody("""{"ok":true,"audit_id":"a1","audit_date":"2026-12-13","line_count":1,"total_variance":-3}"""))
        val receipt = api.submitAudit(listOf(AuditBasketLine("m1", "Dolo", "B17", "2027-04-30", 10, 7)))
        assertEquals(-3, receipt.totalVariance)
        assertEquals(1, receipt.lineCount)
        val auditRequest = server.takeRequest()
        assertEquals("/v1/stock/audit", auditRequest.path)
        val body = JSONObject(auditRequest.body.readUtf8())
        assertEquals(7, body.getJSONArray("lines").getJSONObject(0).getInt("counted_units"))
    }
    @Test fun mapsRealUnauthorizedResponse() {
        server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":"expired","message":"Expired"}"""))
        assertTrue(assertThrows(ApiFailure::class.java) { api.health() }.rePair)
    }
    @Test fun mapsRealImageTooLargeResponse() {
        server.enqueue(MockResponse().setResponseCode(413).setBody("""{"error":"too_large","message":"Payload limit"}"""))
        val failure = assertThrows(ApiFailure::class.java) {
            api.upload(Requests.bill(listOf(BillPayload("YWJj", "", emptyList()))))
        }
        assertEquals(413, failure.status)
        assertTrue(failure.message!!.contains("too large"))
    }
    @Test fun doesNotReplayMutationAfterServiceUnavailable() {
        server.enqueue(MockResponse().setResponseCode(503).setHeader("Retry-After", "0").setBody("""{"error":"busy","message":"Try later"}"""))
        server.enqueue(MockResponse().setBody("""{"ok":true,"line_name":"Dolo","qty":1,"message":"Added"}"""))
        assertEquals(503, assertThrows(ApiFailure::class.java) { api.sale("001", 1) }.status)
        assertEquals(1, server.requestCount)
    }
    @Test fun heldBillEndpointsUseHeldBillPathsAndRoundTripDrafts() {
        server.enqueue(MockResponse().setBody("""[{"id":"h1","label":"Meena","created_at":42,"draft":{"payment_mode_code":"cash","loyalty_points":0,"lines":[{"medicine_id":"m1","units":2,"discount_bp":0}],"tenders":[]}}]"""))
        val bills = api.heldBills()
        val listRequest = server.takeRequest()
        assertEquals("GET", listRequest.method)
        assertEquals("/v1/held-bills", listRequest.path)
        assertEquals("h1", bills.single().id)
        assertEquals(2, bills.single().cart.lines.single().qty)

        server.enqueue(MockResponse().setBody("""{"ok":true,"id":"h2"}"""))
        val id = api.holdBill("Counter · morning", HeldBillCart(lines = listOf(SaleCartLine("m1", "Dolo", 2, 2500))))
        val postRequest = server.takeRequest()
        assertEquals("POST", postRequest.method)
        assertEquals("/v1/held-bills", postRequest.path)
        val body = JSONObject(postRequest.body.readUtf8())
        assertEquals("Counter · morning", body.getString("label"))
        assertEquals("m1", body.getJSONObject("draft").getJSONArray("lines").getJSONObject(0).getString("medicine_id"))
        assertEquals("h2", id)

        server.enqueue(MockResponse().setBody("""{"ok":true,"deleted":true}"""))
        assertTrue(api.deleteHeldBill("h2"))
        val deleteRequest = server.takeRequest()
        assertEquals("DELETE", deleteRequest.method)
        assertEquals("/v1/held-bills/h2", deleteRequest.path)
    }
}
