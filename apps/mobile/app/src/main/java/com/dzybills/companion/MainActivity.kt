package com.dzybills.companion

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import com.dzybills.companion.data.awaitResult
import com.dzybills.companion.ui.CompanionApp
import com.dzybills.companion.ui.CompanionTheme
import com.google.mlkit.vision.barcode.BarcodeScannerOptions
import com.google.mlkit.vision.barcode.BarcodeScanning
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import com.google.mlkit.vision.common.InputImage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class MainActivity : ComponentActivity() {
    private val model: CompanionViewModel by viewModels()
    private var scanMode = "sale"
    private var packPurpose = "stock"
    private var scannerOpen = false
    private val packPhoto = registerForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        uri?.let { model.readPackPhoto(it, packPurpose) }
    }
    private val camera = registerForActivityResult(ActivityResultContracts.TakePicture()) { model.cameraReturned(it) }
    private val photos = registerForActivityResult(ActivityResultContracts.GetContent()) { uri -> uri?.let { model.addPage(it) } }
    private val barcodePhoto = registerForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) lifecycleScope.launch {
            model.beginBarcodePhoto()
            val mode = scanMode
            val options = BarcodeScannerOptions.Builder().apply {
                if (mode == "pair") setBarcodeFormats(Barcode.FORMAT_QR_CODE)
            }.build()
            val scanner = BarcodeScanning.getClient(options)
            try {
                val image = withContext(Dispatchers.IO) { InputImage.fromFilePath(this@MainActivity, uri) }
                val results = scanner.process(image).awaitResult()
                val codes = results.mapNotNull { it.rawValue }.distinct()
                if (codes.size != 1) model.barcodePhotoError(codes.isEmpty())
                else { model.finishBarcodePhoto(); barcodeReceived(codes.single(), mode) }
            } catch (_: Exception) { model.scannerError() }
            finally { scanner.close() }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        scanMode = savedInstanceState?.getString("photo_scan_mode") ?: "sale"
        packPurpose = savedInstanceState?.getString("pack_purpose") ?: "stock"
        setContent {
            CompanionTheme {
                CompanionApp(model, onScan = ::scan, onBarcodePhoto = { mode ->
                    scanMode = mode
                    try { barcodePhoto.launch("image/*") } catch (_: Exception) { model.scannerError() }
                }, onPackPhoto = { purpose ->
                    packPurpose = purpose
                    try { packPhoto.launch("image/*") } catch (_: Exception) { model.scannerError() }
                }, onCamera = {
                    try { camera.launch(model.createCapture()) } catch (_: Exception) { model.captureFailed() }
                }, onPhoto = {
                    try { photos.launch("image/*") } catch (_: Exception) { model.captureFailed() }
                })
            }
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putString("photo_scan_mode", scanMode)
        outState.putString("pack_purpose", packPurpose)
        super.onSaveInstanceState(outState)
    }

    private fun scan(mode: String) {
        if (scannerOpen || model.state.busy != null) return
        val options = GmsBarcodeScannerOptions.Builder().apply {
            if (mode == "pair") setBarcodeFormats(Barcode.FORMAT_QR_CODE)
            enableAutoZoom()
        }.build()
        scannerOpen = true
        try {
            GmsBarcodeScanning.getClient(this, options).startScan()
                .addOnSuccessListener { barcode ->
                    scannerOpen = false
                    val raw = barcode.rawValue
                    if (raw.isNullOrBlank()) model.scannerError() else barcodeReceived(raw, mode)
                }
                .addOnCanceledListener { scannerOpen = false; model.scannerCancelled() }
                .addOnFailureListener { scannerOpen = false; model.scannerError() }
        } catch (_: Exception) { scannerOpen = false; model.scannerError() }
    }

    private fun barcodeReceived(raw: String, mode: String) {
        if (mode == "pair") model.reviewPairing(raw)
        else model.acceptBarcode(raw, mode) {
            if (mode == "sale" && model.state.continuous) lifecycleScope.launch {
                delay(600)
                if (lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED) && model.state.screen == Screen.SALE && model.state.continuous) scan(mode)
            }
        }
    }
}
