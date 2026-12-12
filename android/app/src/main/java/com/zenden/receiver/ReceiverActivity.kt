package com.zenden.receiver

import android.app.Activity
import android.graphics.Color
import android.graphics.Typeface
import android.os.Bundle
import android.view.Gravity
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView

class ReceiverActivity : Activity(), SurfaceHolder.Callback {
    private lateinit var video: SurfaceView
    private lateinit var start: Button
    private lateinit var stop: Button
    private lateinit var diagnostic: Button
    private lateinit var status: TextView
    private lateinit var pairing: TextView
    private lateinit var videoCover: View
    private var session: ReceiverSession? = null
    private var generation = 0
    private var surfaceReady = false
    private var stopping = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.rgb(15, 20, 28))
            setOnApplyWindowInsetsListener { view, insets ->
                val bars = insets.getInsets(WindowInsets.Type.systemBars())
                view.setPadding(bars.left + dp(20), bars.top + dp(16), bars.right + dp(20), bars.bottom + dp(12))
                insets
            }
        }
        content.addView(TextView(this).apply {
            text = "Zenden"
            textSize = 27f
            setTypeface(typeface, Typeface.BOLD)
            setTextColor(Color.WHITE)
        })
        status = TextView(this).apply {
            text = "Pantalla de Windows por USB"
            textSize = 15f
            setTextColor(Color.rgb(180, 197, 219))
            setPadding(0, dp(8), 0, dp(12))
        }
        content.addView(status)
        pairing = TextView(this).apply {
            visibility = View.GONE
            textSize = 16f
            setTypeface(Typeface.MONOSPACE)
            setTextColor(Color.WHITE)
            setTextIsSelectable(true)
            setPadding(0, 0, 0, dp(12))
        }
        content.addView(pairing)

        val preview = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        video = SurfaceView(this).apply { holder.addCallback(this@ReceiverActivity) }
        preview.addView(video, FrameLayout.LayoutParams(1, 1, Gravity.CENTER))
        videoCover = View(this).apply {
            setBackgroundColor(Color.BLACK)
            visibility = View.GONE
        }
        preview.addView(videoCover, FrameLayout.LayoutParams(-1, -1))
        preview.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            val availableWidth = right - left
            val availableHeight = bottom - top
            if (availableWidth > 0 && availableHeight > 0 && (availableWidth != oldRight - oldLeft || availableHeight != oldBottom - oldTop)) {
                val width = minOf(availableWidth, availableHeight * SyntheticProtocol.WIDTH / SyntheticProtocol.HEIGHT)
                val height = width * SyntheticProtocol.HEIGHT / SyntheticProtocol.WIDTH
                video.layoutParams = FrameLayout.LayoutParams(width, height, Gravity.CENTER)
            }
        }
        content.addView(preview, LinearLayout.LayoutParams(-1, 0, 1f))

        val actions = LinearLayout(this).apply { setPadding(0, dp(12), 0, 0) }
        start = Button(this).apply {
            text = "Iniciar por USB"
            isEnabled = false
            setOnClickListener { startSession(usb = true) }
        }
        stop = Button(this).apply {
            text = "Detener"
            isEnabled = false
            setOnClickListener { stopSession("Receptor detenido") }
        }
        diagnostic = Button(this).apply {
            text = "Probar patrón"
            isEnabled = false
            setOnClickListener { startSession(usb = false) }
        }
        actions.addView(start, LinearLayout.LayoutParams(0, -2, 1f))
        actions.addView(stop, LinearLayout.LayoutParams(0, -2, 1f))
        content.addView(actions)
        content.addView(diagnostic)
        setContentView(content)
        content.requestApplyInsets()
    }

    private fun startSession(usb: Boolean) {
        if (!surfaceReady || session != null) return
        val token = ++generation
        val key = if (usb) AndroidUsbProtocol.newKey() else null
        if (key != null) {
            pairing.text = "Código de enlace\n" + key.joinToString("") { "%02x".format(it.toInt() and 0xff) }
            pairing.visibility = View.VISIBLE
        }
        videoCover.visibility = if (usb) View.VISIBLE else View.GONE
        val next = ReceiverSession(
            video.holder.surface,
            key,
            onStatus = { message -> runOnUiThread { if (generation == token && !stopping) status.text = message } },
            onVideoVisible = { visible ->
                runOnUiThread {
                    if (generation == token && !stopping) {
                        videoCover.visibility = if (visible) View.GONE else View.VISIBLE
                        pairing.visibility = if (visible) View.GONE else View.VISIBLE
                    }
                }
            },
            onFinished = {
                runOnUiThread {
                    if (generation == token) {
                        session = null
                        stopping = false
                        pairing.visibility = View.GONE
                        pairing.text = ""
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
        cancelSession()
        video.visibility = SurfaceView.INVISIBLE
        video.visibility = SurfaceView.VISIBLE
        status.text = message
        pairing.visibility = View.GONE
        pairing.text = ""
        updateButtons()
    }

    private fun updateButtons() {
        start.isEnabled = session == null && surfaceReady
        diagnostic.isEnabled = start.isEnabled
        stop.isEnabled = session != null && !stopping
    }

    override fun onStop() {
        if (session != null) stopSession("Receptor detenido")
        super.onStop()
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        surfaceReady = true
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

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()
}
