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
