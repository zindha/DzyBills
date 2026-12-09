package com.dzybills.companion.core

import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test

class ApiClientTest {
    private lateinit var server: MockWebServer
    private lateinit var api: ApiClient
    @Before fun start() {
        server = MockWebServer()
        server.start()
        api = ApiClient(server.url("/").toString().trimEnd('/'), "device-secret")
    }
    @After fun stop() { server.shutdown() }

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
    @Test fun refusesRedirectSoBearerCannotFollowAnotherHost() {
        server.enqueue(MockResponse().setResponseCode(307).setHeader("Location", "http://127.0.0.1:1/v1/health"))
        val error = assertThrows(ApiFailure::class.java) { api.health() }
        assertEquals(307, error.status)
        assertEquals(1, server.requestCount)
    }
}
