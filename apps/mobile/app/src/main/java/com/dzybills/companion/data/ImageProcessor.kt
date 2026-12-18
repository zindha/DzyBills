package com.dzybills.companion.data

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.net.Uri
import androidx.exifinterface.media.ExifInterface
import com.dzybills.companion.core.OcrBlock
import com.dzybills.companion.core.normalizeOcr
import com.google.android.gms.tasks.Task
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.io.IOException
import java.util.UUID
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlin.coroutines.suspendCoroutine

/** Sequential image processing keeps memory bounded on small pharmacy phones. */
class ImageProcessor(private val context: Context, private val pagesDir: File) {
    suspend fun import(uri: Uri): BillPage = withContext(Dispatchers.IO) {
        val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, options) }
        require(options.outWidth > 0 && options.outHeight > 0) { "This file is not a readable image." }
        var sample = 1
        while (maxOf(options.outWidth / sample, options.outHeight / sample) > 2400) sample *= 2
        val bitmapOptions = BitmapFactory.Options().apply { inSampleSize = sample; inPreferredConfig = Bitmap.Config.RGB_565 }
        var bitmap = context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bitmapOptions) }
            ?: throw IOException("Could not open this photo. Choose it again.")
        val id = UUID.randomUUID().toString()
        val output = File(pagesDir, "$id.jpg")
        try {
            val orientation = context.contentResolver.openInputStream(uri)?.use {
                ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
            } ?: ExifInterface.ORIENTATION_NORMAL
            val matrix = Matrix().apply {
                when (orientation) {
                    ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> setScale(-1f, 1f)
                    ExifInterface.ORIENTATION_ROTATE_180 -> setRotate(180f)
                    ExifInterface.ORIENTATION_FLIP_VERTICAL -> setScale(1f, -1f)
                    ExifInterface.ORIENTATION_TRANSPOSE -> { setRotate(90f); postScale(-1f, 1f) }
                    ExifInterface.ORIENTATION_ROTATE_90 -> setRotate(90f)
                    ExifInterface.ORIENTATION_TRANSVERSE -> { setRotate(-90f); postScale(-1f, 1f) }
                    ExifInterface.ORIENTATION_ROTATE_270 -> setRotate(-90f)
                }
            }
            if (!matrix.isIdentity) {
                val rotated = Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
                if (rotated !== bitmap) { bitmap.recycle(); bitmap = rotated }
            }
            val scale = 1600f / maxOf(bitmap.width, bitmap.height)
            if (scale < 1f) {
                val small = Bitmap.createScaledBitmap(bitmap, (bitmap.width * scale).toInt().coerceAtLeast(1), (bitmap.height * scale).toInt().coerceAtLeast(1), true)
                if (small !== bitmap) { bitmap.recycle(); bitmap = small }
            }
            for (quality in listOf(82, 72, 62, 50)) {
                output.outputStream().use { check(bitmap.compress(Bitmap.CompressFormat.JPEG, quality, it)) }
                if (output.length() <= 750L * 1024) break
            }
            require(output.length() in 1..750L * 1024) { "Image is too large. Recapture a smaller, well-lit bill page." }
            BillPage(id, output)
        } catch (error: Exception) {
            output.delete()
            throw error
        } finally { bitmap.recycle() }
    }

    /** OCR a one-off pack photo for batch reading; the temp page is deleted. */
    suspend fun recognizeUri(uri: Uri): String = withContext(Dispatchers.IO) {
        val page = import(uri)
        try { recognize(page).ocrText } finally { page.file.delete() }
    }

    suspend fun recognize(page: BillPage): BillPage = withContext(Dispatchers.IO) {
        val recognizer = TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
        try {
            val image = InputImage.fromFilePath(context, Uri.fromFile(page.file))
            val result = recognizer.process(image).awaitResult()
            page.copy(ocrText = normalizeOcr(result.text), blocks = result.textBlocks.mapNotNull { block ->
                block.boundingBox?.let { box -> OcrBlock(normalizeOcr(block.text), box.left, box.top, box.width(), box.height()) }
            }, ocrDone = true, ocrError = null)
        } finally { recognizer.close() }
    }
}

// Task completion owns InputImage lifetime; do not recycle it early on coroutine cancellation.
suspend fun <T> Task<T>.awaitResult(): T = suspendCoroutine { continuation ->
    addOnSuccessListener { continuation.resume(it) }
    addOnFailureListener { continuation.resumeWithException(it) }
    addOnCanceledListener { continuation.resumeWithException(IOException("Recognition was cancelled. Please retry.")) }
}
