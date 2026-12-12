package com.zenden.receiver

import android.media.MediaCodec
import android.media.MediaFormat
import android.util.Log
import android.view.Surface
import java.io.BufferedInputStream
import java.io.Closeable
import java.io.DataInputStream
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer

internal class ReceiverSession(
    private val surface: Surface,
    private val onStatus: (String) -> Unit,
    private val onFinished: () -> Unit,
) : Closeable {
    private val gate = Any()
    private var listener: ServerSocket? = null
    private var connection: Socket? = null
    @Volatile private var stopped = false

    fun start() {
        Thread({ run() }, "zenden-avc-receiver").start()
    }

    override fun close() {
        synchronized(gate) {
            stopped = true
            runCatching { connection?.close() }
            runCatching { listener?.close() }
        }
    }

    private fun run() {
        try {
            ServerSocket().use { server ->
                synchronized(gate) {
                    if (stopped) return
                    listener = server
                    server.reuseAddress = true
                    server.bind(InetSocketAddress(InetAddress.getByName("127.0.0.1"), SyntheticProtocol.PORT), 1)
                }
                report("En espera en el puerto ${SyntheticProtocol.PORT}")
                while (!stopped) {
                    server.accept().use { socket ->
                        synchronized(gate) {
                            if (stopped) return
                            connection = socket
                        }
                        try {
                            val rendered = decode(socket)
                            report("Reproducción completa: $rendered fotogramas. En espera.")
                        } catch (_: IOException) {
                            if (!stopped) report("El emisor se desconectó o la secuencia no es válida. En espera.")
                        } catch (error: RuntimeException) {
                            if (!stopped) {
                                Log.w(TAG, "Decoder session failed", error)
                                report("Error del decodificador. En espera.")
                            }
                        } finally {
                            synchronized(gate) { connection = null }
                        }
                    }
                }
            }
        } catch (_: IOException) {
            if (!stopped) report("No se pudo abrir el receptor local.")
        } finally {
            close()
            onFinished()
        }
    }

    private fun decode(socket: Socket): Int {
        socket.soTimeout = 4_000
        val input = DataInputStream(BufferedInputStream(socket.getInputStream()))
        val buffer = ByteArray(SyntheticProtocol.MAX_UNIT)
        val firstSize = SyntheticProtocol.readUnit(input, 0, buffer)
        val first = SyntheticProtocol.splitFirstFrame(buffer, firstSize)
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, SyntheticProtocol.WIDTH, SyntheticProtocol.HEIGHT)
        format.setByteBuffer("csd-0", ByteBuffer.wrap(first.sps))
        format.setByteBuffer("csd-1", ByteBuffer.wrap(first.pps))

        val decoder = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        var rendered = 0
        val info = MediaCodec.BufferInfo()
        try {
            decoder.configure(format, surface, null, 0)
            decoder.start()
            fun drain(waitMicros: Long): Boolean {
                var wait = waitMicros
                while (!stopped) {
                    val index = decoder.dequeueOutputBuffer(info, wait)
                    if (index == MediaCodec.INFO_TRY_AGAIN_LATER) return false
                    if (index >= 0) {
                        val eos = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0
                        val show = info.size > 0
                        decoder.releaseOutputBuffer(index, show)
                        if (show) {
                            rendered++
                            report("Reproduciendo: $rendered / ${SyntheticProtocol.FRAMES}")
                        }
                        if (eos) return true
                    }
                    wait = 0
                }
                throw IOException("Receiver stopped")
            }

            fun queue(bytes: ByteArray, size: Int, sequence: Int, flags: Int = 0) {
                val deadline = System.nanoTime() + 2_000_000_000L
                while (!stopped && System.nanoTime() < deadline) {
                    val index = decoder.dequeueInputBuffer(10_000)
                    if (index >= 0) {
                        val target = decoder.getInputBuffer(index) ?: throw IOException("No decoder input buffer")
                        target.clear()
                        if (size > target.remaining()) throw IOException("AVC frame exceeds decoder input capacity")
                        target.put(bytes, 0, size)
                        decoder.queueInputBuffer(index, 0, size, sequence * SyntheticProtocol.FRAME_MICROS, flags)
                        return
                    }
                    drain(0)
                }
                throw IOException("Decoder input timed out")
            }

            queue(first.pixels, first.pixels.size, 0)
            drain(10_000)
            for (sequence in 1 until SyntheticProtocol.FRAMES) {
                val size = SyntheticProtocol.readUnit(input, sequence, buffer)
                queue(buffer, size, sequence)
                drain(10_000)
            }
            if (input.read() != -1) throw IOException("Trailing data after the final diagnostic frame")
            queue(buffer, 0, SyntheticProtocol.FRAMES, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
            val deadline = System.nanoTime() + 2_000_000_000L
            while (!drain(20_000)) {
                if (System.nanoTime() >= deadline) throw IOException("Decoder drain timed out")
            }
            if (rendered != SyntheticProtocol.FRAMES) throw IOException("Decoded frame count mismatch")
            return rendered
        } finally {
            decoder.release()
        }
    }

    private fun report(message: String) {
        Log.i(TAG, message)
        onStatus(message)
    }

    companion object {
        private const val TAG = "ZendenReceiver"
    }
}
