package com.zenden.receiver

import android.app.AlertDialog
import android.graphics.Color
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.GestureDetector
import android.view.Gravity
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.WebView
import android.widget.FrameLayout
import org.json.JSONObject

/// Owns the video surface and the receiver session under the web UI.
/// The page drives it through `ZendenNative` and listens on `window.zendenEvent`.
internal class Receiver(private val activity: MainActivity, private val web: WebView) : SurfaceHolder.Callback {
    enum class Mode { USB, WIFI, PATTERN, MANUAL }

    private lateinit var root: ViewGroup
    private val video = SurfaceView(activity)
    private val touch = View(activity)
    private val main = Handler(Looper.getMainLooper())
    private var session: ReceiverSession? = null
    private var generation = 0
    private var foreground = false
    private var surfaceReady = false
    private var stopping = false
    private var listenOnOpen = true
    private var pendingMode: Mode? = null
    private var preparingWifi = false
    private var wifiPairing: WifiPairing? = null
    private var receivingWifi = false
    private var streaming = false
    private var options = false
    private var fill = false
    private var videoAspect = SyntheticProtocol.WIDTH.toFloat() / SyntheticProtocol.HEIGHT
    private var videoHeightPx = 0
    private var remoteGestures = false
    private var ignoreContactSequence = false

    private val expireContacts: Runnable = Runnable { contacts.expire(SystemClock.uptimeMillis()) }
    private val contacts: TouchGestures = TouchGestures(
        ViewConfiguration.get(activity).scaledTouchSlop.toFloat(),
        object : TouchGestures.Output {
            override fun send(opcode: Int, x: Float, y: Float) {
                // Cancellation is valid only with an all-zero payload.
                if (opcode == AndroidUsbProtocol.CANCEL_CONTACTS) return session?.contact(opcode) ?: Unit
                if (video.width <= 0 || video.height <= 0) return
                session?.contact(opcode, (x - video.left) / video.width, (y - video.top) / video.height)
            }
            override fun inside(x: Float, y: Float) = videoPoint(x, y) != null
            override fun schedule(delayMillis: Long) {
                touch.removeCallbacks(expireContacts)
                touch.postDelayed(expireContacts, delayMillis)
            }
            override fun unschedule() {
                touch.removeCallbacks(expireContacts)
            }
        },
    )

    init {
        video.holder.addCallback(this)
        web.setBackgroundColor(Color.TRANSPARENT)
        web.addJavascriptInterface(Bridge(), "ZendenNative")

        val gestures = GestureDetector(activity, object : GestureDetector.SimpleOnGestureListener() {
            override fun onDown(event: MotionEvent) = true
            override fun onSingleTapConfirmed(event: MotionEvent): Boolean {
                val point = videoPoint(event.x, event.y) ?: return true
                if (!remoteGestures) session?.tap(point.first, point.second)
                else if (event.downTime != contacts.forwardedDownTime) {
                    session?.contact(16, point.first, point.second)
                    session?.contact(20, point.first, point.second)
                }
                return true
            }
            override fun onLongPress(event: MotionEvent) {
                if (remoteGestures) contacts.longPress()
            }
            override fun onDoubleTap(event: MotionEvent): Boolean {
                ignoreContactSequence = true
                contacts.cancel()
                setOptions(true)
                return true
            }
        })
        touch.visibility = View.GONE
        touch.contentDescription = "Doble toque para abrir las opciones"
        touch.setOnTouchListener { _, event ->
            if (event.actionMasked == MotionEvent.ACTION_DOWN) ignoreContactSequence = false
            gestures.onTouchEvent(event)
            if (remoteGestures && !ignoreContactSequence) sendContacts(event)
            true
        }
        // Wry hands over the WebView before adding it to the window.
        web.post {
            root = web.parent as ViewGroup
            root.setBackgroundColor(Color.BLACK)
            // Behind the transparent page, so the web UI can draw over the video.
            root.addView(video, 0, FrameLayout.LayoutParams(-1, -1, Gravity.CENTER))
            // Above the page while streaming: touches go to the PC, not to the web UI.
            root.addView(touch, FrameLayout.LayoutParams(-1, -1))
            root.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> layoutVideo() }
        }
    }

    private inner class Bridge {
        @JavascriptInterface fun listen(mode: String) = ui { switchMode(Mode.valueOf(mode)) }
        @JavascriptInterface fun stop() = ui { stopSession("Transmisión detenida.") }
        @JavascriptInterface fun endVideo() = ui {
            if (receivingWifi) { setOptions(false); session?.endVideo() } else stopSession("Transmisión detenida.")
        }
        @JavascriptInterface fun resume() = ui { setOptions(false) }
        @JavascriptInterface fun resolution() = ui { session?.resolution(nextHeight(videoHeightPx)) }
        @JavascriptInterface fun fill(on: Boolean) = ui { fill = on; layoutVideo() }
    }

    private fun ui(action: () -> Unit) { main.post(action) }

    private fun emit(type: String, vararg fields: Pair<String, Any?>) {
        val event = JSONObject().put("type", type)
        for ((key, value) in fields) event.put(key, value)
        main.post { web.evaluateJavascript("window.zendenEvent && zendenEvent($event)", null) }
    }

    fun onStart() {
        foreground = true
        startIfReady()
    }

    fun onStop() {
        foreground = false
        pendingMode = null
        cancelSession()
        showVideo(false)
    }

    /// Returns true when back was used to leave the options sheet or the stream.
    fun back(): Boolean = when {
        options -> { setOptions(false); true }
        streaming -> { stopSession("Transmisión detenida."); true }
        else -> false
    }

    fun relayout() {
        contacts.cancel()
        if (::root.isInitialized) root.post { layoutVideo() }
    }

    private fun switchMode(mode: Mode) {
        listenOnOpen = false
        if (mode == Mode.WIFI && wifiPairing == null) return prepareWifi { switchMode(Mode.WIFI) }
        if (session == null) startSession(mode)
        else {
            pendingMode = mode
            cancelSession()
        }
    }

    private fun prepareWifi(ready: () -> Unit) {
        if (preparingWifi) return
        preparingWifi = true
        emit("status", "text" to "Preparando Wi-Fi…")
        Thread({
            val result = runCatching { WifiPairing.prepare(activity.applicationContext) }
            main.post {
                preparingWifi = false
                if (!foreground || activity.isFinishing) return@post
                result.onSuccess { wifiPairing = it; ready() }
                    .onFailure { emit("status", "text" to "Wi-Fi local no disponible. Conéctate a la misma red que el PC.") }
            }
        }, "zenden-wifi-identity").start()
    }

    private fun startSession(mode: Mode) {
        if (!foreground || !surfaceReady || session != null) return
        val token = ++generation
        val wifi = if (mode == Mode.WIFI) wifiPairing else null
        if (mode == Mode.WIFI && wifi == null) return
        wifiPairing = null
        val key = if (mode == Mode.MANUAL) AndroidUsbProtocol.newKey() else null
        emit("pairing", "code" to key?.joinToString("") { "%02x".format(it.toInt() and 0xff) })
        if (wifi != null) waitForWifi(wifi) else emit("status", "text" to "Preparando el receptor…")
        fun current(action: () -> Unit) = main.post { if (generation == token && !stopping) action() }
        val next = ReceiverSession(
            video.holder.surface,
            key,
            if (mode == Mode.USB) activity.cacheDir else null,
            wifi,
            onStatus = { message -> current { emit("status", "text" to message) } },
            onVideoSize = { width, height, interactive -> current {
                videoHeightPx = height
                videoAspect = width.toFloat() / height
                layoutVideo()
                emit("video", "width" to width, "height" to height, "interactive" to interactive,
                    "next" to nextHeight(height))
            } },
            onVideoVisible = { visible -> current { showVideo(visible) } },
            onGestures = { enabled -> current {
                remoteGestures = enabled
                if (!enabled) { contacts.cancel(); contacts.actions = false }
            } },
            onGestureActions = { current { contacts.actions = true } },
            onFinished = { main.post {
                if (generation != token) return@post
                val wasStopping = stopping
                session = null
                receivingWifi = false
                remoteGestures = false
                contacts.actions = false
                stopping = false
                emit("pairing", "code" to null)
                showVideo(false)
                val queued = pendingMode
                pendingMode = null
                if (queued != null) startSession(queued) else if (wasStopping) startIfReady()
                emit("idle", "listening" to (session != null))
            } },
        )
        session = next
        receivingWifi = wifi != null
        if (receivingWifi) activity.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        emit("listening", "mode" to mode.name)
        next.start()
    }

    private fun waitForWifi(wifi: WifiPairing) {
        emit("status", "text" to "En el PC, cambia el botón de arriba a Wi-Fi y selecciona este dispositivo.")
        // shortcut: native dialog until the web Solicitud screen exists (phase 3 UI work).
        wifi.confirm = { code, answer ->
            main.post {
                if (!foreground || activity.isFinishing) return@post answer(false)
                val prompt = AlertDialog.Builder(activity)
                    .setTitle("¿Vincular con el PC?")
                    .setMessage("Compara este código con el que muestra Zenden en Windows. Acepta solo si coinciden.\n\n$code")
                    .setNegativeButton("Rechazar") { _, _ -> answer(false) }
                    .setPositiveButton("Vincular") { _, _ -> answer(true) }
                    .setOnCancelListener { answer(false) }
                    .create()
                prompt.show()
                main.postDelayed({ if (prompt.isShowing) { answer(false); prompt.dismiss() } }, 29_000)
            }
        }
    }

    private fun stopSession(message: String) {
        listenOnOpen = false
        pendingMode = null
        cancelSession()
        showVideo(false)
        emit("status", "text" to message)
    }

    private fun cancelSession() {
        session?.let { stopping = true; it.close() }
    }

    private fun startIfReady() {
        if (listenOnOpen) startSession(Mode.USB)
    }

    private fun showVideo(visible: Boolean) {
        if (!visible) contacts.cancel()
        streaming = visible
        options = false
        touch.visibility = if (visible) View.VISIBLE else View.GONE
        val window = activity.window
        val controller = window.insetsController
        controller?.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (visible) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            controller?.hide(WindowInsets.Type.systemBars())
        } else {
            if (!receivingWifi || !foreground) window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            controller?.show(WindowInsets.Type.systemBars())
        }
        emit("streaming", "on" to visible)
    }

    private fun setOptions(visible: Boolean) {
        if (!streaming) return
        options = visible
        // The page receives touches only while its options sheet is open.
        touch.visibility = if (visible) View.GONE else View.VISIBLE
        emit("options", "open" to visible)
    }

    /// Cycles 540p, 720p and, when this device decodes it, 1080p.
    private fun nextHeight(current: Int): Int = when (current) {
        AndroidUsbProtocol.LIGHT_HEIGHT -> AndroidUsbProtocol.HD_HEIGHT
        AndroidUsbProtocol.HD_HEIGHT ->
            if (session?.supportsFull == true) AndroidUsbProtocol.FULL_HEIGHT else AndroidUsbProtocol.LIGHT_HEIGHT
        else -> AndroidUsbProtocol.LIGHT_HEIGHT
    }

    private fun layoutVideo() {
        if (!::root.isInitialized) return
        val width = root.width
        val height = root.height
        if (width <= 0 || height <= 0) return
        val widthScale = width / videoAspect
        val videoHeight = (if (fill) maxOf(height.toFloat(), widthScale) else minOf(height.toFloat(), widthScale)).toInt()
        val videoWidth = (videoHeight * videoAspect).toInt()
        if (video.layoutParams.width != videoWidth || video.layoutParams.height != videoHeight) {
            video.layoutParams = FrameLayout.LayoutParams(videoWidth, videoHeight, Gravity.CENTER)
        }
    }

    private fun videoPoint(x: Float, y: Float): Pair<Float, Float>? {
        if (video.width <= 0 || video.height <= 0 || x < video.left || x >= video.right ||
            y < video.top || y >= video.bottom) return null
        return Pair((x - video.left) / video.width, (y - video.top) / video.height)
    }

    private fun sendContacts(event: MotionEvent) {
        if (!streaming || video.width == 0 || video.height == 0) return
        fun pointers(sample: Int = -1) = List(event.pointerCount) { i ->
            TouchGestures.Pointer(event.getPointerId(i),
                if (sample < 0) event.getX(i) else event.getHistoricalX(i, sample),
                if (sample < 0) event.getY(i) else event.getHistoricalY(i, sample))
        }
        val index = event.actionIndex
        val pointer = TouchGestures.Pointer(event.getPointerId(index), event.getX(index), event.getY(index))
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> contacts.down(pointer, event.downTime)
            MotionEvent.ACTION_POINTER_DOWN -> contacts.pointerDown(pointer, event.eventTime)
            MotionEvent.ACTION_MOVE -> {
                // Batched samples keep their own times and positions.
                for (sample in 0 until event.historySize) {
                    contacts.sample(pointers(sample), event.getHistoricalEventTime(sample))
                }
                contacts.move(pointers(), event.eventTime)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> contacts.lift(pointers(), pointer.id, event.eventTime)
            MotionEvent.ACTION_CANCEL -> contacts.cancel()
        }
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        surfaceReady = true
        startIfReady()
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        surfaceReady = false
        cancelSession()
    }
}
