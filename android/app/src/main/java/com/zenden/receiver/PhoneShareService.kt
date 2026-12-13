package com.zenden.receiver

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.res.Configuration
import android.hardware.display.DisplayManager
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
        startForeground(41, notification())
        try {
            val session = getSystemService(MediaProjectionManager::class.java)
                .getMediaProjection(android.app.Activity.RESULT_OK, consent)
                ?: throw IllegalStateException("MediaProjection permission was unavailable")
            session.registerCallback(object : MediaProjection.Callback() {
                override fun onStop() { stopSelf() }
            }, Handler(Looper.getMainLooper()))
            projection = session
            active = true
            Thread({
                try {
                    serve(session)
                } catch (error: IOException) {
                    if (!stopped) Log.i(TAG, "USB screen share ended")
                } catch (error: RuntimeException) {
                    if (!stopped) Log.w(TAG, "Could not share the phone display", error)
                } finally {
                    // Release the listener and pairing FIFO before allowing the receiver to restart.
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
            .setContentTitle("Zenden comparte tu pantalla por USB")
            .setContentText("Pulsa Detener para cerrar la sesión.")
            .setSmallIcon(android.R.drawable.ic_menu_camera)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Detener", stop).build())
            .build()
    }

    private fun serve(projection: MediaProjection) {
        ServerSocket().use { listener ->
            server = listener
            if (stopped) return
            listener.reuseAddress = true
            listener.bind(InetSocketAddress(InetAddress.getByName("127.0.0.1"), AndroidUsbProtocol.PORT), 1)
            listener.soTimeout = 200
            UsbPairing.open(cacheDir, capability = 2).use { pairing ->
                val deadline = System.nanoTime() + 90_000_000_000L
                while (!stopped && System.nanoTime() < deadline) {
                    pairing.offer()
                    val accepted = try { listener.accept() } catch (_: SocketTimeoutException) { continue }
                    accepted.use connectionScope@ { socket ->
                        connection = socket
                        if (stopped) return
                        socket.soTimeout = 2_000
                        socket.tcpNoDelay = true
                        val key = pairing.key ?: return@connectionScope
                        val output = DataOutputStream(BufferedOutputStream(socket.getOutputStream(), 128 * 1024))
                        val input = DataInputStream(BufferedInputStream(socket.getInputStream()))
                        try {
                            AndroidUsbProtocol.authenticate(input, output, key, sendPhone = true)
                        } catch (_: IOException) {
                            return@connectionScope
                        }
                        pairing.consume()
                        stream(projection, output)
                        return
                    }
                }
            }
        }
    }

    private fun stream(projection: MediaProjection, output: DataOutputStream) {
        val portrait = resources.configuration.orientation != Configuration.ORIENTATION_LANDSCAPE
        val width = if (portrait) AndroidUsbProtocol.HD_HEIGHT else AndroidUsbProtocol.HD_WIDTH
        val height = if (portrait) AndroidUsbProtocol.HD_WIDTH else AndroidUsbProtocol.HD_HEIGHT
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline)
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
                val display = projection.createVirtualDisplay("Zenden USB", width, height,
                    resources.displayMetrics.densityDpi, DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                    surface, null, null) ?: throw IOException("Could not create the projection display")
                try {
                    output.writeInt(width)
                    output.writeInt(height)
                    output.flush()
                    sendUnits(encoder, output)
                } finally {
                    display.release()
                }
            } finally {
                surface.release()
            }
        } finally {
            encoder.release()
        }
    }

    private fun sendUnits(encoder: MediaCodec, output: DataOutputStream) {
        val info = MediaCodec.BufferInfo()
        val payload = ByteArray(AndroidUsbProtocol.HD_MAX_UNIT)
        var sequence = 0L
        var config = ByteArray(0)
        var lastWrite = System.nanoTime()
        while (!stopped) {
            val index = encoder.dequeueOutputBuffer(info, 20_000)
            if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                val format = encoder.outputFormat
                config = configBytes(format.getByteBuffer("csd-0")) + configBytes(format.getByteBuffer("csd-1"))
            } else if (index >= 0) {
                try {
                    if (info.size == 0 || info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) continue
                    if (sequence == 0L && info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME == 0) continue
                    val prefix = if (sequence == 0L) config else ByteArray(0)
                    if (info.size > payload.size - prefix.size) throw IOException("H.264 unit exceeds USB bound")
                    val buffer = encoder.getOutputBuffer(index) ?: throw IOException("Missing H.264 output")
                    buffer.position(info.offset)
                    buffer.get(payload, 0, info.size)
                    AndroidUsbProtocol.writeHeader(output, sequence++, prefix.size + info.size)
                    output.write(prefix)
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
    }

    private fun configBytes(buffer: ByteBuffer?): ByteArray =
        if (buffer == null) ByteArray(0) else ByteArray(buffer.remaining()).also { buffer.duplicate().get(it) }

    companion object {
        const val CONSENT = "projection-consent"
        private const val CHANNEL = "phone-screen-share"
        private const val STOP = "com.zenden.receiver.STOP_PHONE_SHARE"
        private const val TAG = "ZendenPhoneShare"
        @Volatile var active = false
            private set
    }
}
