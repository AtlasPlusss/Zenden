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
    const val LIGHT_WIDTH = 960
    const val LIGHT_HEIGHT = 540
    const val FULL_WIDTH = 1920
    const val FULL_HEIGHT = 1080
    const val HD_FRAME_MICROS = 1_000_000L / 15
    const val HD_MAX_UNIT = 512 * 1024
    /// Receive buffer; 1080p key frames from GPU hosts can exceed HD_MAX_UNIT.
    const val FULL_MAX_UNIT = 1024 * 1024
    private const val HELLO_SMOOTH = 0x5a444133 // ZDA3
    private const val HELLO_PHONE = 0x5a444134 // ZDA4
    private const val HELLO_PHONE_RESIZE = 0x5a444135 // ZDA5
    private const val HELLO_FAST = 0x5a444136 // ZDA6
    private const val HELLO_FAST_LIGHT = 0x5a444137 // ZDA7
    private const val HELLO_PHONE_CONTROL = 0x5a444138 // ZDA8
    private const val VIDEO = 0x5a445031 // ZDP1
    private const val FORMAT = 0x5a445231 // ZDR1
    private const val ACTIONS = 0x5a444731 // ZDG1
    private val random = SecureRandom()

    // Gesture mouse actions. The opening control record offers them; older hosts
    // read it as a no-op release of the idle second contact. Only a host that
    // answers with ZDG1 receives the action opcodes.
    val ACTIONS_OFFER = byteArrayOf(21, 0x5a, 0x44, 0x47, 0x31)
    const val CANCEL_CONTACTS = 22
    const val SECONDARY_CLICK = 25
    const val PRIMARY_DOWN = 26
    const val PRIMARY_MOVE = 27
    const val PRIMARY_UP = 28

    fun newKey(): ByteArray = ByteArray(16).also(random::nextBytes)

    enum class Mode(val suffix: String) {
        LEGACY(""), HD("-hd"), SMOOTH("-smooth"), FAST("-fast"), FAST_LIGHT("-fast-light"), PHONE("-phone"), PHONE_RESIZE("-phone-resize"), PHONE_CONTROL("-phone-control");

        val isFast: Boolean get() = this == FAST || this == FAST_LIGHT
        val isPhone: Boolean get() = this == PHONE || this == PHONE_RESIZE || this == PHONE_CONTROL
    }

    fun authenticate(input: DataInputStream, output: OutputStream, key: ByteArray, sendPhone: Boolean = false): Mode {
        val mode = when (input.readInt()) {
            HELLO -> Mode.LEGACY
            HELLO_HD -> Mode.HD
            HELLO_SMOOTH -> Mode.SMOOTH
            HELLO_FAST -> Mode.FAST
            HELLO_FAST_LIGHT -> Mode.FAST_LIGHT
            HELLO_PHONE -> Mode.PHONE
            HELLO_PHONE_RESIZE -> Mode.PHONE_RESIZE
            HELLO_PHONE_CONTROL -> Mode.PHONE_CONTROL
            else -> throw IOException("Invalid USB handshake")
        }
        if (mode.isPhone != sendPhone) throw IOException("USB stream direction unavailable")
        val suffix = mode.suffix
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
        return mode
    }

    fun writeHeader(output: java.io.DataOutputStream, sequence: Long, size: Int) {
        require(size in 0..HD_MAX_UNIT)
        output.writeInt(VIDEO)
        output.writeLong(sequence)
        output.writeInt(size)
    }

    fun writeFormat(output: java.io.DataOutputStream, sequence: Long, width: Int, height: Int) {
        output.writeInt(FORMAT)
        output.writeLong(sequence)
        output.writeInt(8)
        output.writeInt(width)
        output.writeInt(height)
        output.flush()
    }

    fun readUnit(
        input: DataInputStream, sequence: Long, buffer: ByteArray,
        gestures: (() -> Unit)? = null, actions: (() -> Unit)? = null,
    ): Int? {
        val first = input.read()
        if (first == -1) return null
        var magic = first
        repeat(3) { magic = (magic shl 8) or input.readUnsignedByte() }
        val receivedSequence = input.readLong()
        val size = input.readInt()
        if (magic == FORMAT && receivedSequence == sequence && size == 8) {
            val encodedWidth = input.readInt()
            val width = if (gestures == null) encodedWidth else encodedWidth and Int.MAX_VALUE
            val height = input.readInt()
            if ((width == HD_WIDTH && height == HD_HEIGHT) ||
                (width == LIGHT_WIDTH && height == LIGHT_HEIGHT) ||
                (width == FULL_WIDTH && height == FULL_HEIGHT)) {
                if (encodedWidth < 0) gestures?.invoke()
                return -height
            }
            throw IOException("Invalid USB video dimensions")
        }
        if (magic == ACTIONS && actions != null && receivedSequence == sequence && size == 0) {
            actions()
            return 0
        }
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
