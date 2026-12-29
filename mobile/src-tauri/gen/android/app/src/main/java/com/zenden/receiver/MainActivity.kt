package com.zenden.receiver

import android.content.res.Configuration
import android.os.Bundle
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  private var receiver: Receiver? = null
  private var started = false

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    window.attributes = window.attributes.apply {
      layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
    }
    super.onCreate(savedInstanceState)
  }

  override fun onWebViewCreate(webView: WebView) {
    val created = Receiver(this, webView)
    receiver = created
    if (started) created.onStart()
    // Registered after the WebView's own callback, so it runs first.
    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        if (created.back()) return
        isEnabled = false
        onBackPressedDispatcher.onBackPressed()
        isEnabled = true
      }
    })
  }

  override fun onStart() {
    super.onStart()
    started = true
    receiver?.onStart()
  }

  override fun onStop() {
    started = false
    receiver?.onStop()
    super.onStop()
  }

  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    receiver?.relayout()
  }
}
