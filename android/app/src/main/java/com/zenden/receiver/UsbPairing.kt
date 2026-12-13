package com.zenden.receiver

import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import java.io.Closeable
import java.io.File
import java.io.IOException

internal class UsbPairing private constructor(private val path: File, private val capability: Byte) : Closeable {
    var key: ByteArray? = null
        private set

    fun offer() {
        val flags = OsConstants.O_WRONLY or OsConstants.O_NONBLOCK or OsConstants.O_CLOEXEC
        val pipe = try {
            Os.open(path.path, flags, 0)
        } catch (error: ErrnoException) {
            if (error.errno == OsConstants.ENXIO) return
            throw IOException("Could not open USB pairing pipe", error)
        }
        val fresh = key ?: AndroidUsbProtocol.newKey()
        val offer = fresh + byteArrayOf(AndroidUsbProtocol.HD_CAPABILITY, capability)
        try {
            if (Os.write(pipe, offer, 0, offer.size) == offer.size) {
                key = fresh
            }
        } catch (error: ErrnoException) {
            if (error.errno != OsConstants.EPIPE) throw IOException("Could not provide USB key", error)
        } finally {
            offer.fill(0)
            Os.close(pipe)
        }
    }

    fun consume() {
        key?.fill(0)
        key = null
    }

    override fun close() {
        consume()
        path.delete()
    }

    companion object {
        fun open(cache: File, capability: Byte = 1): UsbPairing {
            val path = File(cache, "zenden-usb-pairing")
            path.delete()
            try {
                Os.mkfifo(path.path, 0x180) // 0600
                return UsbPairing(path, capability)
            } catch (error: ErrnoException) {
                path.delete()
                throw IOException("Could not open USB pairing pipe", error)
            }
        }
    }
}
