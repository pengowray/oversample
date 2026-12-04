package com.oversample.app

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.util.concurrent.Executors
import java.util.function.Consumer

private const val TAG = "GeolocationPlugin"
private const val LOCATION_PERMISSION_REQUEST_CODE = 9010
private const val LOCATION_TIMEOUT_MS = 10_000L

@TauriPlugin
class GeolocationPlugin(private val activity: Activity) : Plugin(activity) {

    private var pendingPermissionInvoke: Invoke? = null
    private val handler = Handler(Looper.getMainLooper())

    override fun load(webView: android.webkit.WebView) {
        super.load(webView)
        Log.i(TAG, "GeolocationPlugin loaded")
    }

    @Command
    fun getDeviceModel(invoke: Invoke) {
        val result = JSObject()
        result.put("manufacturer", Build.MANUFACTURER)
        result.put("model", Build.MODEL)
        invoke.resolve(result)
    }

    @Command
    fun getCurrentLocation(invoke: Invoke) {
        if (!hasLocationPermission()) {
            pendingPermissionInvoke = invoke
            requestLocationPermission()
            return
        }
        doGetCurrentLocation(invoke)
    }

    fun handlePermissionResult(requestCode: Int, grantResults: IntArray) {
        if (requestCode != LOCATION_PERMISSION_REQUEST_CODE) return
        val invoke = pendingPermissionInvoke ?: return
        pendingPermissionInvoke = null

        // Precise or approximate: on Android 12+ the user can grant approximate
        // location only, which denies FINE and grants COARSE.
        if (grantResults.any { it == PackageManager.PERMISSION_GRANTED }) {
            doGetCurrentLocation(invoke)
        } else {
            val result = JSObject()
            result.put("error", "permission_denied")
            invoke.resolve(result)
        }
    }

    private fun granted(permission: String): Boolean =
        ContextCompat.checkSelfPermission(activity, permission) == PackageManager.PERMISSION_GRANTED

    private fun hasPreciseLocation(): Boolean = granted(Manifest.permission.ACCESS_FINE_LOCATION)

    // Approximate location is enough to tag a recording; Android then reports
    // a position accurate to about 3 km, and the accuracy field says so.
    private fun hasLocationPermission(): Boolean =
        hasPreciseLocation() || granted(Manifest.permission.ACCESS_COARSE_LOCATION)

    private fun lastKnown(locationManager: LocationManager, provider: String): Location? =
        try {
            locationManager.getLastKnownLocation(provider)
        } catch (e: SecurityException) {
            Log.w(TAG, "SecurityException reading last known $provider location", e)
            null
        }

    // The GPS provider needs precise location, so it is skipped without it.
    private fun lastKnownAny(locationManager: LocationManager, precise: Boolean): Location? =
        (if (precise) lastKnown(locationManager, LocationManager.GPS_PROVIDER) else null)
            ?: lastKnown(locationManager, LocationManager.NETWORK_PROVIDER)

    private fun requestLocationPermission() {
        ActivityCompat.requestPermissions(
            activity,
            arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION),
            LOCATION_PERMISSION_REQUEST_CODE
        )
    }

    private fun doGetCurrentLocation(invoke: Invoke) {
        val locationManager = activity.getSystemService(Context.LOCATION_SERVICE) as? LocationManager
        if (locationManager == null) {
            val result = JSObject()
            result.put("error", "no_location_service")
            invoke.resolve(result)
            return
        }

        val precise = hasPreciseLocation()
        val useGps = precise && locationManager.isProviderEnabled(LocationManager.GPS_PROVIDER)
        val hasNetwork = locationManager.isProviderEnabled(LocationManager.NETWORK_PROVIDER)
        if (!useGps && !hasNetwork) {
            val result = JSObject()
            result.put("error", "location_disabled")
            invoke.resolve(result)
            return
        }

        // Try last known location first (fast path)
        val best = pickBestLocation(
            if (precise) lastKnown(locationManager, LocationManager.GPS_PROVIDER) else null,
            lastKnown(locationManager, LocationManager.NETWORK_PROVIDER)
        )
        if (best != null && best.time > System.currentTimeMillis() - 120_000) {
            // Recent enough (< 2 minutes old)
            invoke.resolve(locationToJSObject(best))
            return
        }

        // Request a fresh location fix
        val provider = if (useGps) LocationManager.GPS_PROVIDER else LocationManager.NETWORK_PROVIDER

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            // API 30+: use getCurrentLocation with CancellationSignal
            try {
                val cancellationSignal = CancellationSignal()
                handler.postDelayed({
                    cancellationSignal.cancel()
                }, LOCATION_TIMEOUT_MS)

                val executor = Executors.newSingleThreadExecutor()
                locationManager.getCurrentLocation(
                    provider,
                    cancellationSignal,
                    executor,
                    Consumer<Location?> { location ->
                        if (location != null) {
                            invoke.resolve(locationToJSObject(location))
                        } else {
                            // getCurrentLocation returned null — try last known as fallback
                            val fallback = lastKnownAny(locationManager, precise)

                            if (fallback != null) {
                                invoke.resolve(locationToJSObject(fallback))
                            } else {
                                val result = JSObject()
                                result.put("error", "timeout")
                                invoke.resolve(result)
                            }
                        }
                    }
                )
            } catch (e: SecurityException) {
                val result = JSObject()
                result.put("error", "permission_denied")
                invoke.resolve(result)
            }
        } else {
            // API 26-29: use requestSingleUpdate
            try {
                var resolved = false
                val listener = object : LocationListener {
                    override fun onLocationChanged(location: Location) {
                        if (!resolved) {
                            resolved = true
                            locationManager.removeUpdates(this)
                            invoke.resolve(locationToJSObject(location))
                        }
                    }
                    @Deprecated("Deprecated in API")
                    override fun onStatusChanged(provider: String?, status: Int, extras: Bundle?) {}
                    override fun onProviderEnabled(provider: String) {}
                    override fun onProviderDisabled(provider: String) {}
                }

                locationManager.requestSingleUpdate(provider, listener, Looper.getMainLooper())

                // Timeout fallback
                handler.postDelayed({
                    if (!resolved) {
                        resolved = true
                        locationManager.removeUpdates(listener)
                        val fallback = lastKnownAny(locationManager, precise)

                        if (fallback != null) {
                            invoke.resolve(locationToJSObject(fallback))
                        } else {
                            val result = JSObject()
                            result.put("error", "timeout")
                            invoke.resolve(result)
                        }
                    }
                }, LOCATION_TIMEOUT_MS)
            } catch (e: SecurityException) {
                val result = JSObject()
                result.put("error", "permission_denied")
                invoke.resolve(result)
            }
        }
    }

    private fun pickBestLocation(a: Location?, b: Location?): Location? {
        if (a == null) return b
        if (b == null) return a
        // Prefer more recent, then more accurate
        return if (a.time >= b.time - 30_000 && a.accuracy <= b.accuracy) a else b
    }

    @Command
    fun getWifiSsid(invoke: Invoke) {
        val result = JSObject()
        // False on devices with no WiFi hardware; the app then turns privacy zones off.
        val supported = activity.packageManager.hasSystemFeature(PackageManager.FEATURE_WIFI)
        result.put("supported", supported)
        // Android hides the network name from apps without precise location.
        result.put("preciseLocation", hasPreciseLocation())
        if (!supported) {
            result.put("ssid", org.json.JSONObject.NULL)
            invoke.resolve(result)
            return
        }
        try {
            val wifiManager = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
            if (wifiManager == null) {
                result.put("ssid", org.json.JSONObject.NULL)
                invoke.resolve(result)
                return
            }
            @Suppress("DEPRECATION")
            val info = wifiManager.connectionInfo
            if (info == null || info.networkId == -1) {
                result.put("ssid", org.json.JSONObject.NULL)
                invoke.resolve(result)
                return
            }
            var ssid = info.ssid ?: ""
            // WifiInfo.getSSID() returns the SSID surrounded by double quotes
            if (ssid.startsWith("\"") && ssid.endsWith("\"")) {
                ssid = ssid.substring(1, ssid.length - 1)
            }
            // <unknown ssid> means location permission not granted or not connected
            if (ssid.isEmpty() || ssid == "<unknown ssid>") {
                result.put("ssid", org.json.JSONObject.NULL)
            } else {
                result.put("ssid", ssid)
            }
        } catch (e: Exception) {
            Log.w(TAG, "Failed to get WiFi SSID", e)
            result.put("ssid", org.json.JSONObject.NULL)
        }
        invoke.resolve(result)
    }

    private fun locationToJSObject(location: Location): JSObject {
        val result = JSObject()
        result.put("latitude", location.latitude)
        result.put("longitude", location.longitude)
        result.put("accuracy", location.accuracy.toDouble())
        result.put("hasAltitude", location.hasAltitude())
        if (location.hasAltitude()) {
            result.put("altitude", location.altitude)
        }
        return result
    }
}
