package com.zenden.receiver

import android.app.Activity
import android.content.Intent
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.media.projection.MediaProjectionManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.widget.PopupMenu
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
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
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import android.window.OnBackInvokedDispatcher

class ReceiverActivity : Activity(), SurfaceHolder.Callback {
    private enum class Mode { USB, WIFI, PATTERN, MANUAL }
    private var wifiPairing: WifiPairing? = null
    private var preparingWifi = false

    private lateinit var root: FrameLayout
    private lateinit var video: SurfaceView
    private lateinit var home: ScrollView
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
    private lateinit var streamInfo: TextView
    private lateinit var resolution: Button
    private var videoHeightPx = 0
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
            override fun onSingleTapConfirmed(event: MotionEvent): Boolean {
                if (streaming && menu.visibility != View.VISIBLE) {
                    val point = videoPoint(event.x, event.y)
                    if (point != null && !remoteGestures) session?.tap(point.first, point.second)
                    if (point != null && remoteGestures && event.downTime != contacts.forwardedDownTime) {
                        session?.contact(16, point.first, point.second)
                        session?.contact(20, point.first, point.second)
                    }
                }
                return true
            }
            override fun onLongPress(event: MotionEvent) {
                if (remoteGestures) contacts.longPress()
            }
            override fun onDoubleTap(event: MotionEvent): Boolean {
                if (streaming) {
                    ignoreContactSequence = true
                    cancelContacts()
                    setMenu(menu.visibility != View.VISIBLE)
                }
                return true
            }
        })
        touch = View(this).apply {
            visibility = View.GONE
            contentDescription = "Mostrar controles"
            setOnClickListener { if (streaming) setMenu(true) }
            setOnTouchListener { _, event ->
                if (event.actionMasked == MotionEvent.ACTION_DOWN) ignoreContactSequence = false
                gestures.onTouchEvent(event)
                if (remoteGestures && !ignoreContactSequence && menu.visibility != View.VISIBLE) sendContacts(event)
                true
            }
        }
        root.addView(touch, FrameLayout.LayoutParams(-1, -1))

        home = ScrollView(this).apply {
            isFillViewport = true
            isVerticalScrollBarEnabled = false
            setBackgroundColor(Palette.background)
        }
        root.addView(home, FrameLayout.LayoutParams(-1, -1))
        val holder = FrameLayout(this)
        home.addView(holder, FrameLayout.LayoutParams(-1, -2))
        val card = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            background = rounded(Palette.panel, 24, Palette.outline)
            setPadding(dp(20), dp(20), dp(20), dp(20))
        }
        holder.addView(card, FrameLayout.LayoutParams(-1, -2, Gravity.CENTER))
        holder.addOnLayoutChangeListener { _, left, _, right, _, _, _, _, _ ->
            val width = minOf(right - left, dp(420))
            if (width > 0 && card.layoutParams.width != width) {
                card.layoutParams = FrameLayout.LayoutParams(width, -2, Gravity.CENTER)
            }
        }

        val brand = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            orientation = LinearLayout.HORIZONTAL
        }
        val mark = text("Z", 24f, bold = true).apply {
            background = rounded(Palette.accent, 12)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        brand.addView(mark, LinearLayout.LayoutParams(dp(43), dp(43)))
        brand.addView(text("Zenden", 30f, bold = true), LinearLayout.LayoutParams(-2, -2).apply {
            marginStart = dp(11)
        })
        card.addView(brand)
        status = text("Conecta el teléfono al PC por USB y abre Zenden en Windows.", 16f).apply {
            setTextColor(Palette.muted)
            setPadding(dp(8), dp(17), dp(8), dp(19))
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        card.addView(status)
        pairing = text("", 16f).apply {
            visibility = View.GONE
            setTypeface(Typeface.MONOSPACE)
            setTextIsSelectable(true)
        }
        card.addView(pairing)
        share = actionTile("Compartir teléfono", R.drawable.tile_phone, 0xff5d36ad.toInt()) {
            if (sharing || PhoneShareService.active) {
                stopService(Intent(this, PhoneShareService::class.java))
                pairing.text = ""
                pairing.visibility = View.GONE
            } else {
                connectionMenu(share) { wifi ->
                    if (wifi) prepareWifi { requestProjection() }
                    else { wifiPairing = null; requestProjection() }
                }
            }
        }
        listen = actionTile("Compartir PC", R.drawable.tile_pc, 0xff343e83.toInt()) {
            connectionMenu(listen) { wifi ->
                if (wifi) prepareWifi { switchMode(Mode.WIFI) }
                else { wifiPairing = null; switchMode(Mode.USB) }
            }
        }
        options = actionTile("Opciones", R.drawable.tile_options, 0xff4e345f.toInt()) {
            PopupMenu(this, options).apply {
                if (session != null) menu.add("Desconectar").setOnMenuItemClickListener {
                    stopSession("Desconectado."); true
                }
                menu.add("Probar patrón").setOnMenuItemClickListener { switchMode(Mode.PATTERN); true }
                menu.add("Enlace manual USB").setOnMenuItemClickListener { switchMode(Mode.MANUAL); true }
            }.show()
        }
        val actions = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        listOf(share, listen, options).forEachIndexed { index, tile ->
            actions.addView(tile, LinearLayout.LayoutParams(0, dp(108), 1f).apply {
                if (index > 0) marginStart = dp(8)
            })
        }
        actions.addOnLayoutChangeListener { _, left, _, right, _, _, _, _, _ ->
            val width = (right - left - dp(16)) / 3
            if (width > 0 && share.layoutParams.height != width) {
                for (tile in listOf(share, listen, options)) {
                    tile.layoutParams = tile.layoutParams.apply { height = width }
                }
            }
        }
        card.addView(actions)

        menu = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            background = rounded(Palette.panel, 20, Palette.outline)
            visibility = View.GONE
        }
        root.addView(menu, FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM))
        streamInfo = text("Controles de pantalla", 18f, bold = true)
        menu.addView(streamInfo)
        scale = button("Rellenar pantalla") {
            fill = !fill
            scale.text = if (fill) "Ajustar imagen" else "Rellenar pantalla"
            layoutVideo()
        }
        resolution = button("Resolución") {
            session?.resolution(nextHeight(videoHeightPx))
        }
        val controls = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        controls.addView(scale, LinearLayout.LayoutParams(0, -2, 1f))
        controls.addView(resolution, LinearLayout.LayoutParams(0, -2, 1f).apply { marginStart = dp(8) })
        menu.addView(controls)
        menu.addView(button("Volver al vídeo") { setMenu(false) })
        menu.addView(button("Salir de la transmisión") {
            if (receivingWifi) {
                setMenu(false)
                session?.endVideo()
            } else {
                stopSession("Transmisión detenida.")
            }
        })

        root.setOnApplyWindowInsetsListener { _, insets ->
            val safe = insets.getInsetsIgnoringVisibility(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
            home.setPadding(safe.left + dp(20), safe.top + dp(16), safe.right + dp(20), safe.bottom + dp(16))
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

    private fun actionTile(title: String, icon: Int, color: Int, action: () -> Unit): Button =
        button(title, action = action).apply {
            textSize = 13f
            isAllCaps = false
            setPadding(dp(3), dp(8), dp(3), dp(8))
            setCompoundDrawablesWithIntrinsicBounds(0, icon, 0, 0)
            compoundDrawablePadding = dp(4)
            gravity = Gravity.CENTER
            background = android.graphics.drawable.RippleDrawable(
                android.content.res.ColorStateList.valueOf(0x36ffffff),
                rounded(color, 16, Palette.outline), null
            )
        }

    private fun connectionMenu(anchor: View, select: (Boolean) -> Unit) {
        PopupMenu(this, anchor).apply {
            menu.add("Wi-Fi local").setOnMenuItemClickListener { select(true); true }
            menu.add("USB").setOnMenuItemClickListener { select(false); true }
        }.show()
    }

    private fun prepareWifi(ready: () -> Unit) {
        if (preparingWifi) return
        preparingWifi = true
        status.text = "Preparando Wi-Fi…"
        Thread({
            val result = runCatching { WifiPairing.prepare(applicationContext) }
            runOnUiThread {
                preparingWifi = false
                if (!foreground || isFinishing || isDestroyed) return@runOnUiThread
                result.onSuccess {
                    wifiPairing = it
                    ready()
                }.onFailure { status.text = "Wi-Fi local no disponible. Conéctate a la misma red que el PC." }
            }
        }, "zenden-wifi-identity").start()
    }

    @Suppress("DEPRECATION")
    private fun requestProjection() {
        val manager = getSystemService(MediaProjectionManager::class.java)
        startActivityForResult(manager.createScreenCaptureIntent(), 41)
    }

    @Deprecated("Uses the MediaProjection system consent result")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != 41) return
        if (resultCode != RESULT_OK || data == null) { wifiPairing = null; return }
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
        val wifi = wifiPairing
        wifiPairing = null
        if(wifi != null) waitForWifi(wifi)
        PhoneShareService.pendingWifi = wifi
        val service = Intent(this, PhoneShareService::class.java).putExtra(PhoneShareService.CONSENT, data)
        try {
            startForegroundService(service)
        } catch (_: RuntimeException) {
            PhoneShareService.pendingWifi = null
            finishSharing()
            return
        }
        if (wifi == null) status.text = "En el PC, selecciona Android y pulsa Ver pantalla."
        updateButtons()
        updates.removeCallbacks(watchSharing)
        updates.post(watchSharing)
    }

    private fun finishSharing() {
        sharing = false
        listenOnOpen = true
        pairing.visibility = View.GONE
        pairing.text = ""
        status.text = "Pantalla compartida finalizada."
        updateButtons()
        startIfReady()
    }

    private var pendingMode: Mode? = null
    private var receivingWifi = false
    private var remoteGestures = false
    private var ignoreContactSequence = false
    private val expireContacts: Runnable = Runnable { contacts.expire(SystemClock.uptimeMillis()) }
    private val contacts: TouchGestures by lazy {
        val slop = android.view.ViewConfiguration.get(this).scaledTouchSlop.toFloat()
        TouchGestures(slop, object : TouchGestures.Output {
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
                if (::touch.isInitialized) touch.removeCallbacks(expireContacts)
            }
        })
    }
    private var remoteActions: Boolean
        get() = contacts.actions
        set(value) { contacts.actions = value }

    private fun videoPoint(x: Float, y: Float): Pair<Float, Float>? {
        if (video.width <= 0 || video.height <= 0 || x < video.left || x >= video.right ||
            y < video.top || y >= video.bottom) return null
        return Pair((x - video.left) / video.width, (y - video.top) / video.height)
    }

    private fun cancelContacts() = contacts.cancel()

    private fun sendContacts(event: MotionEvent): Boolean {
        if (!streaming || video.width == 0 || video.height == 0) return true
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
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP ->
                contacts.lift(pointers(), pointer.id, event.eventTime)
            MotionEvent.ACTION_CANCEL -> contacts.cancel()
        }
        return true
    }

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
        val wifi = if (mode == Mode.WIFI) wifiPairing else null
        if (mode == Mode.WIFI && wifi == null) return
        wifiPairing = null
        val key = if (mode == Mode.MANUAL) AndroidUsbProtocol.newKey() else null
        pairing.text = key?.joinToString("") { "%02x".format(it.toInt() and 0xff) }.orEmpty()
        pairing.visibility = if (key == null) View.GONE else View.VISIBLE
        if (wifi != null) waitForWifi(wifi) else status.text = "Preparando el receptor…"
        val next = ReceiverSession(
            video.holder.surface,
            key,
            if (mode == Mode.USB) cacheDir else null,
            wifi,
            onStatus = { message -> runOnUiThread { if (generation == token && !stopping) {
                status.text = message
                if (wifi != null && (message.startsWith("Conectado") || message.endsWith("expiró."))) {
                    pairing.visibility = View.GONE
                    pairing.text = ""
                }
            } } },
            onVideoSize = { width, height, interactive ->
                runOnUiThread {
                    if (generation == token && !stopping) {
                        streamInfo.text = "Vídeo · $width × $height"
                        videoHeightPx = height
                        resolution.visibility = if (interactive) View.VISIBLE else View.GONE
                        resolution.text = "Cambiar a ${nextHeight(height)}p"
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
            onGestures = { enabled -> runOnUiThread {
                if (generation == token && !stopping) {
                    remoteGestures = enabled
                    if (!enabled) {
                        cancelContacts()
                        remoteActions = false
                    }
                }
            } },
            onGestureActions = { runOnUiThread {
                if (generation == token && !stopping) remoteActions = true
            } },
            onFinished = {
                runOnUiThread {
                    if (generation == token) {
                        if (wifi != null) { pairing.text = ""; pairing.visibility = View.GONE }
                        val wasStopping = stopping
                        session = null
                        receivingWifi = false
                        remoteGestures = false
                        remoteActions = false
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
        receivingWifi = wifi != null
        if (receivingWifi) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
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
        if (!visible) cancelContacts()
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
            if (!receivingWifi || !foreground) window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            controller?.show(WindowInsets.Type.systemBars())
        }
    }

    /// The resolution button cycles 540p, 720p and, when this device decodes it, 1080p.
    private fun nextHeight(current: Int): Int = when (current) {
        AndroidUsbProtocol.LIGHT_HEIGHT -> AndroidUsbProtocol.HD_HEIGHT
        AndroidUsbProtocol.HD_HEIGHT ->
            if (session?.supportsFull == true) AndroidUsbProtocol.FULL_HEIGHT else AndroidUsbProtocol.LIGHT_HEIGHT
        else -> AndroidUsbProtocol.LIGHT_HEIGHT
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

    private fun waitForWifi(wifi: WifiPairing) {
        pairing.visibility = View.GONE
        status.text = "En el PC, cambia el botón de arriba a Wi-Fi y selecciona este dispositivo."
        wifi.confirm = { code, answer ->
            runOnUiThread {
                if (!foreground || isFinishing || isDestroyed) {
                    answer(false)
                    return@runOnUiThread
                }
                val prompt = android.app.AlertDialog.Builder(this)
                    .setTitle("¿Vincular con el PC?")
                    .setMessage("Compara este código con el que muestra Zenden en Windows. Acepta solo si coinciden.\n\n$code")
                    .setNegativeButton("Rechazar") { _, _ -> answer(false) }
                    .setPositiveButton("Vincular") { _, _ -> answer(true) }
                    .setOnCancelListener { answer(false) }
                    .create()
                prompt.show()
                updates.postDelayed({
                    if (prompt.isShowing) {
                        answer(false)
                        prompt.dismiss()
                    }
                }, 29_000)
            }
        }
    }

    private fun updateButtons() {
        listen.text = "Compartir PC"
        listen.isEnabled = surfaceReady && !stopping && !sharing
        options.isEnabled = surfaceReady && !stopping && !sharing
        share.isEnabled = !stopping
        share.text = if (sharing) "Detener pantalla compartida" else "Compartir teléfono"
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

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        cancelContacts()
        // Rotation relays out the preview while retaining its Surface and USB session.
        root.requestLayout()
        root.post { layoutVideo() }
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

    private fun button(label: String, primary: Boolean = false, action: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        textSize = 15f
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        setTextColor(ColorStateList(
            arrayOf(intArrayOf(-android.R.attr.state_enabled), intArrayOf()),
            intArrayOf(Palette.muted, Palette.text),
        ))
        background = RippleDrawable(
            ColorStateList.valueOf(Palette.ripple),
            rounded(if (primary) Palette.accent else Palette.button, 12, if (primary) null else Palette.outline),
            null,
        )
        layoutParams = LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(8) }
        minimumHeight = dp(48)
        setPadding(dp(12), dp(8), dp(12), dp(8))
        setOnClickListener { action() }
    }

    private fun text(value: String, size: Float, bold: Boolean = false) = TextView(this).apply {
        text = value
        textSize = size
        gravity = Gravity.CENTER
        setTextColor(Palette.text)
        if (bold) setTypeface(Typeface.DEFAULT, Typeface.BOLD)
    }

    private fun rounded(color: Int, radius: Int, stroke: Int? = null) = GradientDrawable().apply {
        setColor(color)
        cornerRadius = dp(radius).toFloat()
        if (stroke != null) setStroke(dp(1), stroke)
    }

    private object Palette {
        val background = 0xff171326.toInt()
        val panel = 0xff211a31.toInt()
        val button = 0xff332744.toInt()
        val outline = 0xff493859.toInt()
        val accent = 0xff8650e8.toInt()
        val text = 0xfff8f6fb.toInt()
        val muted = 0xffc9bfd1.toInt()
        val ripple = 0x33f8f6fb
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

}
