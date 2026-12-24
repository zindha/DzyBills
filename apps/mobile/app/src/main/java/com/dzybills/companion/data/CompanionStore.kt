package com.dzybills.companion.data

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import android.util.Base64
import com.dzybills.companion.core.OcrBlock
import com.dzybills.companion.core.Pairing
import com.dzybills.companion.core.UploadReceipt
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

data class Session(
    val baseUrl: String,
    val pin: String,
    val deviceToken: String,
    val tenantName: String,
    val branchName: String,
    val expiresAt: String? = null,
)

data class BillPage(
    val id: String,
    val file: File,
    val ocrText: String = "",
    val blocks: List<OcrBlock> = emptyList(),
    val ocrDone: Boolean = false,
    val ocrError: String? = null,
)

/** A sale or return waiting for the paired desktop. Payloads are private app data. */
data class PendingWrite(
    val id: String,
    val kind: String,
    val payload: String,
    val label: String,
    val createdAt: Long,
)

/** Only credentials go through Keystore. Images and OCR stay in private app files. */
class CompanionStore(context: Context) {
    private val prefs = context.getSharedPreferences("companion", Context.MODE_PRIVATE)
    private val root = context.filesDir
    val pagesDir = File(root, "pages").apply { mkdirs() }
    val capturesDir = File(root, "captures").apply { mkdirs() }
    private val draft = AtomicFile(File(root, "bill-draft.json"))
    private val pending = AtomicFile(File(root, "pending-writes.json"))

    val deviceId: String = prefs.getString("device_id", null) ?: UUID.randomUUID().toString().also {
        prefs.edit().putString("device_id", it).commit()
    }
    var deviceName: String
        get() = prefs.getString("device_name", "${Build.MANUFACTURER} ${Build.MODEL}") ?: "Pharmacy phone"
        set(value) { prefs.edit().putString("device_name", value.trim().take(80)).apply() }
    var lastPrinterAddress: String?
        get() = prefs.getString("printer_address", null)
        set(value) {
            val editor = prefs.edit()
            if (value == null) editor.remove("printer_address") else editor.putString("printer_address", value)
            editor.apply()
        }
    val saleAttemptId: String? get() = prefs.getString("sale_attempt_id", null)
    /** JSON of the last posted cart, kept for "repeat last bill". */
    var lastBill: String?
        get() = prefs.getString("last_bill", null)
        set(value) {
            val editor = prefs.edit()
            if (value.isNullOrBlank()) editor.remove("last_bill") else editor.putString("last_bill", value)
            check(editor.commit()) { "Could not save the last bill on this phone." }
        }
    fun saveSaleAttemptId(value: String) {
        check(prefs.edit().putString("sale_attempt_id", value).commit()) { "Could not save the sale attempt on this phone." }
    }
    fun clearSaleAttemptId() { prefs.edit().remove("sale_attempt_id").apply() }
    val billAttemptId: String? get() = prefs.getString("bill_attempt_id", null)
    fun saveBillAttemptId(value: String) {
        check(prefs.edit().putString("bill_attempt_id", value).commit()) { "Could not save the upload attempt on this phone." }
    }
    fun clearBillAttemptId() { prefs.edit().remove("bill_attempt_id").apply() }
    val lastBaseUrl: String get() = prefs.getString("base_url", "") ?: ""
    val lastTenantName: String get() = prefs.getString("tenant", "") ?: ""
    val lastBranchName: String get() = prefs.getString("branch", "") ?: ""

    fun readSession(): Session? {
        val encrypted = prefs.getString("token", null) ?: return null
        val saved = Pairing.manual(lastBaseUrl, decrypt(encrypted))
        return Session(
            saved.baseUrl, saved.pin, saved.token, prefs.getString("tenant", "") ?: "",
            prefs.getString("branch", "") ?: "", prefs.getString("expires_at", null),
        )
    }

    fun saveSession(session: Session) {
        val encrypted = encrypt("${session.deviceToken}.${session.pin}")
        check(prefs.edit().putString("base_url", session.baseUrl).putString("token", encrypted)
            .putString("tenant", session.tenantName).putString("branch", session.branchName)
            .putString("expires_at", session.expiresAt).commit()) { "Could not save pairing on this phone." }
    }

    fun forgetCredential() { prefs.edit().remove("token").remove("expires_at").commit() }

    @Synchronized
    fun readPendingWrites(): List<PendingWrite> {
        if (!pending.baseFile.exists()) return emptyList()
        val array = JSONArray(pending.openRead().bufferedReader().use { it.readText() })
        return (0 until array.length()).mapNotNull { index ->
            val item = array.getJSONObject(index)
            val id = item.optString("id")
            val kind = item.optString("kind")
            val payload = item.optString("payload")
            if (id.isBlank() || kind !in setOf("sale", "return") || payload.isBlank()) null
            else PendingWrite(id, kind, payload, item.optString("label"), item.optLong("created_at"))
        }.take(50)
    }

    @Synchronized
    fun clearPendingWrites() {
        if (pending.baseFile.exists()) pending.delete()
    }

    @Synchronized
    fun addPendingWrite(write: PendingWrite) {
        require(write.kind in setOf("sale", "return"))
        require(write.payload.toByteArray(Charsets.UTF_8).size <= 256 * 1024) { "The offline request is too large." }
        val existing = readPendingWrites()
        if (existing.any { it.id == write.id }) return
        require(existing.size < 50) { "Offline queue is full. Sync or resolve pending sales before adding another." }
        val next = existing + write
        val array = JSONArray(next.map { item ->
            JSONObject().put("id", item.id).put("kind", item.kind).put("payload", item.payload)
                .put("label", item.label).put("created_at", item.createdAt)
        })
        val output = pending.startWrite()
        try {
            output.write(array.toString().toByteArray(Charsets.UTF_8))
            pending.finishWrite(output)
        } catch (error: Exception) {
            pending.failWrite(output)
            throw error
        }
    }

    @Synchronized
    fun removePendingWrite(id: String) {
        val array = JSONArray(readPendingWrites().filterNot { it.id == id }.map { item ->
            JSONObject().put("id", item.id).put("kind", item.kind).put("payload", item.payload)
                .put("label", item.label).put("created_at", item.createdAt)
        })
        val output = pending.startWrite()
        try {
            output.write(array.toString().toByteArray(Charsets.UTF_8))
            pending.finishWrite(output)
        } catch (error: Exception) {
            pending.failWrite(output)
            throw error
        }
    }

    fun readPages(): List<BillPage> {
        if (!draft.baseFile.exists()) return emptyList()
        val array = JSONArray(draft.openRead().bufferedReader().use { it.readText() })
        return (0 until array.length()).mapNotNull { index ->
            val item = array.getJSONObject(index)
            val fileName = item.getString("file")
            require(fileName == File(fileName).name) { "Invalid saved bill page." }
            val file = File(pagesDir, fileName)
            if (!file.isFile) null else BillPage(
                item.getString("id"), file, item.optString("ocr_text"),
                OcrBlock.fromJson(item.optJSONArray("blocks") ?: JSONArray()),
                item.optBoolean("ocr_done"), item.optString("ocr_error").ifBlank { null },
            )
        }.take(5)
    }

    @Synchronized
    fun savePages(pages: List<BillPage>) {
        val array = JSONArray()
        pages.forEach { page ->
            array.put(JSONObject().put("id", page.id).put("file", page.file.name)
                .put("ocr_text", page.ocrText).put("ocr_done", page.ocrDone)
                .put("ocr_error", page.ocrError).put("blocks", JSONArray(page.blocks.map { it.json() })))
        }
        val output = draft.startWrite()
        try {
            output.write(array.toString().toByteArray(Charsets.UTF_8))
            draft.finishWrite(output)
        } catch (error: Exception) {
            draft.failWrite(output)
            throw error
        }
    }

    fun clearPages(pages: List<BillPage>) {
        savePages(emptyList())
        pages.forEach { it.file.delete() }
        prefs.edit().remove("accepted_bill").commit()
    }

    fun clearAllBillData() {
        savePages(emptyList())
        // These are dedicated private app directories, never picker/source-photo directories.
        listOf(pagesDir, capturesDir).forEach { dir -> dir.listFiles()?.filter { it.isFile }?.forEach { it.delete() } }
        prefs.edit().remove("accepted_bill").remove("sale_attempt_id").remove("bill_attempt_id")
            .remove("last_bill").commit()
    }

    fun markBillAccepted(receipt: UploadReceipt, pages: List<BillPage>) {
        val marker = JSONObject().put("upload_id", receipt.uploadId).put("pages", JSONArray(pages.map { it.id }))
        check(prefs.edit().putString("accepted_bill", marker.toString()).commit()) { "Could not save accepted bill marker." }
    }

    fun acceptedBillId(pages: List<BillPage>): String? {
        val raw = prefs.getString("accepted_bill", null) ?: return null
        val marker = JSONObject(raw)
        val ids = marker.getJSONArray("pages")
        val matches = (0 until ids.length()).any { index -> pages.any { it.id == ids.getString(index) } }
        return if (matches) marker.getString("upload_id") else null
    }

    fun readUploads(): List<UploadReceipt> {
        val items = JSONArray(prefs.getString("uploads", "[]"))
        return (0 until items.length()).map { UploadReceipt.parse(items.getJSONObject(it)) }
    }

    fun saveUploads(items: List<UploadReceipt>) {
        check(prefs.edit().putString("uploads", JSONArray(items.take(15).map { it.json() }).toString()).commit()) {
            "Could not save upload receipt. Note the upload ID shown on screen."
        }
    }

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        return (store.getKey("dzybills_device", null) as? SecretKey) ?: KeyGenerator.getInstance(
            KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore",
        ).apply {
            init(KeyGenParameterSpec.Builder("dzybills_device", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setRandomizedEncryptionRequired(true).build())
        }.generateKey()
    }

    private fun encrypt(token: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        val encrypted = cipher.doFinal(token.toByteArray(Charsets.UTF_8))
        return Base64.encodeToString(cipher.iv, Base64.NO_WRAP) + ":" + Base64.encodeToString(encrypted, Base64.NO_WRAP)
    }

    private fun decrypt(value: String): String {
        val parts = value.split(':')
        require(parts.size == 2)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply {
            init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, Base64.decode(parts[0], Base64.NO_WRAP)))
        }
        return String(cipher.doFinal(Base64.decode(parts[1], Base64.NO_WRAP)), Charsets.UTF_8)
    }
}
