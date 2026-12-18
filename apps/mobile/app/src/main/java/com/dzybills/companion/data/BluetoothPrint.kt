package com.dzybills.companion.data

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.content.Context
import android.content.pm.PackageManager
import androidx.core.content.ContextCompat
import java.util.UUID

/** A bonded Bluetooth device the operator can print to. */
data class BondedPrinter(val name: String, val address: String)

/**
 * Sends ESC/POS bytes to a bonded thermal printer over the standard SPP
 * (serial port) profile. Pairing itself happens in Android Settings; this
 * app only lists already-bonded devices and writes to the chosen one.
 */
object BluetoothPrint {
    private val SPP_UUID: UUID = UUID.fromString("00001101-0000-1000-8000-00805F9B34FB")

    fun hasConnectPermission(context: Context): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.BLUETOOTH_CONNECT) ==
            PackageManager.PERMISSION_GRANTED

    @SuppressLint("MissingPermission")
    fun bondedPrinters(context: Context): List<BondedPrinter> {
        val adapter = BluetoothAdapter.getDefaultAdapter() ?: return emptyList()
        return try {
            adapter.bondedDevices
                ?.map { device -> BondedPrinter(device.name ?: "Bluetooth printer", device.address) }
                ?.sortedBy { it.name.lowercase() }
                ?: emptyList()
        } catch (_: SecurityException) {
            emptyList()
        }
    }

    @SuppressLint("MissingPermission")
    fun print(context: Context, address: String, bytes: ByteArray) {
        val adapter = BluetoothAdapter.getDefaultAdapter()
            ?: throw IllegalStateException("This phone has no Bluetooth adapter.")
        val device: BluetoothDevice = adapter.getRemoteDevice(address)
        val socket = device.createRfcommSocketToServiceRecord(SPP_UUID)
        try {
            socket.connect()
            socket.outputStream.use { stream ->
                stream.write(bytes)
                stream.flush()
            }
        } finally {
            runCatching { socket.close() }
        }
    }
}
