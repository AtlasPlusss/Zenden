package com.zenden.receiver

import android.app.Activity
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.os.Handler
import android.os.Looper
import android.widget.PopupMenu
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.view.GestureDetector
import android.view.Gravity
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import android.window.OnBackInvokedDispatcher

class ReceiverActivity : Activity(), SurfaceHolder.Callback {
    private enum class Mode { USB, PATTERN, MANUAL }

    private lateinit var root: FrameLayout
    private lateinit var video: SurfaceView
    private lateinit var home: LinearLayout
    private lateinit var menu: LinearLayout
    private lateinit var touch: View
    private lateinit var status: TextView
    private lateinit var pairing: TextView
    private lateinit var listen: Button
    private lateinit var options: Button
    private lateinit var share: Button
    private var sharing = false
    private var pendingProjection: Intent? = null
    private var shareStartedAt = 0L
    private val updates = Handler(Looper.getMainLooper())
    private val watchSharing = object : Runnable {
        override fun run() {
            if (!sharing) return
            if (!PhoneShareService.active && android.os.SystemClock.elapsedRealtime() - shareStartedAt > 3_000) {
                finishSharing()
            } else {
                updates.postDelayed(this, 500)
            }
        }
    }
    private lateinit var scale: Button
    private var videoAspect = SyntheticProtocol.WIDTH.toFloat() / SyntheticProtocol.HEIGHT
    private var session: ReceiverSession? = null
    private var generation = 0
    private var foreground = false
    private var surfaceReady = false
    private var stopping = false
    private var listenOnOpen = true
    private var streaming = false
    private var fill = false
    private var showedGestureHint = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setDecorFitsSystemWindows(false)
        window.attributes = window.attributes.apply {
            layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
        }
        root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        video = SurfaceView(this).apply { holder.addCallback(this@ReceiverActivity) }
        root.addView(video, FrameLayout.LayoutParams(-1, -1, Gravity.CENTER))
        root.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> layoutVideo() }

        val gestures = GestureDetector(this, object : GestureDetector.SimpleOnGestureListener() {
            override fun onDown(event: MotionEvent): Boolean = true
            override fun onDoubleTap(event: MotionEvent): Boolean {
                if (streaming) setMenu(menu.visibility != View.VISIBLE)
                return true
            }
        })
        touch = View(this).apply {
            visibility = View.GONE
            contentDescription = "Mostrar controles"
            setOnClickListener { if (streaming) setMenu(true) }
            setOnTouchListener { _, event -> gestures.onTouchEvent(event) }
        }
        root.addView(touch, FrameLayout.LayoutParams(-1, -1))

        home = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setBackgroundColor(Color.rgb(13, 24, 33))
        }
        root.addView(home, FrameLayout.LayoutParams(-1, -1))
        home.addView(text("Zenden", 34f, bold = true))
        status = text("Conecta el teléfono al PC por USB y abre Zenden en Windows.", 16f).apply {
            setTextColor(Color.rgb(167, 191, 207))
            setPadding(dp(24), dp(14), dp(24), dp(16))
        }
        home.addView(status)
        pairing = text("", 16f).apply {
            visibility = View.GONE
            setTypeface(Typeface.MONOSPACE)
            setTextIsSelectable(true)
        }
        home.addView(pairing)
        listen = button("Conectar por USB") {
            if (session != null) stopSession("Desconectado. Puedes volver a conectar.")
            else {
                listenOnOpen = true
                startSession(Mode.USB)
            }
        }
        home.addView(listen)
        options = button("Opciones") {
            PopupMenu(this, options).apply {
                menu.add("Probar patrón").setOnMenuItemClickListener { switchMode(Mode.PATTERN); true }
                menu.add("Enlace manual").setOnMenuItemClickListener { switchMode(Mode.MANUAL); true }
            }.show()
        }
        home.addView(options)
        share = button("Compartir con PC") {
            if (sharing || PhoneShareService.active) {
                stopService(Intent(this, PhoneShareService::class.java))
                status.text = "Deteniendo la pantalla compartida…"
            } else {
                val manager = getSystemService(MediaProjectionManager::class.java)
                @Suppress("DEPRECATION")
                startActivityForResult(manager.createScreenCaptureIntent(), 41)
            }
        }
        home.addView(share)

        menu = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            background = rounded(Color.rgb(19, 34, 45), 20)
            visibility = View.GONE
        }
        root.addView(menu, FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM))
        menu.addView(text("Controles de pantalla", 20f, bold = true))
        scale = button("Rellenar pantalla") {
            fill = !fill
            scale.text = if (fill) "Ajustar imagen" else "Rellenar pantalla"
            layoutVideo()
        }
        menu.addView(scale)
        menu.addView(button("Volver al vídeo") { setMenu(false) })
        menu.addView(button("Salir de la transmisión") { stopSession("Transmisión detenida.") })

        root.setOnApplyWindowInsetsListener { _, insets ->
            val safe = insets.getInsetsIgnoringVisibility(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
            home.setPadding(safe.left + dp(16), safe.top + dp(12), safe.right + dp(16), safe.bottom + dp(12))
            menu.setPadding(safe.left + dp(16), dp(16), safe.right + dp(16), safe.bottom + dp(12))
            insets
        }
        setContentView(root)
        if (Build.VERSION.SDK_INT >= 33) {
            onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT) {
                handleBack()
            }
        }
        updateButtons()
    }

    @Deprecated("Uses the MediaProjection system consent result")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != 41 || resultCode != RESULT_OK || data == null) return
        listenOnOpen = false
        pendingProjection = data
        if (session == null) startPendingProjection()
        else cancelSession()
    }

    private fun startPendingProjection() {
        val data = pendingProjection ?: return
        if (!foreground || session != null) return
        pendingProjection = null
        startSharing(data)
    }

    private fun startSharing(data: Intent) {
        sharing = true
        shareStartedAt = android.os.SystemClock.elapsedRealtime()
        val service = Intent(this, PhoneShareService::class.java).putExtra(PhoneShareService.CONSENT, data)
        try {
            startForegroundService(service)
        } catch (_: RuntimeException) {
            finishSharing()
            return
        }
        status.text = "En el PC, selecciona Android y pulsa Ver pantalla."
        updateButtons()
        updates.removeCallbacks(watchSharing)
        updates.post(watchSharing)
    }

    private fun finishSharing() {
        sharing = false
        listenOnOpen = true
        status.text = "Pantalla compartida finalizada."
        updateButtons()
        startIfReady()
    }

    private var pendingMode: Mode? = null

    private fun switchMode(mode: Mode) {
        listenOnOpen = false
        if (session == null) startSession(mode)
        else {
            pendingMode = mode
            cancelSession()
        }
    }

    private fun startSession(mode: Mode) {
        if (!foreground || !surfaceReady || session != null || sharing || PhoneShareService.active) return
        val token = ++generation
        val key = if (mode == Mode.MANUAL) AndroidUsbProtocol.newKey() else null
        pairing.text = key?.joinToString("") { "%02x".format(it.toInt() and 0xff) }.orEmpty()
        pairing.visibility = if (key == null) View.GONE else View.VISIBLE
        status.text = "Preparando el receptor..."
        val next = ReceiverSession(
            video.holder.surface,
            key,
            if (mode == Mode.USB) cacheDir else null,
            onStatus = { message -> runOnUiThread { if (generation == token && !stopping) status.text = message } },
            onVideoSize = { width, height ->
                runOnUiThread {
                    if (generation == token && !stopping) {
                        videoAspect = width.toFloat() / height
                        layoutVideo()
                    }
                }
            },
            onVideoVisible = { visible ->
                runOnUiThread {
                    if (generation == token && !stopping) showVideo(visible)
                }
            },
            onFinished = {
                runOnUiThread {
                    if (generation == token) {
                        val wasStopping = stopping
                        session = null
                        stopping = false
                        pairing.text = ""
                        pairing.visibility = View.GONE
                        showVideo(false)
                        val queued = pendingMode
                        pendingMode = null
                        if (pendingProjection != null) startPendingProjection()
                        else if (queued != null) startSession(queued)
                        else if (wasStopping) startIfReady()
                        updateButtons()
                    }
                }
            },
        )
        session = next
        updateButtons()
        next.start()
    }

    private fun stopSession(message: String) {
        listenOnOpen = false
        pendingMode = null
        cancelSession()
        showVideo(false)
        pairing.visibility = View.GONE
        status.text = message
        updateButtons()
    }

    private fun showVideo(visible: Boolean) {
        streaming = visible
        home.visibility = if (visible) View.GONE else View.VISIBLE
        touch.visibility = if (visible) View.VISIBLE else View.GONE
        menu.visibility = View.GONE
        val controller = window.insetsController
        controller?.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (visible) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            controller?.hide(WindowInsets.Type.systemBars())
            if (!showedGestureHint) {
                Toast.makeText(this, "Doble toque para abrir los controles", Toast.LENGTH_SHORT).show()
                showedGestureHint = true
            }
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            controller?.show(WindowInsets.Type.systemBars())
        }
    }

    private fun setMenu(visible: Boolean) {
        menu.visibility = if (visible) View.VISIBLE else View.GONE
    }

    private fun layoutVideo() {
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

    private fun startIfReady() {
        if (listenOnOpen) startSession(Mode.USB)
    }

    private fun updateButtons() {
        listen.text = if (session == null) "Conectar por USB" else "Desconectar"
        listen.isEnabled = surfaceReady && !stopping && !sharing
        options.isEnabled = surfaceReady && !stopping && !sharing
        share.isEnabled = !stopping
        share.text = if (sharing) "Detener pantalla compartida" else "Compartir con PC"
    }

    override fun onStart() {
        super.onStart()
        foreground = true
        if (pendingProjection != null) {
            startPendingProjection()
        } else if (PhoneShareService.active) {
            sharing = true
            status.text = "En el PC, selecciona Android y pulsa Ver pantalla."
            updates.removeCallbacks(watchSharing)
            updates.post(watchSharing)
            updateButtons()
        } else {
            startIfReady()
        }
    }

    override fun onStop() {
        foreground = false
        pendingMode = null
        cancelSession()
        showVideo(false)
        super.onStop()
    }

    override fun onDestroy() {
        updates.removeCallbacks(watchSharing)
        super.onDestroy()
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        surfaceReady = true
        startIfReady()
        updateButtons()
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        surfaceReady = false
        cancelSession()
        updateButtons()
    }

    private fun cancelSession() {
        session?.let {
            stopping = true
            it.close()
        }
    }

    @Deprecated("Used with API levels before 33")
    override fun onBackPressed() = handleBack()

    private fun handleBack() {
        when {
            menu.visibility == View.VISIBLE -> setMenu(false)
            streaming -> stopSession("Transmisión detenida.")
            else -> finish()
        }
    }

    private fun button(label: String, action: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        textSize = 15f
        setTextColor(Color.WHITE)
        background = rounded(Color.rgb(35, 62, 77), 12)
        layoutParams = LinearLayout.LayoutParams(dp(232), dp(48)).apply { topMargin = dp(8) }
        setOnClickListener { action() }
    }

    private fun text(value: String, size: Float, bold: Boolean = false) = TextView(this).apply {
        text = value
        textSize = size
        gravity = Gravity.CENTER
        setTextColor(Color.WHITE)
        if (bold) setTypeface(Typeface.DEFAULT, Typeface.BOLD)
    }

    private fun rounded(color: Int, radius: Int) = GradientDrawable().apply {
        setColor(color)
        cornerRadius = dp(radius).toFloat()
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()
}
