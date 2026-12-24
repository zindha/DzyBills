package com.dzybills.companion.core

import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okio.BufferedSink
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.TimeUnit

/** Synchronous boundary: Android callers dispatch to IO. */
class ApiClient(baseUrl: String, pin: String, private val deviceToken: String? = null) {
    private val base = Pairing.validateBaseUrl(baseUrl).toHttpUrl()
    private val client = pinnedClient(pin)

    fun pair(token: String, deviceId: String, deviceName: String): PairedDevice {
        val json = JSONObject(call("POST", url("pair"), Requests.pair(token, deviceId, deviceName), authenticate = false))
        val credential = json.getString("device_token")
        require(credential.isNotBlank() && credential.none { it.isISOControl() }) { "Desktop returned an invalid device token. Pair again." }
        return PairedDevice(credential, json.getString("tenant_name"), json.getString("branch_name"),
            json.optString("expires_at").takeIf { it.isNotBlank() && it != "null" })
    }
    fun health(): Health {
        val json = JSONObject(call("GET", url("health")))
        return Health(json.getString("status"), json.getString("version"))
    }
    fun search(query: String): List<Medicine> {
        val json = JSONArray(call("GET", url("medicines", "search").newBuilder().addQueryParameter("q", query).build()))
        return (0 until json.length()).map { Medicine.parse(json.getJSONObject(it)) }
    }
    fun branchMedicines(query: String): List<Medicine> {
        val json = JSONArray(call("GET", url("medicines", "branch-search").newBuilder().addQueryParameter("q", query).build()))
        return (0 until json.length()).map { Medicine.parse(json.getJSONObject(it)) }
    }
    fun registerBarcode(barcode: String, medicineId: String): BarcodeRegistration =
        BarcodeRegistration.parse(JSONObject(call("POST", url("barcodes", "register"), Requests.registerBarcode(barcode, medicineId))))
    fun scanBatch(batchNumber: String): List<BatchCandidate> {
        val json = JSONObject(call("POST", url("scan", "batch"), Requests.scanBatch(batchNumber)))
        val candidates = json.optJSONArray("candidates") ?: JSONArray()
        return (0 until candidates.length()).map { BatchCandidate.parse(candidates.getJSONObject(it)) }
    }
    fun scan(barcode: String, mode: String): ScanLookup {
        val json = JSONObject(call("POST", url("scan"), Requests.scan(barcode, mode)))
        return ScanLookup(json.getBoolean("found"), json.optJSONObject("medicine")?.let { Medicine.parse(it) }, json.getBoolean("needs_batch"))
    }
    fun sale(barcode: String, qty: Int): SaleResult {
        val json = JSONObject(call("POST", url("sales", "scan"), Requests.sale(barcode, qty)))
        return SaleResult(json.getBoolean("ok"), json.optString("line_name"), json.optInt("qty", qty), json.optString("message"))
    }

    fun quoteSale(payload: JSONObject): SaleQuote =
        SaleQuote.parse(JSONObject(call("POST", url("sales", "quote"), payload)))

    fun createSale(payload: JSONObject): SaleReceipt =
        SaleReceipt.parse(JSONObject(call("POST", url("sales"), payload)))

    fun lookupReturn(invoiceNumber: String): ReturnLookup {
        require(invoiceNumber.isNotBlank() && invoiceNumber.length <= 100) { "Enter an invoice number." }
        val url = url("sales", "lookup").newBuilder().addQueryParameter("invoice_number", invoiceNumber).build()
        return ReturnLookup.parse(JSONObject(call("GET", url)))
    }

    fun createReturn(payload: JSONObject): ReturnReceipt =
        ReturnReceipt.parse(JSONObject(call("POST", url("returns"), payload)))

    fun doctors(query: String): List<SaleDoctor> {
        val url = url("doctors", "search").newBuilder().addQueryParameter("q", query).build()
        val json = JSONArray(call("GET", url))
        return (0 until json.length()).map { SaleDoctor.parse(json.getJSONObject(it)) }
    }

    fun customers(query: String): List<SaleCustomer> {
        val url = url("customers", "search").newBuilder().addQueryParameter("q", query).build()
        val json = JSONArray(call("GET", url))
        return (0 until json.length()).map { SaleCustomer.parse(json.getJSONObject(it)) }
    }

    fun medicineBatches(medicineId: String): List<AuditBatch> {
        require(medicineId.isNotBlank() && !medicineId.contains('/')) { "Choose a medicine first." }
        val json = JSONArray(call("GET", url("medicines", medicineId, "batches")))
        return (0 until json.length()).map { AuditBatch.parse(json.getJSONObject(it)) }
    }
    fun submitAudit(lines: List<AuditBasketLine>): AuditReceipt =
        AuditReceipt.parse(JSONObject(call("POST", url("stock", "audit"), Requests.audit(lines))))
    fun stock(barcode: String, input: StockInput): StockResult {
        val json = JSONObject(call("POST", url("stock", "scan"), Requests.stock(barcode, input)))
        return StockResult(json.getBoolean("ok"), json.optString("medicine_name"), json.optString("message"))
    }
    fun upload(payload: JSONObject, progress: (Long, Long) -> Unit = { _, _ -> }): UploadReceipt =
        UploadReceipt.parse(JSONObject(call("POST", url("bills"), payload, progress = progress)))

    fun billStatus(uploadId: String): UploadReceipt {
        require(uploadId.isNotBlank() && uploadId.length <= 256) { "Invalid upload ID." }
        return UploadReceipt.parse(JSONObject(call("GET", url("bills", uploadId))))
    }

    fun heldBills(): List<HeldBill> {
        val json = JSONArray(call("GET", url("held-bills")))
        return (0 until json.length()).map { HeldBills.parse(json.getJSONObject(it)) }
    }

    fun holdBill(label: String, cart: HeldBillCart): String {
        val json = JSONObject(call("POST", url("held-bills"), Requests.holdBill(label, cart)))
        require(json.optBoolean("ok")) { "Desktop did not confirm the held bill." }
        val id = json.optString("id")
        require(id.isNotBlank()) { "Desktop returned an invalid held bill." }
        return id
    }

    fun deleteHeldBill(id: String): Boolean {
        require(id.isNotBlank() && id.length <= 64 && !id.contains('/')) { "Invalid held bill." }
        return JSONObject(call("DELETE", url("held-bills", id))).optBoolean("deleted")
    }

    private fun url(vararg path: String): HttpUrl = base.newBuilder().addPathSegment("v1").apply { path.forEach { addPathSegment(it) } }.build()

    private fun call(method: String, url: HttpUrl, json: JSONObject? = null, authenticate: Boolean = true, progress: ((Long, Long) -> Unit)? = null): String {
        val body = json?.toString()?.toByteArray(Charsets.UTF_8)?.let { bytes ->
            require(bytes.size <= 6 * 1024 * 1024) { "Bill images are too large. Remove pages and retry." }
            JsonBody(bytes, progress)
        }
        val request = Request.Builder().url(url).header("Accept", "application/json").method(method, body).apply {
            if (authenticate) {
                require(!deviceToken.isNullOrBlank()) { "Pair this phone first." }
                header("Authorization", "Bearer $deviceToken")
            }
        }.build()
        client.newCall(request).execute().use { response ->
            val source = response.body?.source() ?: throw IOException("Empty desktop response")
            source.request(2L * 1024 * 1024 + 1)
            if (source.buffer.size > 2L * 1024 * 1024) throw IOException("Desktop response is too large")
            val text = source.readUtf8()
            if (!response.isSuccessful) throw ApiFailure.from(response.code, text)
            return text
        }
    }

    private class JsonBody(private val bytes: ByteArray, private val progress: ((Long, Long) -> Unit)?) : RequestBody() {
        override fun contentType() = JSON
        override fun contentLength() = bytes.size.toLong()
        // Prevent HTTP follow-up retries (including 503 Retry-After: 0), as well as connection retries.
        override fun isOneShot() = true
        override fun writeTo(sink: BufferedSink) {
            var offset = 0
            while (offset < bytes.size) {
                val size = minOf(16 * 1024, bytes.size - offset)
                sink.write(bytes, offset, size)
                offset += size
                progress?.invoke(offset.toLong(), bytes.size.toLong())
            }
        }
    }

    companion object {
        private val JSON = "application/json; charset=utf-8".toMediaType()
        private val CLIENT = OkHttpClient.Builder().connectTimeout(7, TimeUnit.SECONDS).readTimeout(45, TimeUnit.SECONDS)
            .writeTimeout(60, TimeUnit.SECONDS).callTimeout(90, TimeUnit.SECONDS)
            .followRedirects(false).followSslRedirects(false).retryOnConnectionFailure(false).build()

        private var cached: Pair<String, OkHttpClient>? = null

        @Synchronized private fun pinnedClient(pin: String): OkHttpClient {
            cached?.takeIf { it.first == pin }?.let { return it.second }
            val trust = DesktopTrust(pin)
            val context = javax.net.ssl.SSLContext.getInstance("TLS")
            context.init(null, arrayOf(trust), null)
            // OkHttp still verifies the URL hostname/IP against the certificate SAN.
            return CLIENT.newBuilder().sslSocketFactory(context.socketFactory, trust).build()
                .also { cached = pin to it }
        }
    }
}
