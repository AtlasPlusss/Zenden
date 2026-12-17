package com.zenden.receiver

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.res.Configuration
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.nio.ByteBuffer

internal class PhoneShareService : Service() {
    @Volatile private var stopped = false
    @Volatile private var server: ServerSocket? = null
    @Volatile private var connection: Socket? = null
    private var projection: MediaProjection? = null
    @Volatile private var capturedSize: VideoSize? = null

    private data class VideoSize(val width: Int, val height: Int) {
        fun fit(lower: Boolean): VideoSize {
            val portrait = width < height
            val maxWidth = if (portrait) AndroidUsbProtocol.HD_HEIGHT else AndroidUsbProtocol.HD_WIDTH
            val maxHeight = if (portrait) AndroidUsbProtocol.HD_WIDTH else AndroidUsbProtocol.HD_HEIGHT
            val scale = minOf(maxWidth.toDouble() / width, maxHeight.toDouble() / height)
            val quality = if (lower) 0.75 else 1.0
            return VideoSize(aligned(width * scale * quality), aligned(height * scale * quality))
        }

        private fun aligned(pixels: Double): Int = (pixels.toInt() / 16 * 16).coerceAtLeast(160)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == STOP) {
            stopSelf()
            return START_NOT_STICKY
        }
        if (projection != null) return START_NOT_STICKY
        @Suppress("DEPRECATION")
        val consent = if (Build.VERSION.SDK_INT >= 33) {
            intent?.getParcelableExtra(CONSENT, Intent::class.java)
        } else intent?.getParcelableExtra(CONSENT)
        if (consent == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        val wifi = pendingWifi
        pendingWifi = null
        startForeground(41, notification())
        try {
            val session = getSystemService(MediaProjectionManager::class.java)
                .getMediaProjection(android.app.Activity.RESULT_OK, consent)
                ?: throw IllegalStateException("MediaProjection permission was unavailable")
            session.registerCallback(object : MediaProjection.Callback() {
                override fun onStop() { stopSelf() }

                override fun onCapturedContentResize(width: Int, height: Int) {
                    if (width > 0 && height > 0) capturedSize = VideoSize(width, height)
                }
            }, Handler(Looper.getMainLooper()))
            projection = session
            active = true
            Thread({
                try {
                    serve(session, wifi)
                } catch (error: IOException) {
                    if (!stopped) Log.i(TAG, "Screen share ended")
                } catch (error: RuntimeException) {
                    if (!stopped) Log.w(TAG, "Could not share the phone display", error)
                } finally {
                    // Release the listener and pairing FIFO before allowing the receiver to restart.
                    wifi?.closeDiscovery()
                    active = false
                    stopSelf()
                }
            }, "zenden-phone-share").start()
        } catch (error: RuntimeException) {
            active = false
            Log.w(TAG, "MediaProjection was unavailable", error)
            stopSelf()
        }
        return START_NOT_STICKY
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (Build.VERSION.SDK_INT < 34) capturedSize = null
    }

    override fun onDestroy() {
        stopped = true
        runCatching { connection?.close() }
        runCatching { server?.close() }
        projection?.stop()
        super.onDestroy()
    }

    private fun notification(): Notification {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(CHANNEL, "Pantalla compartida", NotificationManager.IMPORTANCE_LOW))
        val stop = PendingIntent.getService(this, 0, Intent(this, PhoneShareService::class.java).setAction(STOP),
            PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, CHANNEL)
            .setContentTitle("Zenden comparte tu pantalla")
            .setContentText("Pulsa Detener para cerrar la sesión.")
            .setSmallIcon(android.R.drawable.ic_menu_camera)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Detener", stop).build())
            .build()
    }

    private fun serve(projection: MediaProjection, wifi: WifiPairing?) {
        (wifi?.listener() ?: ServerSocket()).use { listener ->
            server = listener
            if (stopped) return
            listener.reuseAddress = true
            if (wifi == null) listener.bind(InetSocketAddress(InetAddress.getByName("127.0.0.1"), AndroidUsbProtocol.PORT), 1)
            listener.soTimeout = 200
            wifi?.startDiscovery()
            val usb = if (wifi == null) UsbPairing.open(cacheDir, capability = (6 or 64).toByte()) else null
            usb.use { pairing ->
                val deadline = System.nanoTime() + 90_000_000_000L
                while (!stopped && System.nanoTime() < deadline && wifi?.expired()!=true) {
                    pairing?.offer()
                    val accepted = try { listener.accept() } catch (_: SocketTimeoutException) { continue }
                    accepted.use connectionScope@ { socket ->
                        connection = socket
                        if (stopped) return
                        socket.soTimeout = 2_000
                        socket.tcpNoDelay = true
                        val key = wifi?.key ?: pairing?.key ?: return@connectionScope
                        val output = DataOutputStream(BufferedOutputStream(socket.getOutputStream(), 128 * 1024))
                        val input = DataInputStream(BufferedInputStream(socket.getInputStream()))
                        val mode = try {
                            if (wifi?.handleApproval(input, output) == true) return@connectionScope
                            AndroidUsbProtocol.authenticate(input, output, key, sendPhone = true)
                        } catch (_: IOException) {
                            return@connectionScope
                        }
                        pairing?.consume()
                        val lower = java.util.concurrent.atomic.AtomicBoolean()
                        if (mode == AndroidUsbProtocol.Mode.PHONE_CONTROL) {
                            Thread({
                                while (!stopped && !socket.isClosed) {
                                    try {
                                        when (input.read()) {
                                            1 -> lower.set(false)
                                            2 -> lower.set(true)
                                            else -> break
                                        }
                                    } catch (_: SocketTimeoutException) {
                                        continue
                                    } catch (_: IOException) {
                                        break
                                    }
                                }
                            }, "zenden-phone-quality").start()
                        }
                        stream(projection, output, mode != AndroidUsbProtocol.Mode.PHONE, lower::get)
                        return
                    }
                }
            }
        }
    }

    private fun displaySize(adaptive: Boolean, lower: Boolean): VideoSize {
        if (adaptive) {
            capturedSize?.let { return it.fit(lower) }
            val metrics = resources.displayMetrics
            if (metrics.widthPixels > 0 && metrics.heightPixels > 0) {
                return VideoSize(metrics.widthPixels, metrics.heightPixels).fit(lower)
            }
        }
        return if (resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE) {
            VideoSize(AndroidUsbProtocol.HD_WIDTH, AndroidUsbProtocol.HD_HEIGHT)
        } else {
            VideoSize(AndroidUsbProtocol.HD_HEIGHT, AndroidUsbProtocol.HD_WIDTH)
        }
    }

    private fun stream(projection: MediaProjection, output: DataOutputStream, adaptive: Boolean, lower: () -> Boolean) {
        var display: VirtualDisplay? = null
        var sequence = 0L
        var first = true
        try {
            while (!stopped) {
                val size = displaySize(adaptive, lower())
                val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, size.width, size.height).apply {
                    setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                    setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline)
                    setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
                    setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
                    setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
                    setInteger(MediaFormat.KEY_BIT_RATE, 5_000_000)
                    setInteger(MediaFormat.KEY_FRAME_RATE, 30)
                    setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER, 30f)
                    setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
                }
                val encoder = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
                try {
                    encoder.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                    val surface = encoder.createInputSurface()
                    try {
                        encoder.start()
                        val dpi = resources.displayMetrics.densityDpi
                        val existing = display
                        if (existing == null) {
                            display = projection.createVirtualDisplay("Zenden USB", size.width, size.height,
                                dpi, DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, surface, null, null)
                                ?: throw IOException("Could not create the projection display")
                        } else {
                            // One VirtualDisplay and one consent token per projection session.
                            existing.resize(size.width, size.height, dpi)
                            existing.surface = surface
                        }
                        if (first) {
                            output.writeInt(size.width)
                            output.writeInt(size.height)
                            output.flush()
                            first = false
                        } else {
                            AndroidUsbProtocol.writeFormat(output, sequence, size.width, size.height)
                        }
                        sequence = sendUnits(encoder, output, sequence) {
                            adaptive && displaySize(adaptive, lower()) != size
                        }
                    } finally {
                        display?.surface = null
                        surface.release()
                    }
                } finally {
                    encoder.release()
                }
            }
        } finally {
            display?.release()
        }
    }

    private fun sendUnits(
        encoder: MediaCodec,
        output: DataOutputStream,
        firstSequence: Long,
        sizeChanged: () -> Boolean,
    ): Long {
        val info = MediaCodec.BufferInfo()
        val payload = ByteArray(AndroidUsbProtocol.HD_MAX_UNIT)
        var sequence = firstSequence
        var config = ByteArray(0)
        var lastWrite = System.nanoTime()
        while (!stopped && !sizeChanged()) {
            val index = encoder.dequeueOutputBuffer(info, 20_000)
            if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                val format = encoder.outputFormat
                config = configBytes(format.getByteBuffer("csd-0")) + configBytes(format.getByteBuffer("csd-1"))
            } else if (index >= 0) {
                try {
                    val buffer = encoder.getOutputBuffer(index) ?: throw IOException("Missing H.264 output")
                    if (info.size == 0) continue
                    buffer.position(info.offset)
                    if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
                        if (config.isEmpty() && info.size <= 64 * 1024) {
                            config = ByteArray(info.size).also { buffer.get(it) }
                        }
                        continue
                    }
                    val first = sequence == firstSequence
                    if (first && info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME == 0) continue
                    val prefixSize = if (first) config.size else 0
                    if (info.size > payload.size - prefixSize) throw IOException("H.264 unit exceeds USB bound")
                    buffer.get(payload, 0, info.size)
                    AndroidUsbProtocol.writeHeader(output, sequence++, prefixSize + info.size)
                    if (first) output.write(config)
                    output.write(payload, 0, info.size)
                    output.flush()
                    lastWrite = System.nanoTime()
                } finally {
                    encoder.releaseOutputBuffer(index, false)
                }
            }
            if (System.nanoTime() - lastWrite >= 500_000_000L) {
                AndroidUsbProtocol.writeHeader(output, sequence, 0)
                output.flush()
                lastWrite = System.nanoTime()
            }
        }
        return sequence
    }

    private fun configBytes(buffer: ByteBuffer?): ByteArray =
        if (buffer == null) ByteArray(0) else ByteArray(buffer.remaining()).also { buffer.duplicate().get(it) }

    companion object {
        @Volatile internal var pendingWifi: WifiPairing? = null
        const val CONSENT = "projection-consent"
        private const val CHANNEL = "phone-screen-share"
        private const val STOP = "com.zenden.receiver.STOP_PHONE_SHARE"
        private const val TAG = "ZendenPhoneShare"
        @Volatile var active = false
            private set
    }
}
