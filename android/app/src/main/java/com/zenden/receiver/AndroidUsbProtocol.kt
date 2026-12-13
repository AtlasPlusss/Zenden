package com.zenden.receiver

import java.io.DataInputStream
import java.io.IOException
import java.io.OutputStream
import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

internal object AndroidUsbProtocol {
    const val PORT = 7801
    private const val HELLO = 0x5a444131 // ZDA1
    private const val HELLO_HD = 0x5a444132 // ZDA2
    const val HD_CAPABILITY: Byte = 2
    const val HD_WIDTH = 1280
    const val HD_HEIGHT = 720
    const val HD_FRAME_MICROS = 1_000_000L / 15
    const val HD_MAX_UNIT = 512 * 1024
    private const val VIDEO = 0x5a445031 // ZDP1
    private val random = SecureRandom()

    fun newKey(): ByteArray = ByteArray(16).also(random::nextBytes)

    fun authenticate(input: DataInputStream, output: OutputStream, key: ByteArray): Boolean {
        val suffix = when (input.readInt()) {
            HELLO -> ""
            HELLO_HD -> "-hd"
            else -> throw IOException("Invalid USB handshake")
        }
        val nonces = ByteArray(64)
        input.readFully(nonces, 0, 32)
        val receiverNonce = ByteArray(32).also(random::nextBytes)
        receiverNonce.copyInto(nonces, 32)
        output.write(receiverNonce)
        output.write(proof(key, "receiver$suffix", nonces))
        output.flush()
        val sender = ByteArray(32)
        input.readFully(sender)
        if (!MessageDigest.isEqual(sender, proof(key, "sender$suffix", nonces))) {
            throw IOException("USB pairing code did not match")
        }
        output.write(1)
        output.flush()
        return suffix.isNotEmpty()
    }

    fun readUnit(input: DataInputStream, sequence: Long, buffer: ByteArray): Int? {
        val first = input.read()
        if (first == -1) return null
        var magic = first
        repeat(3) { magic = (magic shl 8) or input.readUnsignedByte() }
        val receivedSequence = input.readLong()
        val size = input.readInt()
        if (magic != VIDEO || receivedSequence != sequence || size !in 0..buffer.size) {
            throw IOException("Invalid USB frame header")
        }
        input.readFully(buffer, 0, size)
        return size
    }

    private fun proof(key: ByteArray, role: String, nonces: ByteArray): ByteArray =
        Mac.getInstance("HmacSHA256").run {
            init(SecretKeySpec(key, "HmacSHA256"))
            update(role.toByteArray(Charsets.US_ASCII))
            doFinal(nonces)
        }
}
