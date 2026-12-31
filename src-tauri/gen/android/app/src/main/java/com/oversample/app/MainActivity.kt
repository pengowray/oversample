package com.oversample.app

import android.os.Bundle
import android.util.Log
import androidx.activity.enableEdgeToEdge
import app.tauri.plugin.PluginManager

private const val TAG = "MainActivity"

class MainActivity : TauriActivity() {
  private var usbAudioPlugin: UsbAudioPlugin? = null
  private var mediaStorePlugin: MediaStorePlugin? = null
  private var geolocationPlugin: GeolocationPlugin? = null
  private var zoomPlugin: ZoomPlugin? = null
  private var audioServicePlugin: AudioServicePlugin? = null
  private var googleAuthPlugin: GoogleAuthPlugin? = null

  override fun onWebViewCreate(webView: android.webkit.WebView) {
    // Enable native pinch-to-zoom so users can zoom in to read text
    // and always have a way to zoom back out
    webView.settings.setSupportZoom(true)
    webView.settings.builtInZoomControls = true
    webView.settings.displayZoomControls = false // hide +/- buttons
    // Pass the WebView reference to the zoom plugin so the in-app
    // "reset zoom" button can call webView.zoomBy() on the UI thread.
    zoomPlugin?.setWebView(webView)
    // Also hand it to the audio-service plugin so the notification "Stop"
    // action can push a stop into the WASM frontend (evaluateJavascript).
    audioServicePlugin?.setWebView(webView)
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    // Register plugins before super.onCreate (which initializes the WebView)
    val usbPlugin = UsbAudioPlugin(this)
    usbAudioPlugin = usbPlugin
    PluginManager.load(null, "usb-audio", usbPlugin, "{}")

    val msPlugin = MediaStorePlugin(this)
    mediaStorePlugin = msPlugin
    PluginManager.load(null, "media-store", msPlugin, "{}")

    val geoPlugin = GeolocationPlugin(this)
    geolocationPlugin = geoPlugin
    PluginManager.load(null, "geolocation", geoPlugin, "{}")

    val zPlugin = ZoomPlugin(this)
    zoomPlugin = zPlugin
    PluginManager.load(null, "zoom", zPlugin, "{}")

    val audioSvcPlugin = AudioServicePlugin(this)
    audioServicePlugin = audioSvcPlugin
    PluginManager.load(null, "audio-service", audioSvcPlugin, "{}")

    val gaPlugin = GoogleAuthPlugin(this)
    googleAuthPlugin = gaPlugin
    PluginManager.load(null, "google-auth", gaPlugin, "{}")

    PluginManager.load(null, "drive-uploads", DriveUploadsPlugin(this), "{}")

    super.onCreate(savedInstanceState)
    // Note: We do NOT override the WebChromeClient. The generated RustWebChromeClient
    // already handles RESOURCE_AUDIO_CAPTURE by requesting RECORD_AUDIO + MODIFY_AUDIO_SETTINGS
    // runtime permissions and granting/denying the WebView request based on the result.
  }

  override fun onWindowFocusChanged(hasFocus: Boolean) {
    super.onWindowFocusChanged(hasFocus)
    if (hasFocus) usbAudioPlugin?.windowHasFocus()
  }

  @Suppress("DEPRECATION")
  override fun onRequestPermissionsResult(
    requestCode: Int,
    permissions: Array<out String>,
    grantResults: IntArray
  ) {
    Log.i(TAG, "onRequestPermissionsResult: code=$requestCode, results=${grantResults.toList()}")
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    // Forward to plugins for permission handling
    usbAudioPlugin?.handlePermissionResult(requestCode, grantResults)
    mediaStorePlugin?.handlePermissionResult(requestCode, grantResults)
    geolocationPlugin?.handlePermissionResult(requestCode, grantResults)
    audioServicePlugin?.handlePermissionResult(requestCode, grantResults)
  }
}
