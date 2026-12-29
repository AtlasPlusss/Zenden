package com.zenden.receiver

import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.IOException

internal object SyntheticProtocol {
    const val PORT = 7800
    const val WIDTH = 448
    const val HEIGHT = 256
    const val FRAMES = 24
    const val FRAME_MICROS = 125_000L
    const val MAX_UNIT = 256 * 1024
    private const val MAGIC = 0x5a445331 // ZDS1

    fun readUnit(input: DataInputStream, expectedSequence: Int, buffer: ByteArray): Int {
        val magic = input.readInt()
        val sequence = input.readInt()
        val size = input.readInt()
        if (magic != MAGIC || sequence != expectedSequence || size !in 1..buffer.size) {
            throw IOException("Invalid diagnostic frame header")
        }
        input.readFully(buffer, 0, size)
        return size
    }

    data class FirstFrame(val sps: ByteArray, val pps: ByteArray, val pixels: ByteArray)

    fun splitFirstFrame(bytes: ByteArray, size: Int): FirstFrame {
        var sps: ByteArray? = null
        var pps: ByteArray? = null
        val accessUnit = ByteArrayOutputStream(size)
        var start = findStartCode(bytes, size, 0)
        while (start < size) {
            val codeLength = if (bytes[start + 2] == 1.toByte()) 3 else 4
            val nal = start + codeLength
            if (nal >= size) throw IOException("Empty AVC NAL unit")
            val end = findStartCode(bytes, size, nal + 1)
            when (bytes[nal].toInt() and 31) {
                7 -> sps = parameterSet(bytes, nal, end)
                8 -> pps = parameterSet(bytes, nal, end)
                else -> accessUnit.write(bytes, start, end - start)
            }
            start = end
        }
        if (sps == null || pps == null || accessUnit.size() == 0) {
            throw IOException("First frame is missing AVC configuration or picture data")
        }
        return FirstFrame(sps, pps, accessUnit.toByteArray())
    }

    private fun parameterSet(bytes: ByteArray, start: Int, end: Int): ByteArray =
        ByteArrayOutputStream(end - start + 4).apply {
            write(byteArrayOf(0, 0, 0, 1))
            write(bytes, start, end - start)
        }.toByteArray()

    private fun findStartCode(bytes: ByteArray, size: Int, from: Int): Int {
        for (i in from until size - 2) {
            if (bytes[i] == 0.toByte() && bytes[i + 1] == 0.toByte()) {
                if (bytes[i + 2] == 1.toByte()) return i
                if (i + 3 < size && bytes[i + 2] == 0.toByte() && bytes[i + 3] == 1.toByte()) return i
            }
        }
        return size
    }
}
