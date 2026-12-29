package com.zenden.receiver

import android.media.MediaCodec
import android.media.MediaCodecList
import android.media.MediaFormat
import android.util.Log
import android.view.Surface
import java.io.BufferedInputStream
import java.io.Closeable
import java.io.DataInputStream
import java.io.File
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.nio.ByteBuffer

internal class ReceiverSession(
    private val surface: Surface,
    private val usbKey: ByteArray?,
    private val pairingCache: File?,
    private val wifi: WifiPairing?,
    private val onStatus: (String) -> Unit,
    private val onVideoSize: (Int, Int, Boolean) -> Unit,
    private val onVideoVisible: (Boolean) -> Unit,
    private val onGestures: (Boolean) -> Unit,
    private val onGestureActions: () -> Unit,
    private val onFinished: () -> Unit,
) : Closeable {
    private val gate = Any()
    @Volatile private var controls: java.util.concurrent.ArrayBlockingQueue<ByteArray>? = null

    /// Asks the host for 540, 720 or 1080 lines. Hosts without a GPU encoder ignore 1080.
    fun resolution(height: Int) {
        val opcode = when (height) {
            AndroidUsbProtocol.LIGHT_HEIGHT -> 1
            AndroidUsbProtocol.FULL_HEIGHT -> 4
            else -> 2
        }
        controls?.offer(byteArrayOf(opcode.toByte(), 0, 0, 0, 0))
    }

    fun tap(x: Float, y: Float) {
        if (x !in 0f..1f || y !in 0f..1f) return
        val packet = ByteBuffer.allocate(5).put(3.toByte())
            .putShort((x * 65535).toInt().toShort()).putShort((y * 65535).toInt().toShort())
        controls?.offer(packet.array())
    }

    fun contact(opcode: Int, x: Float = 0f, y: Float = 0f) {
        val queue = controls ?: return
        val packet = ByteBuffer.allocate(5).put(opcode.toByte())
            .putShort((x.coerceIn(0f, 1f) * 65535).toInt().toShort())
            .putShort((y.coerceIn(0f, 1f) * 65535).toInt().toShort()).array()
        if (!queue.offer(packet)) {
            queue.clear()
            queue.offer(byteArrayOf(22, 0, 0, 0, 0))
        }
    }

    private var listener: ServerSocket? = null
    private var connection: Socket? = null
    @Volatile private var stopped = false

    private val hdFastDecoder by lazy { findFastDecoder(AndroidUsbProtocol.HD_WIDTH, AndroidUsbProtocol.HD_HEIGHT) }
    private val lightFastDecoder by lazy { findFastDecoder(AndroidUsbProtocol.LIGHT_WIDTH, AndroidUsbProtocol.LIGHT_HEIGHT) }
    private val fullFastDecoder by lazy { findFastDecoder(AndroidUsbProtocol.FULL_WIDTH, AndroidUsbProtocol.FULL_HEIGHT) }

    /// Whether this device decodes 1080p at 60 FPS, so the 1080p option makes sense.
    val supportsFull: Boolean get() = fullFastDecoder != null

    private fun findFastDecoder(width: Int, height: Int): String? {
        val mime = MediaFormat.MIMETYPE_VIDEO_AVC
        return MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.firstOrNull { codec ->
            !codec.isEncoder && codec.supportedTypes.any { it.equals(mime, ignoreCase = true) } &&
                runCatching {
                    codec.getCapabilitiesForType(mime).videoCapabilities
                        ?.areSizeAndRateSupported(width, height, 60.0) == true
                }.getOrDefault(false)
        }?.name
    }

    fun start() {
        Thread({ run() }, "zenden-avc-receiver").start()
    }

    fun endVideo() {
        synchronized(gate) {
            runCatching { connection?.close() }
        }
    }

    override fun close() {
        synchronized(gate) {
            stopped = true
            runCatching { connection?.close() }
            runCatching { listener?.close() }
        }
    }

    private fun run() {
        val live = usbKey != null || pairingCache != null || wifi != null
        val port = if (live) AndroidUsbProtocol.PORT else SyntheticProtocol.PORT
        var pairing: UsbPairing? = null
        try {
            (wifi?.listener() ?: ServerSocket()).use { server ->
                synchronized(gate) {
                    if (stopped) return
                    listener = server
                    server.reuseAddress = true
                    if (wifi == null) server.bind(InetSocketAddress(InetAddress.getByName("127.0.0.1"), port), 1)
                }
                pairing = pairingCache?.let {
                    val hd = if (hdFastDecoder != null) 8 else 0
                    val light = if (lightFastDecoder != null) 16 else 0
                    UsbPairing.open(it, capability = (1 or 32 or 128 or hd or light).toByte())
                }
                wifi?.startDiscovery()
                if (pairing != null) server.soTimeout = 200
                report(if (wifi != null) "En espera por Wi-Fi. Envía la solicitud desde Zenden en el PC." else if (live) "En el PC, selecciona Android → Compartir pantalla → Extender escritorio para usar el móvil como segunda pantalla." else "En espera en el puerto $port")
                while (!stopped && wifi?.expired()!=true) {
                    if (pairing != null) pairing.offer()
                    val accepted = try { server.accept() } catch (_: SocketTimeoutException) { continue }
                    var authenticated = false
                    accepted.use { socket ->
                        synchronized(gate) {
                            if (stopped) return
                            connection = socket
                        }
                        try {
                            val key = wifi?.key ?: pairing?.key ?: usbKey
                            if (live && key == null) throw IOException("USB session is not paired")
                            val rendered = decode(socket, key) { pairing?.consume(); authenticated = true }
                            if (rendered == null) return@use
                            report(when {
                                wifi != null -> "Transmisión terminada. Puedes iniciar otra desde el PC."
                                live -> "Sesión USB terminada. En espera."
                                else -> "Reproducción completa: $rendered fotogramas. En espera."
                            })
                        } catch (error: IOException) {
                            if (!stopped) {
                                Log.d(TAG, "USB session ended: ${error.message}")
                                report(if (wifi != null && authenticated) {
                                    "Transmisión terminada. Puedes iniciar otra desde el PC."
                                } else {
                                    "El emisor se desconectó o la secuencia no es válida. En espera."
                                })
                            }
                        } catch (error: RuntimeException) {
                            if (!stopped) {
                                Log.w(TAG, "Decoder session failed", error)
                                report("Error del decodificador. En espera.")
                            }
                        } finally {
                            if (live) onVideoVisible(false)
                            synchronized(gate) { connection = null }
                        }
                    }
                    if (wifi != null && authenticated) wifi.restartIdleTimeout()
                }
                if (wifi != null && !stopped) report("La búsqueda Wi-Fi expiró.")
            }
        } catch (_: IOException) {
            if (!stopped) report("No se pudo abrir el receptor local.")
        } finally {
            close()
            wifi?.closeDiscovery()
            pairing?.close()
            onFinished()
        }
    }

    private fun decode(socket: Socket, usbKey: ByteArray?, onAuthenticated: () -> Unit): Int? {
        socket.soTimeout = 4_000
        val input = DataInputStream(BufferedInputStream(socket.getInputStream()))
        if (wifi?.handleApproval(input, socket.getOutputStream()) == true) return null
        val mode = if (usbKey == null) AndroidUsbProtocol.Mode.LEGACY else {
            val mode = AndroidUsbProtocol.authenticate(input, socket.getOutputStream(), usbKey)
            onAuthenticated()
            report(if (wifi != null) "Conectado por Wi-Fi." else "Conectado por USB. En espera de vídeo.")
            mode
        }
        val hd = mode != AndroidUsbProtocol.Mode.LEGACY
        val queue = java.util.concurrent.ArrayBlockingQueue<ByteArray>(64)
        var writer: Thread? = null
        var sequence = 0L
        var nextHeight = 0
        var total = 0
        var offeredActions = false
        // Queued before the writer starts, the offer is the opening control record.
        val gestures: (() -> Unit)? = if (pairingCache == null) null else ({
            if (!offeredActions) {
                offeredActions = true
                queue.offer(AndroidUsbProtocol.ACTIONS_OFFER)
            }
            onGestures(true)
        })
        val actions: (() -> Unit)? = if (pairingCache == null) null else ({
            if (!offeredActions) throw IOException("Unexpected gesture actions")
            onGestureActions()
        })
        try {
            while (!stopped) {
                val initial = nextHeight
                nextHeight = 0
                total += decodeSegment(input, usbKey, mode, hd, initial, sequence, gestures, actions) { height, next ->
                    if (!hd || usbKey == null || pairingCache == null) throw IOException("Unexpected USB resize")
                    if (writer == null) {
                        val output = socket.getOutputStream()
                        writer = Thread({
                            try {
                                while (!Thread.currentThread().isInterrupted) output.write(queue.take())
                            } catch (_: InterruptedException) {
                                Thread.currentThread().interrupt()
                            } catch (_: IOException) {
                                // Socket teardown ends both directions.
                            }
                        }, "zenden-controls").apply { isDaemon = true; start() }
                        controls = queue
                    }
                    nextHeight = height
                    sequence = next
                }
                if (nextHeight == 0) break
            }
            return total
        } finally {
            controls = null
            onGestures(false)
            writer?.interrupt()
        }
    }

    private fun decodeSegment(
        input: DataInputStream, usbKey: ByteArray?, mode: AndroidUsbProtocol.Mode,
        hd: Boolean, initial: Int, start: Long,
        gestures: (() -> Unit)?, actions: (() -> Unit)?, resize: (Int, Long) -> Unit,
    ): Int {
        val light = if (initial == 0) mode == AndroidUsbProtocol.Mode.FAST_LIGHT
            else initial == AndroidUsbProtocol.LIGHT_HEIGHT
        val full = initial == AndroidUsbProtocol.FULL_HEIGHT
        val width = if (full) AndroidUsbProtocol.FULL_WIDTH else if (light) AndroidUsbProtocol.LIGHT_WIDTH else if (hd) AndroidUsbProtocol.HD_WIDTH else SyntheticProtocol.WIDTH
        val height = if (full) AndroidUsbProtocol.FULL_HEIGHT else if (light) AndroidUsbProtocol.LIGHT_HEIGHT else if (hd) AndroidUsbProtocol.HD_HEIGHT else SyntheticProtocol.HEIGHT
        val frameMicros = when (mode) {
            AndroidUsbProtocol.Mode.SMOOTH -> 1_000_000L / 30
            AndroidUsbProtocol.Mode.FAST, AndroidUsbProtocol.Mode.FAST_LIGHT -> 1_000_000L / 60
            AndroidUsbProtocol.Mode.HD -> AndroidUsbProtocol.HD_FRAME_MICROS
            else -> SyntheticProtocol.FRAME_MICROS
        }
        val buffer = ByteArray(if (hd) AndroidUsbProtocol.FULL_MAX_UNIT else SyntheticProtocol.MAX_UNIT)
        fun readUnit(sequence: Long): Int? =
            if (usbKey != null) AndroidUsbProtocol.readUnit(input, sequence, buffer, gestures, actions)
            else SyntheticProtocol.readUnit(input, sequence.toInt(), buffer)

        var firstSize: Int
        do { firstSize = readUnit(start) ?: return 0 } while (firstSize == 0)
        if (firstSize < 0) {
            if (initial != 0) throw IOException("Expected a video frame")
            resize(-firstSize, start)
            return 0
        }
        val first = SyntheticProtocol.splitFirstFrame(buffer, firstSize)
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height)
        if (hd) format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, buffer.size)
        format.setByteBuffer("csd-0", ByteBuffer.wrap(first.sps))
        format.setByteBuffer("csd-1", ByteBuffer.wrap(first.pps))
        if (usbKey != null) format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        if (mode.isFast) {
            format.setFloat(MediaFormat.KEY_OPERATING_RATE, 60f)
            format.setInteger(MediaFormat.KEY_PRIORITY, 0)
        }

        val decoder = if (mode.isFast) {
            val name = (if (full) fullFastDecoder else if (light) lightFastDecoder else hdFastDecoder)
                ?: throw IOException("The device cannot decode the negotiated 60 fps profile")
            MediaCodec.createByCodecName(name)
        } else {
            MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        }
        var rendered = 0
        var rateStart = 0L
        var rateFrames = 0
        var rateInputs = 0
        val info = MediaCodec.BufferInfo()
        try {
            decoder.configure(format, surface, null, 0)
            decoder.start()
            onVideoSize(width, height, initial != 0)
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
                            if (rendered == 1) onVideoVisible(true)
                            if (usbKey == null) report("Reproduciendo: $rendered / ${SyntheticProtocol.FRAMES}")
                            else if (rendered == 1) {
                                report("Mostrando la pantalla de Windows")
                            }
                            if (mode.isFast) {
                                val now = System.nanoTime()
                                if (rateStart == 0L) rateStart = now
                                rateFrames++
                                val elapsed = now - rateStart
                                if (elapsed >= 2_000_000_000L) {
                                    Log.d(TAG, "USB 60 profile: ${rateFrames * 1_000_000_000L / elapsed} fps submitted to surface, ${rateInputs * 1_000_000_000L / elapsed} fps queued to decoder")
                                    rateStart = now
                                    rateFrames = 0
                                    rateInputs = 0
                                }
                            }
                        }
                        if (eos) return true
                    }
                    wait = 0
                }
                throw IOException("Receiver stopped")
            }

            fun queue(bytes: ByteArray, size: Int, sequence: Long, flags: Int = 0) {
                val deadline = System.nanoTime() + 2_000_000_000L
                while (!stopped && System.nanoTime() < deadline) {
                    val index = decoder.dequeueInputBuffer(10_000)
                    if (index >= 0) {
                        val target = decoder.getInputBuffer(index) ?: throw IOException("No decoder input buffer")
                        target.clear()
                        if (size > target.remaining()) throw IOException("AVC frame exceeds decoder input capacity")
                        target.put(bytes, 0, size)
                        decoder.queueInputBuffer(index, 0, size, sequence * frameMicros, flags)
                        return
                    }
                    drain(0)
                }
                throw IOException("Decoder input timed out")
            }

            queue(first.pixels, first.pixels.size, 0)
            drain(10_000)
            var sequence = start + 1L
            while (usbKey != null || sequence < SyntheticProtocol.FRAMES) {
                val size = readUnit(sequence) ?: break
                if (size < 0) {
                    resize(-size, sequence)
                    return rendered
                }
                if (size > 0) {
                    queue(buffer, size, sequence - start)
                    rateInputs++
                    sequence++
                }
                drain(if (mode.isFast) 3_000 else 10_000)
            }
            if (usbKey == null && input.read() != -1) throw IOException("Trailing data after the final diagnostic frame")
            queue(buffer, 0, sequence, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
            val deadline = System.nanoTime() + 2_000_000_000L
            while (!drain(20_000)) {
                if (System.nanoTime() >= deadline) throw IOException("Decoder drain timed out")
            }
            if (usbKey == null && rendered != SyntheticProtocol.FRAMES) throw IOException("Decoded frame count mismatch")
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
