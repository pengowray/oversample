// SPDX-License-Identifier: MIT OR Apache-2.0
//
// USB permission and device enumeration patterns derived from
// batgizmo (UsbService.kt) — Copyright (c) 2025 John Mears, MIT License
// https://github.com/jmears63/batgizmo-app-public
//
// batgizmo's USB descriptor parsing draws on code from the Android Open Source
// Project (AOSP) — Copyright (C) 2017 The Android Open Source Project,
// Apache License 2.0. The descriptor parser in this file is an independent
// implementation but follows similar architectural patterns.

package com.oversample.app

import android.Manifest
import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.oversample.app.usb.PermissionQuestions
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder

private const val TAG = "UsbAudioPlugin"
private const val ACTION_USB_PERMISSION = "com.batmonic.app.USB_PERMISSION"
private const val EXTRA_DEVICE_NAME = "deviceName"

// USB Audio Class constants
private const val USB_CLASS_AUDIO = 1
private const val USB_SUBCLASS_AUDIOCONTROL = 1
private const val USB_SUBCLASS_AUDIOSTREAMING = 2

// CS_INTERFACE descriptor subtypes (Audio Class)
private const val UAC_HEADER = 0x01
private const val UAC1_FORMAT_TYPE = 0x02
// Under audio control (same value as FORMAT_TYPE, which is under audio streaming).
private const val UAC_INPUT_TERMINAL = 0x02
private const val UAC2_CLOCK_SOURCE = 0x0A

// USB descriptor types
private const val DESC_TYPE_CONFIGURATION = 2
private const val DESC_TYPE_INTERFACE = 4
private const val DESC_TYPE_ENDPOINT = 5
private const val DESC_TYPE_CS_INTERFACE = 0x24
private const val DESC_TYPE_CS_ENDPOINT = 0x25

// Control transfer constants
private const val DEVICE_TO_HOST_CLASS_INTERFACE = 0xA1
private const val HOST_TO_DEVICE_CLASS_INTERFACE = 0x21
private const val HOST_TO_DEVICE_CLASS_ENDPOINT = 0x22
private const val GET_CUR = 0x01
private const val SET_CUR = 0x01
private const val GET_RANGE = 0x02
private const val USB_DIR_OUT_STANDARD_INTERFACE = 0x01
private const val USB_REQUEST_SET_INTERFACE = 11
private const val DEVICE_TO_HOST_CLASS_ENDPOINT = 0xA2

// Standard GET_DESCRIPTOR(string), read straight from the device.
private const val DEVICE_TO_HOST_STANDARD_DEVICE = 0x80
private const val USB_REQUEST_GET_DESCRIPTOR = 6
private const val DESC_TYPE_STRING = 3
private const val LANG_EN_US = 0x0409
private const val STRING_TIMEOUT_MS = 100
// The most channel names read from one device.
private const val MAX_CHANNEL_NAMES = 32

// Known device vendors
private const val VENDOR_WILDLIFE_ACOUSTICS = 0x2926 // Wildlife Acoustics, Inc.
private const val VENDOR_TASCAM = 0x0644
private const val PRODUCT_PORTACAPTURE_X8 = 0x8074

// The input report of an X8 on the patched firmware (batchi-tascam-oversample-colab
// HOMEBREW.md, "Channel names and an input report over USB"): vendor request 0x58,
// device to host, wValue 1. The reply starts with "X8" and the report version.
private const val DEVICE_TO_HOST_VENDOR_DEVICE = 0xC0
private const val X8_REQUEST_REPORT = 0x58
private const val X8_REPORT_MAX_LEN = 64
private const val X8_REPORT_TIMEOUT_MS = 200

// EMT2 quirks: Wildlife Acoustics Echo Meter Touch 2 sends oversized USB packets
// (771 bytes when descriptor declares 515) and sends frames sized for 288 kHz
// unless the sample rate is explicitly set via control transfer.
// See batgizmo UsbService.kt and nativeusb.cpp for reference.
private const val EMT2_MIN_PACKET_SIZE = 1024 // Safety margin above observed 771 bytes

@TauriPlugin
class UsbAudioPlugin(private val activity: Activity) : Plugin(activity) {

    private val usbQuestions = PermissionQuestions<Invoke>(
        ask = ::askUsbPermission,
        answer = { invoke, deviceName, granted ->
            val result = JSObject()
            result.put("granted", granted)
            if (granted) result.put("deviceName", deviceName)
            invoke.resolve(result)
        },
        now = SystemClock::elapsedRealtime,
    )
    private var pendingAudioPermissionInvoke: Invoke? = null
    private var activeConnection: UsbDeviceConnection? = null
    private var activeDevice: UsbDevice? = null
    // Where the last device asked by getUsbDeviceInfo keeps its channel names: the
    // device, the first string index and the count. getUsbInputState reads them again.
    private var channelNamesDevice: String? = null
    private var channelNamesFirst: Int = 0
    private var channelNamesCount: Int = 0
    private var webViewRef: android.webkit.WebView? = null

    companion object {
        const val REQUEST_AUDIO_PERMISSION = 1001
    }

    /**
     * Detect Wildlife Acoustics Echo Meter Touch 2 devices.
     * These require special handling: forced sample rate setting and oversized packet buffers.
     */
    private fun isEmt2Device(device: UsbDevice): Boolean {
        val name = (device.productName ?: "").lowercase()
        return device.vendorId == VENDOR_WILDLIFE_ACOUSTICS ||
               name.contains("echo meter") || name.contains("emt2")
    }

    private val usbReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action != ACTION_USB_PERMISSION) return
            // With FLAG_IMMUTABLE the intent has only what askUsbPermission put in it,
            // without EXTRA_DEVICE and EXTRA_PERMISSION_GRANTED. So the answer comes
            // from UsbManager, as in batgizmo.
            val name = intent.getStringExtra(EXTRA_DEVICE_NAME) ?: return
            val usbManager = activity.getSystemService(Context.USB_SERVICE) as UsbManager
            val device = usbManager.deviceList[name]
            usbQuestions.answered(name, device != null && usbManager.hasPermission(device))
        }
    }

    // USB hotplug receiver — detects device attach/detach and emits events to frontend
    private val usbHotplugReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val device = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                intent.getParcelableExtra(UsbManager.EXTRA_DEVICE, UsbDevice::class.java)
            } else {
                @Suppress("DEPRECATION")
                intent.getParcelableExtra(UsbManager.EXTRA_DEVICE)
            }

            val isAudio = device?.let { dev ->
                (0 until dev.interfaceCount).any {
                    dev.getInterface(it).interfaceClass == USB_CLASS_AUDIO
                }
            } ?: false

            if (!isAudio) return

            val action = when (intent.action) {
                UsbManager.ACTION_USB_DEVICE_ATTACHED -> "attached"
                UsbManager.ACTION_USB_DEVICE_DETACHED -> "detached"
                else -> return
            }
            if (action == "detached") device?.let { usbQuestions.unplugged(it.deviceName) }
            val productName = device?.productName ?: "USB Audio"
            Log.i(TAG, "USB audio device $action: $productName")

            // Push the event straight to the frontend (window.__oversampleUsbHotplug),
            // reusing the AudioServicePlugin webView.evaluateJavascript pattern. No
            // latch/poll: each event is delivered on its own with a self-contained
            // payload, so fast detach+attach (or two-device) events aren't coalesced
            // and the event/name can't be spliced mid-read. (lows #35)
            val payload = JSObject().apply {
                put("event", action)
                put("product", productName)
                put("deviceName", device?.deviceName ?: "")
            }.toString()
            val wv = webViewRef
            if (wv != null) {
                wv.post {
                    wv.evaluateJavascript(
                        "window.__oversampleUsbHotplug && window.__oversampleUsbHotplug($payload)",
                        null,
                    )
                }
            }
        }
    }

    override fun load(webView: android.webkit.WebView) {
        super.load(webView)
        webViewRef = webView

        // Register USB permission receiver
        val permFilter = IntentFilter(ACTION_USB_PERMISSION)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            activity.registerReceiver(usbReceiver, permFilter, Context.RECEIVER_EXPORTED)
        } else {
            activity.registerReceiver(usbReceiver, permFilter)
        }

        // Register USB hotplug receiver
        val hotplugFilter = IntentFilter().apply {
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            activity.registerReceiver(usbHotplugReceiver, hotplugFilter, Context.RECEIVER_EXPORTED)
        } else {
            activity.registerReceiver(usbHotplugReceiver, hotplugFilter)
        }

        Log.i(TAG, "UsbAudioPlugin loaded")
    }

    /**
     * The app's window has the focus again, so no question is over it: MainActivity
     * calls this. Android can have closed its question about a USB device without an
     * answer ([PermissionQuestions.askAgain]). An answer comes at about the same time
     * as the focus, so it gets half a second.
     */
    fun windowHasFocus() {
        Handler(Looper.getMainLooper()).postDelayed({
            // Otherwise the next question can be on the screen, and the focus comes later.
            if (activity.hasWindowFocus()) usbQuestions.askAgain()
        }, 500)
    }

    /**
     * Request Android RECORD_AUDIO runtime permission. The frontend calls this
     * before opening any mic: the native (cpal) mic and the microphone
     * foreground service both need it and neither asks for it.
     */
    @Command
    fun requestAudioPermission(invoke: Invoke) {
        Log.i(TAG, "requestAudioPermission: checking RECORD_AUDIO")
        if (ContextCompat.checkSelfPermission(activity, Manifest.permission.RECORD_AUDIO)
            == PackageManager.PERMISSION_GRANTED) {
            Log.i(TAG, "requestAudioPermission: already granted")
            val result = JSObject()
            result.put("granted", true)
            invoke.resolve(result)
            return
        }

        Log.i(TAG, "requestAudioPermission: requesting from user")
        pendingAudioPermissionInvoke = invoke
        ActivityCompat.requestPermissions(
            activity,
            arrayOf(Manifest.permission.RECORD_AUDIO),
            REQUEST_AUDIO_PERMISSION
        )
    }

    /**
     * Called from MainActivity.onRequestPermissionsResult to resolve pending audio permission.
     */
    fun handlePermissionResult(requestCode: Int, grantResults: IntArray) {
        Log.i(TAG, "handlePermissionResult: code=$requestCode, results=${grantResults.toList()}")
        if (requestCode != REQUEST_AUDIO_PERMISSION) return
        val invoke = pendingAudioPermissionInvoke
        if (invoke == null) {
            Log.w(TAG, "handlePermissionResult: no pending invoke")
            return
        }
        pendingAudioPermissionInvoke = null

        val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
        Log.i(TAG, "handlePermissionResult: granted=$granted")
        val result = JSObject()
        result.put("granted", granted)
        invoke.resolve(result)
    }

    /**
     * List all connected USB devices with audio class info.
     * Returns basic device info without requiring permission.
     */
    @Command
    fun listUsbDevices(invoke: Invoke) {
        val usbManager = activity.getSystemService(Context.USB_SERVICE) as UsbManager
        val deviceList = usbManager.deviceList
        val result = JSObject()
        val devicesArray = JSONArray()

        for ((_, device) in deviceList) {
            val devObj = JSONObject()
            devObj.put("deviceName", device.deviceName)
            devObj.put("vendorId", device.vendorId)
            devObj.put("productId", device.productId)
            devObj.put("productName", device.productName ?: "Unknown")
            devObj.put("manufacturerName", device.manufacturerName ?: "Unknown")
            devObj.put("deviceClass", device.deviceClass)
            devObj.put("hasPermission", usbManager.hasPermission(device))

            // Check if any interface is audio class
            var isAudioDevice = false
            for (i in 0 until device.interfaceCount) {
                val iface = device.getInterface(i)
                if (iface.interfaceClass == USB_CLASS_AUDIO) {
                    isAudioDevice = true
                    break
                }
            }
            devObj.put("isAudioDevice", isAudioDevice)

            devicesArray.put(devObj)
        }

        result.put("devices", devicesArray)
        invoke.resolve(result)
    }

    /**
     * Request USB permission for a device.
     * Takes deviceName as argument.
     */
    @Command
    fun requestUsbPermission(invoke: Invoke) {
        val args = invoke.parseArgs(RequestPermissionArgs::class.java)
        val usbManager = activity.getSystemService(Context.USB_SERVICE) as UsbManager
        val device = usbManager.deviceList[args.deviceName]

        if (device == null) {
            invoke.reject("Device not found: ${args.deviceName}")
            return
        }

        if (usbManager.hasPermission(device)) {
            val result = JSObject()
            result.put("granted", true)
            result.put("deviceName", device.deviceName)
            invoke.resolve(result)
            return
        }

        usbQuestions.request(device.deviceName, invoke)
    }

    /**
     * Shows Android's question whether the app may use the device. Returns the answer
     * instead when it is known without the question.
     */
    private fun askUsbPermission(deviceName: String): Boolean? {
        val usbManager = activity.getSystemService(Context.USB_SERVICE) as UsbManager
        val device = usbManager.deviceList[deviceName] ?: return false
        if (usbManager.hasPermission(device)) return true

        val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            PendingIntent.FLAG_IMMUTABLE
        } else {
            0
        }
        // The request code makes one PendingIntent for each device: with the same code,
        // the first device's name would be in the answers about all of them.
        val permissionIntent = PendingIntent.getBroadcast(
            activity,
            device.deviceId,
            Intent(ACTION_USB_PERMISSION)
                .setPackage(activity.packageName)
                .putExtra(EXTRA_DEVICE_NAME, deviceName),
            flags,
        )
        usbManager.requestPermission(device, permissionIntent)
        return null
    }

    /**
     * Get detailed audio info for a USB device by parsing its raw descriptors.
     * Requires permission. Returns supported sample rates, channels, bit depth, UAC version.
     */
    @Command
    fun getUsbDeviceInfo(invoke: Invoke) {
        val args = invoke.parseArgs(DeviceNameArgs::class.java)
        val usbManager = activity.getSystemService(Context.USB_SERVICE) as UsbManager
        val device = usbManager.deviceList[args.deviceName]

        if (device == null) {
            invoke.reject("Device not found: ${args.deviceName}")
            return
        }

        if (!usbManager.hasPermission(device)) {
            invoke.reject("No permission for device: ${args.deviceName}")
            return
        }

        val connection = usbManager.openDevice(device)
        if (connection == null) {
            invoke.reject("Failed to open device: ${args.deviceName}")
            return
        }

        try {
            // Claim all audio interfaces so we can read UAC2 clock source
            for (i in 0 until device.interfaceCount) {
                val iface = device.getInterface(i)
                if (iface.interfaceClass == USB_CLASS_AUDIO) {
                    connection.claimInterface(iface, true)
                }
            }

            val rawDescriptors = connection.rawDescriptors
            val audioInfo = parseAudioDescriptors(rawDescriptors, connection)

            val result = JSObject()
            result.put("deviceName", device.deviceName)
            result.put("vendorId", device.vendorId)
            result.put("productId", device.productId)
            result.put("productName", device.productName ?: "Unknown")
            result.put("manufacturerName", device.manufacturerName ?: "Unknown")
            result.put("uacVersion", audioInfo.uacVersion)
            result.put("fileDescriptor", connection.fileDescriptor)

            val ratesArray = JSONArray()
            for (rate in audioInfo.sampleRates) {
                ratesArray.put(rate)
            }
            result.put("sampleRates", ratesArray)

            val endpointsArray = JSONArray()
            for (ep in audioInfo.endpoints) {
                val epObj = JSONObject()
                epObj.put("address", ep.address)
                epObj.put("maxPacketSize", ep.maxPacketSize)
                epObj.put("channels", ep.channels)
                epObj.put("bitResolution", ep.bitResolution)
                epObj.put("subslotSize", ep.subslotSize)
                epObj.put("isFloat", ep.isFloat)
                epObj.put("sampleRate", ep.sampleRate)
                epObj.put("sampleRateSettable", ep.sampleRateSettable)
                epObj.put("interfaceNumber", ep.interfaceNumber)
                epObj.put("alternateSetting", ep.alternateSetting)
                epObj.put("interval", ep.interval)
                endpointsArray.put(epObj)
            }
            result.put("endpoints", endpointsArray)

            // Names of the channels of the widest input setting. When a read fails,
            // channelNames is empty and the call still succeeds.
            val channelNames = JSONArray()
            channelNamesDevice = null
            try {
                val range = channelNamesRange(audioInfo.endpoints)
                if (range != null) {
                    val names = readChannelNames(connection, range.first, range.second)
                    for (name in names) channelNames.put(name)
                    if (names.isNotEmpty()) {
                        channelNamesDevice = device.deviceName
                        channelNamesFirst = range.first
                        channelNamesCount = range.second
                    }
                }
            } catch (e: Exception) {
                Log.w(TAG, "Channel names not read: ${e.message}")
            }
            result.put("channelNames", channelNames)

            if (device.vendorId == VENDOR_TASCAM && device.productId == PRODUCT_PORTACAPTURE_X8) {
                try {
                    readX8Report(connection)?.let { result.put("x8Report", it) }
                } catch (e: Exception) {
                    Log.w(TAG, "X8 input report not read: ${e.message}")
                }
            }

            // EMT2 detection for frontend display
            val emt2 = isEmt2Device(device)
            result.put("isEmt2", emt2)
            if (emt2) {
                Log.i(TAG, "EMT2 device detected in getUsbDeviceInfo: ${device.productName}")
                result.put("emt2OversizedPackets", true)
                result.put("emt2Notes", "Wildlife Acoustics EMT2: may send oversized USB packets; " +
                        "sample rate must be explicitly set to avoid 288 kHz frame size quirk")
            }

            invoke.resolve(result)
        } catch (e: Exception) {
            Log.e(TAG, "Error parsing USB descriptors", e)
            invoke.reject("Error parsing USB descriptors: ${e.message}")
        } finally {
            // Release interfaces but keep connection open (fd may be used later)
            for (i in 0 until device.interfaceCount) {
                val iface = device.getInterface(i)
                if (iface.interfaceClass == USB_CLASS_AUDIO) {
                    connection.releaseInterface(iface)
                }
            }
            connection.close()
        }
    }

    /**
     * Read a device's channel names and, on a Portacapture X8, its input report again.
     * They change when the user changes an input's source or phantom power on the
     * device. Only control requests to the device are sent, and no interface is claimed,
     * so this is safe while the device is streaming: the open stream's connection is
     * used then. Call it only for a device that gave names or a report to
     * getUsbDeviceInfo. channelNames is empty and x8Report absent when a read fails.
     */
    @Command
    fun getUsbInputState(invoke: Invoke) {
        val args = invoke.parseArgs(DeviceNameArgs::class.java)
        val usbManager = activity.getSystemService(Context.USB_SERVICE) as UsbManager
        val device = usbManager.deviceList[args.deviceName]

        if (device == null) {
            invoke.reject("Device not found: ${args.deviceName}")
            return
        }

        if (!usbManager.hasPermission(device)) {
            invoke.reject("No permission for device: ${args.deviceName}")
            return
        }

        val streaming = activeConnection?.takeIf { activeDevice?.deviceName == device.deviceName }
        val connection = streaming ?: usbManager.openDevice(device)
        if (connection == null) {
            invoke.reject("Failed to open device: ${args.deviceName}")
            return
        }

        try {
            val result = JSObject()
            val channelNames = JSONArray()
            if (channelNamesDevice == device.deviceName && channelNamesCount > 0) {
                try {
                    for (name in readChannelNames(connection, channelNamesFirst, channelNamesCount)) {
                        channelNames.put(name)
                    }
                } catch (e: Exception) {
                    Log.w(TAG, "Channel names not read: ${e.message}")
                }
            }
            result.put("channelNames", channelNames)
            if (device.vendorId == VENDOR_TASCAM && device.productId == PRODUCT_PORTACAPTURE_X8) {
                try {
                    readX8Report(connection)?.let { result.put("x8Report", it) }
                } catch (e: Exception) {
                    Log.w(TAG, "X8 input report not read: ${e.message}")
                }
            }
            invoke.resolve(result)
        } catch (e: Exception) {
            invoke.reject("Error reading USB input state: ${e.message}")
        } finally {
            if (streaming == null) connection.close()
        }
    }

    /**
     * Open a USB audio device for isochronous streaming.
     * Claims the audio interface, sets the alternate setting,
     * configures the sample rate, and returns the fd + endpoint info.
     * The connection is kept open until closeUsbDevice is called.
     */
    @Command
    fun openUsbDevice(invoke: Invoke) {
        val args = invoke.parseArgs(OpenUsbDeviceArgs::class.java)
        val usbManager = activity.getSystemService(Context.USB_SERVICE) as UsbManager
        val device = usbManager.deviceList[args.deviceName]

        if (device == null) {
            invoke.reject("Device not found: ${args.deviceName}")
            return
        }

        if (!usbManager.hasPermission(device)) {
            invoke.reject("No permission for device: ${args.deviceName}")
            return
        }

        // Close any previous connection
        activeConnection?.close()
        activeConnection = null
        activeDevice = null

        val connection = usbManager.openDevice(device)
        if (connection == null) {
            invoke.reject("Failed to open device: ${args.deviceName}")
            return
        }

        try {
            // Claim all audio interfaces
            for (i in 0 until device.interfaceCount) {
                val iface = device.getInterface(i)
                if (iface.interfaceClass == USB_CLASS_AUDIO) {
                    connection.claimInterface(iface, true)
                }
            }

            // Parse descriptors to find the best endpoint
            val rawDescriptors = connection.rawDescriptors
            val audioInfo = parseAudioDescriptors(rawDescriptors, connection)

            if (audioInfo.endpoints.isEmpty()) {
                connection.close()
                invoke.reject("No audio input endpoints found")
                return
            }

            // Select the best endpoint for the requested sample rate
            val requestedRate = if (args.sampleRate > 0) args.sampleRate else 384000
            // A UAC2 device lists its rates in the clock's GET RANGE answer: take the requested
            // rate if it is listed, or else the highest listed rate below it. A device that
            // answers with no rates is left as before.
            val desiredRate = if (audioInfo.uacVersion == 2 && audioInfo.sampleRates.isNotEmpty()) {
                audioInfo.sampleRates.filter { it <= requestedRate }.maxOrNull()
                    ?: audioInfo.sampleRates.first()
            } else {
                requestedRate
            }
            val inputs = audioInfo.endpoints.filter { it.address and 0x80 != 0 }
            // The app chooses the setting for a device with more than 2 channels, for the
            // channels the user picked (oversample-core usb_alt.rs).
            val requested = if (args.alternateSetting >= 0) {
                inputs.firstOrNull {
                    it.interfaceNumber == args.interfaceNumber &&
                            it.alternateSetting == args.alternateSetting
                }
            } else {
                null
            }
            if (args.alternateSetting >= 0 && requested == null) {
                Log.w(TAG, "Requested iface=${args.interfaceNumber} alt=${args.alternateSetting} " +
                        "not found, using the plugin's own choice")
            }
            // Otherwise, a device with several input alternate settings streams a 2-channel
            // one if it has one, then a 1-channel one.
            // Among settings with the same channels and rate, the deepest samples win (a
            // device may offer 2-byte and 3-byte settings), within the user's max bit depth,
            // and PCM before float of the same size.
            val endpoint = requested ?: inputs
                .sortedWith(compareBy<AudioEndpointInfo>(
                    { channelRank(it.channels) },
                    { -it.sampleRate },
                    { if (args.maxBitDepth > 0 && sampleBits(it) > args.maxBitDepth) 1 else 0 },
                    { -sampleBits(it) },
                    { if (it.isFloat) 1 else 0 }
                ))
                .firstOrNull()
                ?: audioInfo.endpoints.first()

            Log.i(TAG, "Selected endpoint: addr=0x${endpoint.address.toString(16)} " +
                    "maxPkt=${endpoint.maxPacketSize} rate=${endpoint.sampleRate} " +
                    "ch=${endpoint.channels} bits=${endpoint.bitResolution} " +
                    "iface=${endpoint.interfaceNumber} alt=${endpoint.alternateSetting}")

            // Activate the correct alternate setting via the Android API.
            // This uses USBDEVFS_SETINTERFACE ioctl under the hood, which properly
            // updates the kernel's endpoint tables. A raw controlTransfer for
            // SET_INTERFACE does NOT always update the kernel state, causing
            // USBDEVFS_SUBMITURB to fail with ENOENT.
            val targetIface = findUsbInterface(device,
                endpoint.interfaceNumber, endpoint.alternateSetting)
            if (targetIface != null) {
                val ok = connection.setInterface(targetIface)
                Log.i(TAG, "setInterface(iface=${endpoint.interfaceNumber}, " +
                        "alt=${endpoint.alternateSetting}) result=$ok")
                if (!ok) {
                    Log.w(TAG, "setInterface failed — falling back to controlTransfer")
                    val setAltResult = connection.controlTransfer(
                        USB_DIR_OUT_STANDARD_INTERFACE,  // 0x01
                        USB_REQUEST_SET_INTERFACE,        // 11 (SET_INTERFACE)
                        endpoint.alternateSetting,
                        endpoint.interfaceNumber,
                        null, 0, 1000
                    )
                    Log.d(TAG, "controlTransfer SET_INTERFACE result=$setAltResult")
                }
            } else if (endpoint.alternateSetting > 0) {
                // UsbInterface object not found — fall back to controlTransfer
                Log.w(TAG, "UsbInterface not found for iface=${endpoint.interfaceNumber} " +
                        "alt=${endpoint.alternateSetting}, using controlTransfer fallback")
                val setAltResult = connection.controlTransfer(
                    USB_DIR_OUT_STANDARD_INTERFACE,
                    USB_REQUEST_SET_INTERFACE,
                    endpoint.alternateSetting,
                    endpoint.interfaceNumber,
                    null, 0, 1000
                )
                Log.d(TAG, "controlTransfer SET_INTERFACE result=$setAltResult")
            }

            // Set sample rate via control transfer.
            // EMT2 quirk: MUST always set the rate when sampleRateSettable is true,
            // even if only one rate is available. Without this, EMT2 sends data frames
            // sized for 288 kHz regardless of advertised rate.
            // See batgizmo UsbService.kt lines 1093-1103.
            val emt2 = isEmt2Device(device)
            val rateToSet = if (desiredRate > 0) desiredRate else endpoint.sampleRate
            val actualRate = if (endpoint.sampleRateSettable) {
                if (emt2) {
                    Log.i(TAG, "EMT2 detected: forcing sample rate set to $rateToSet " +
                            "(vendor=0x${device.vendorId.toString(16)}, product=${device.productName})")
                }
                setSampleRate(connection, audioInfo.uacVersion, endpoint, rateToSet)
            } else {
                endpoint.sampleRate
            }

            // EMT2 quirk: device sends oversized USB packets (observed 771 bytes when
            // descriptor declares 515). Inflate maxPacketSize so the Rust isochronous
            // loop allocates large enough per-frame buffers.
            val reportedMaxPacketSize = endpoint.maxPacketSize
            val adjustedMaxPacketSize = if (emt2 && reportedMaxPacketSize < EMT2_MIN_PACKET_SIZE) {
                Log.w(TAG, "EMT2: inflating maxPacketSize from $reportedMaxPacketSize to $EMT2_MIN_PACKET_SIZE")
                EMT2_MIN_PACKET_SIZE
            } else {
                reportedMaxPacketSize
            }

            // Keep connection open for streaming
            activeConnection = connection
            activeDevice = device

            val result = JSObject()
            result.put("fd", connection.fileDescriptor)
            result.put("endpointAddress", endpoint.address and 0x7F) // strip direction bit
            result.put("maxPacketSize", adjustedMaxPacketSize)
            result.put("sampleRate", actualRate)
            result.put("numChannels", endpoint.channels)
            result.put("bitResolution", endpoint.bitResolution)
            result.put("subslotSize", endpoint.subslotSize)
            result.put("isFloat", endpoint.isFloat)
            result.put("interfaceNumber", endpoint.interfaceNumber)
            result.put("alternateSetting", endpoint.alternateSetting)
            result.put("deviceName", device.deviceName)
            result.put("productName", device.productName ?: "Unknown")
            result.put("uacVersion", audioInfo.uacVersion)
            result.put("isEmt2", emt2)
            if (emt2) {
                result.put("emt2OversizedPackets", true)
                result.put("reportedMaxPacketSize", reportedMaxPacketSize)
            }
            invoke.resolve(result)

        } catch (e: Exception) {
            Log.e(TAG, "Error opening USB device", e)
            connection.close()
            invoke.reject("Error opening USB device: ${e.message}")
        }
    }

    /**
     * Close the active USB device connection.
     */
    @Command
    fun closeUsbDevice(invoke: Invoke) {
        try {
            activeDevice?.let { device ->
                activeConnection?.let { conn ->
                    for (i in 0 until device.interfaceCount) {
                        val iface = device.getInterface(i)
                        if (iface.interfaceClass == USB_CLASS_AUDIO) {
                            conn.releaseInterface(iface)
                        }
                    }
                    conn.close()
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "Error closing USB device: ${e.message}")
        }
        activeConnection = null
        activeDevice = null
        invoke.resolve(JSObject())
    }

    /**
     * Find the Android UsbInterface object matching a specific interface number
     * and alternate setting. Needed for connection.setInterface() which requires
     * the actual UsbInterface object, not just raw numbers.
     */
    private fun findUsbInterface(
        device: UsbDevice,
        interfaceNumber: Int,
        alternateSetting: Int
    ): android.hardware.usb.UsbInterface? {
        for (i in 0 until device.interfaceCount) {
            val iface = device.getInterface(i)
            if (iface.id == interfaceNumber && iface.alternateSetting == alternateSetting) {
                return iface
            }
        }
        return null
    }

    /**
     * Set the sample rate on a USB audio device.
     * UAC1: SET_CUR to endpoint with 3-byte LE rate.
     * UAC2: SET_CUR to clock source with 4-byte LE rate.
     */
    private fun setSampleRate(
        connection: UsbDeviceConnection,
        uacVersion: Int,
        endpoint: AudioEndpointInfo,
        desiredRate: Int
    ): Int {
        if (uacVersion == 2) {
            // UAC2: SET_CUR to clock source
            // We need the clock ID — try to read it again from descriptors
            val rawDesc = connection.rawDescriptors
            val clockId = findUac2ClockId(rawDesc)
            val control = findAudioControlInterface(rawDesc)
            if (clockId >= 0) {
                val buffer = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN)
                buffer.putInt(desiredRate)
                val data = buffer.array()
                val result = connection.controlTransfer(
                    HOST_TO_DEVICE_CLASS_INTERFACE,  // 0x21
                    SET_CUR,                          // 0x01
                    0x0100,                           // CS_SAM_FREQ_CONTROL << 8
                    (clockId shl 8) or control,       // clock ID, audio control interface
                    data, data.size, 1000
                )
                Log.i(TAG, "UAC2 SET_CUR rate=$desiredRate clockId=$clockId result=$result")
                if (result >= 0) {
                    // Verify the rate was set
                    try {
                        val actual = getUac2SampleRate(connection, clockId, control)
                        if (actual > 0) return actual
                    } catch (_: Exception) {}
                    return desiredRate
                }
            }
        } else {
            // UAC1: SET_CUR to endpoint
            val data = ByteArray(3)
            data[0] = (desiredRate and 0xFF).toByte()
            data[1] = ((desiredRate shr 8) and 0xFF).toByte()
            data[2] = ((desiredRate shr 16) and 0xFF).toByte()
            val epAddr = endpoint.address or 0x80  // ensure input direction bit
            val result = connection.controlTransfer(
                HOST_TO_DEVICE_CLASS_ENDPOINT,  // 0x22
                SET_CUR,                         // 0x01
                0x0100,                          // SAMPLING_FREQ_CONTROL << 8
                epAddr,                          // endpoint address with direction bit
                data, data.size, 500
            )
            Log.i(TAG, "UAC1 SET_CUR rate=$desiredRate ep=0x${epAddr.toString(16)} result=$result")
            if (result >= 0) {
                // Read back the actual rate to verify what the device accepted.
                // Important for EMT2 which may not honor the requested rate.
                // See batgizmo UsbService.kt setEndpointSamplingRate().
                val readBuf = ByteArray(3)
                val readResult = connection.controlTransfer(
                    DEVICE_TO_HOST_CLASS_ENDPOINT,  // 0xA2
                    GET_CUR,                         // 0x81 — but GET_CUR is 0x01 for UAC1
                    0x0100,                          // SAMPLING_FREQ_CONTROL << 8
                    epAddr,                          // endpoint address with direction bit
                    readBuf, readBuf.size, 500
                )
                if (readResult == 3) {
                    val actualRate = (readBuf[0].toInt() and 0xFF) or
                            ((readBuf[1].toInt() and 0xFF) shl 8) or
                            ((readBuf[2].toInt() and 0xFF) shl 16)
                    Log.i(TAG, "UAC1 GET_CUR actual rate=$actualRate Hz")
                    if (actualRate > 0) return actualRate
                } else {
                    Log.w(TAG, "UAC1 GET_CUR read-back failed (result=$readResult), assuming $desiredRate")
                }
                return desiredRate
            }
        }
        // Fallback to the endpoint's reported rate
        return endpoint.sampleRate
    }

    /** Find UAC2 clock source ID from raw descriptors. */
    private fun findUac2ClockId(raw: ByteArray): Int {
        var offset = 0
        while (offset < raw.size) {
            val bLength = raw[offset].toInt() and 0xFF
            if (bLength < 2 || offset + bLength > raw.size) break
            val bDescriptorType = raw[offset + 1].toInt() and 0xFF
            if (bDescriptorType == DESC_TYPE_CS_INTERFACE && bLength >= 8) {
                val bDescriptorSubtype = raw[offset + 2].toInt() and 0xFF
                if (bDescriptorSubtype == UAC2_CLOCK_SOURCE) {
                    val bClockId = raw[offset + 3].toInt() and 0xFF
                    val bmAttributes = raw[offset + 4].toInt() and 0xFF
                    val bmControls = raw[offset + 5].toInt() and 0xFF
                    if (bmAttributes and 0x03 != 0 && bmControls and 0x01 != 0) {
                        return bClockId
                    }
                }
            }
            offset += bLength
        }
        return -1
    }

    /**
     * Interface number of the audio control interface, which UAC2 requests to the clock source
     * name in wIndex's low byte. 0 when there is none (most single-function bat mics use 0).
     */
    private fun findAudioControlInterface(raw: ByteArray): Int {
        var offset = 0
        while (offset < raw.size) {
            val bLength = raw[offset].toInt() and 0xFF
            if (bLength < 2 || offset + bLength > raw.size) break
            if ((raw[offset + 1].toInt() and 0xFF) == DESC_TYPE_INTERFACE && bLength >= 9 &&
                (raw[offset + 5].toInt() and 0xFF) == USB_CLASS_AUDIO &&
                (raw[offset + 6].toInt() and 0xFF) == USB_SUBCLASS_AUDIOCONTROL
            ) {
                return raw[offset + 2].toInt() and 0xFF
            }
            offset += bLength
        }
        return 0
    }

    /** Order for choosing among input alternate settings: 2 channels, then 1, then more. */
    /** Bits each sample takes in a packet. */
    private fun sampleBits(endpoint: AudioEndpointInfo): Int = endpoint.subslotSize * 8

    private fun channelRank(channels: Int): Int = when (channels) {
        2 -> 0
        1 -> 1
        else -> 2 + channels
    }

    /**
     * The rates in a UAC2 clock's GET RANGE answer: a 2-byte count, then {min, max, res} as
     * 4-byte little-endian words. A sub-range with a resolution steps from min to max.
     */
    private fun getUac2SampleRates(connection: UsbDeviceConnection, clockId: Int, control: Int): List<Int> {
        val buffer = ByteArray(2 + 12 * 32)
        val n = connection.controlTransfer(
            DEVICE_TO_HOST_CLASS_INTERFACE,  // 0xA1
            GET_RANGE,                       // 0x02
            0x0100,                          // CS_SAM_FREQ_CONTROL << 8
            (clockId shl 8) or control,
            buffer, buffer.size, 1000
        )
        if (n < 14) return emptyList()
        val bb = ByteBuffer.wrap(buffer, 0, n).order(ByteOrder.LITTLE_ENDIAN)
        val count = bb.short.toInt() and 0xFFFF
        val rates = mutableSetOf<Int>()
        for (i in 0 until count) {
            if (bb.remaining() < 12) break
            val min = bb.int
            val max = bb.int
            val res = bb.int
            if (min <= 0 || max < min) continue
            if (res <= 0) {
                rates.add(min)
                rates.add(max)
            } else {
                var r = min
                var steps = 0
                while (r <= max && steps < 64) {
                    rates.add(r)
                    r += res
                    steps++
                }
            }
        }
        Log.i(TAG, "UAC2 GET_RANGE rates: ${rates.sorted()}")
        return rates.sorted()
    }

    // ── Raw descriptor parsing ───────────────────────────────────────────

    data class AudioEndpointInfo(
        val address: Int,
        val maxPacketSize: Int,
        val channels: Int,
        val bitResolution: Int,
        /** Bytes per sample in a packet (UAC1 bSubframeSize, UAC2 bSubSlotSize). */
        val subslotSize: Int,
        /** IEEE float samples (UAC1 wFormatTag 3, UAC2 bmFormats bit 2), not PCM. */
        val isFloat: Boolean,
        val sampleRate: Int,
        val sampleRateSettable: Boolean,
        val interfaceNumber: Int,
        val alternateSetting: Int,
        /** The endpoint's bInterval. */
        val interval: Int,
        /**
         * UAC2 iChannelNames for this setting's channels: the string index of the first
         * channel's name, the next channels at the next indices. 0 when it names none.
         */
        val channelNamesIndex: Int = 0
    )

    data class AudioDeviceInfo(
        val uacVersion: Int,  // 1 or 2
        val sampleRates: List<Int>,
        val endpoints: List<AudioEndpointInfo>
    )

    /**
     * Parse raw USB descriptors to find audio streaming interfaces and their capabilities.
     * Handles both UAC1 (sample rates in format descriptor) and UAC2 (clock source).
     */
    private fun parseAudioDescriptors(
        raw: ByteArray,
        connection: UsbDeviceConnection
    ): AudioDeviceInfo {
        var uacVersion = 0
        var uac2ClockId = -1
        var uac2ClockProgrammable = false
        val control = findAudioControlInterface(raw)
        val sampleRates = mutableSetOf<Int>()
        val endpoints = mutableListOf<AudioEndpointInfo>()

        // State for tracking current interface/format being parsed
        var currentInterfaceNumber = -1
        var currentAlternateSetting = 0
        var currentChannels = 1
        var currentBitResolution = 16
        var currentSubslotSize = 2
        var currentIsFloat = false
        var currentSampleRate = 0
        var foundAudioStreaming = false
        // Inside an audio control interface, where the class header and clock sources are.
        var inAudioControl = false
        var configurationsSeen = 0
        var expectingFormat = false
        var expectingEndpoint = false
        var isUac2Format = false
        var sampleRateSettable = false
        var lastEndpointAddress = 0
        var lastMaxPacketSize = 0
        var lastInterval = 0
        // Set by an input data endpoint, cleared once its class-specific descriptor records it, so
        // an output or feedback endpoint's class-specific descriptor records nothing.
        var inputEndpointPending = false
        // UAC2 Input Terminals by terminal ID: (iChannelNames, bNrChannels).
        val terminalChannelNames = mutableMapOf<Int, Pair<Int, Int>>()
        // iChannelNames for the streaming setting being parsed.
        var currentChannelNamesIndex = 0

        var offset = 0
        while (offset < raw.size) {
            val bLength = raw[offset].toInt() and 0xFF
            if (bLength < 2 || offset + bLength > raw.size) break

            val bDescriptorType = raw[offset + 1].toInt() and 0xFF

            when (bDescriptorType) {
                DESC_TYPE_CONFIGURATION -> {
                    // The raw descriptors list every configuration, but only the first
                    // (the one Android selects) is used. A later one, such as a UAC3
                    // configuration, must not change the version or add endpoints.
                    configurationsSeen++
                    if (configurationsSeen > 1) break
                }

                DESC_TYPE_INTERFACE -> {
                    if (bLength >= 9) {
                        val bInterfaceNumber = raw[offset + 2].toInt() and 0xFF
                        val bAlternateSetting = raw[offset + 3].toInt() and 0xFF
                        val bNumEndpoints = raw[offset + 4].toInt() and 0xFF
                        val bInterfaceClass = raw[offset + 5].toInt() and 0xFF
                        val bInterfaceSubClass = raw[offset + 6].toInt() and 0xFF

                        currentInterfaceNumber = bInterfaceNumber
                        currentAlternateSetting = bAlternateSetting
                        currentIsFloat = false
                        currentChannelNamesIndex = 0
                        inAudioControl = bInterfaceClass == USB_CLASS_AUDIO &&
                                bInterfaceSubClass == USB_SUBCLASS_AUDIOCONTROL

                        if (bInterfaceClass == USB_CLASS_AUDIO && bInterfaceSubClass == USB_SUBCLASS_AUDIOSTREAMING && bNumEndpoints > 0) {
                            foundAudioStreaming = true
                            expectingFormat = true
                            isUac2Format = false
                        } else {
                            foundAudioStreaming = false
                            expectingFormat = false
                        }
                        expectingEndpoint = false
                    }
                }

                DESC_TYPE_CS_INTERFACE -> {
                    if (bLength >= 3) {
                        val bDescriptorSubtype = raw[offset + 2].toInt() and 0xFF

                        // Class-specific AC header: bcdADC (little-endian, offsets 3-4) is
                        // 0x0100 for UAC1 and 0x0200 for UAC2. Subtype 0x01 also means
                        // AS_GENERAL inside a streaming interface, so check the interface.
                        if (inAudioControl && bDescriptorSubtype == UAC_HEADER && bLength >= 6) {
                            val bcdADC = (raw[offset + 3].toInt() and 0xFF) or
                                    ((raw[offset + 4].toInt() and 0xFF) shl 8)
                            if (bcdADC in 0x0200 until 0x0300) {
                                uacVersion = 2
                            } else if (uacVersion == 0) {
                                uacVersion = 1
                            }
                            Log.d(TAG, "UAC header bcdADC=0x${bcdADC.toString(16)} -> UAC$uacVersion")
                        }

                        // UAC2 Input Terminal (17 bytes): bTerminalID at 3, bNrChannels at 8,
                        // iChannelNames at 13. (A UAC1 Input Terminal is 12 bytes.)
                        if (inAudioControl && uacVersion == 2 &&
                            bDescriptorSubtype == UAC_INPUT_TERMINAL && bLength >= 17) {
                            val bTerminalId = raw[offset + 3].toInt() and 0xFF
                            val bNrChannels = raw[offset + 8].toInt() and 0xFF
                            // bmChannelConfig (9 to 12) not 0 gives some channels standard
                            // positions, and iChannelNames then names only the others, so
                            // the strings would not line up with the channel numbers.
                            val positions = (9..12).any { raw[offset + it].toInt() != 0 }
                            val iChannelNames = if (positions) 0 else raw[offset + 13].toInt() and 0xFF
                            terminalChannelNames[bTerminalId] = Pair(iChannelNames, bNrChannels)
                        }

                        // UAC2 Clock Source (subtype 0x0A)
                        if (inAudioControl && bDescriptorSubtype == UAC2_CLOCK_SOURCE && bLength >= 8) {
                            val bClockId = raw[offset + 3].toInt() and 0xFF
                            val bmAttributes = raw[offset + 4].toInt() and 0xFF
                            val bmControls = raw[offset + 5].toInt() and 0xFF
                            // bmAttributes==1: internal fixed clock, bmControls bit 0: freq readable
                            if (bmAttributes and 0x03 != 0 && bmControls and 0x01 != 0) {
                                uac2ClockId = bClockId
                                // bmControls bits 0-1: 3 when the host can set the frequency.
                                uac2ClockProgrammable = bmControls and 0x03 == 0x03
                                Log.d(TAG, "UAC2 clock source found: id=$bClockId")
                            }
                        }

                        // UAC1 AS General (subtype 0x01 under audio streaming)
                        if (foundAudioStreaming && bDescriptorSubtype == 0x01 && expectingFormat) {
                            if (bLength >= 7) {
                                // AS_GENERAL: check formatTag for PCM (1)
                                val wFormatTag = (raw[offset + 5].toInt() and 0xFF) or
                                        ((raw[offset + 6].toInt() and 0xFF) shl 8)
                                if (wFormatTag == 1) {
                                    // PCM format — continue to format type descriptor
                                    Log.d(TAG, "Audio streaming PCM format found")
                                }
                                // UAC1 wFormatTag 3: IEEE_FLOAT. (A UAC2 AS_GENERAL also
                                // matches here; its block below sets the flag instead.)
                                if (uacVersion != 2) currentIsFloat = wFormatTag == 3
                            }
                        }

                        // UAC1 Format Type I (subtype 0x02 under audio streaming)
                        if (foundAudioStreaming && bDescriptorSubtype == UAC1_FORMAT_TYPE && expectingFormat) {
                            if (bLength >= 8) {
                                val bFormatType = raw[offset + 3].toInt() and 0xFF
                                if (bFormatType == 1) {  // FORMAT_TYPE_I
                                    currentChannels = raw[offset + 4].toInt() and 0xFF
                                    currentSubslotSize = raw[offset + 5].toInt() and 0xFF
                                    currentBitResolution = raw[offset + 6].toInt() and 0xFF
                                    val bSamFreqType = raw[offset + 7].toInt() and 0xFF

                                    if (bSamFreqType == 0 && bLength >= 14) {
                                        // Continuous range: tLowerSamFreq, tUpperSamFreq (3 bytes each)
                                        val lower = read3ByteLE(raw, offset + 8)
                                        val upper = read3ByteLE(raw, offset + 11)
                                        Log.d(TAG, "UAC1 continuous rate: $lower - $upper Hz")
                                        sampleRates.add(lower)
                                        sampleRates.add(upper)
                                        // Add common rates in range
                                        for (r in intArrayOf(44100, 48000, 96000, 192000, 256000, 384000, 500000)) {
                                            if (r in lower..upper) sampleRates.add(r)
                                        }
                                        currentSampleRate = upper
                                    } else {
                                        // Discrete sample rates (3 bytes each)
                                        for (i in 0 until bSamFreqType) {
                                            val rateOffset = offset + 8 + (i * 3)
                                            if (rateOffset + 3 <= raw.size) {
                                                val rate = read3ByteLE(raw, rateOffset)
                                                sampleRates.add(rate)
                                                Log.d(TAG, "UAC1 discrete rate: $rate Hz")
                                                if (rate > currentSampleRate) {
                                                    currentSampleRate = rate
                                                }
                                            }
                                        }
                                    }
                                    expectingFormat = false
                                    expectingEndpoint = true
                                }
                            }
                        }

                        // UAC2 AS General (subtype 0x01 under audio streaming, UAC2)
                        if (foundAudioStreaming && uacVersion == 2 && bDescriptorSubtype == 0x01 && expectingFormat) {
                            // For UAC2, format type descriptor follows
                            isUac2Format = true
                            // UAC2 AS_GENERAL: bNrChannels at offset 10.
                            currentChannels = if (bLength >= 11) raw[offset + 10].toInt() and 0xFF else 1
                            // bmFormats (4 bytes from offset 6), bit 2: IEEE_FLOAT.
                            currentIsFloat = bLength >= 10 && (raw[offset + 6].toInt() and 0x04) != 0
                            // iChannelNames at offset 15. When 0, the terminal it links to
                            // (bTerminalLink, offset 3) may name the channels, but only if it
                            // has as many channels as this setting.
                            // As for the terminal: no names when bmChannelConfig (11 to 14)
                            // gives channels standard positions.
                            val asNames = if (bLength >= 16 && (11..14).all { raw[offset + it].toInt() == 0 })
                                raw[offset + 15].toInt() and 0xFF else 0
                            val linked = terminalChannelNames[raw[offset + 3].toInt() and 0xFF]
                            currentChannelNamesIndex = when {
                                asNames != 0 -> asNames
                                linked != null && linked.second == currentChannels -> linked.first
                                else -> 0
                            }
                        }

                        // UAC2 Format Type I (subtype 0x02 under audio streaming, UAC2)
                        if (foundAudioStreaming && uacVersion == 2 && bDescriptorSubtype == UAC1_FORMAT_TYPE && isUac2Format) {
                            if (bLength >= 6) {
                                val bFormatType = raw[offset + 3].toInt() and 0xFF
                                if (bFormatType == 1) {
                                    // UAC2 format type I: bSubSlotSize at offset+4, bBitResolution at offset+5
                                    currentBitResolution = raw[offset + 5].toInt() and 0xFF
                                    currentSubslotSize = raw[offset + 4].toInt() and 0xFF
                                    // The channel count came from AS_GENERAL above.

                                    // UAC2: sample rate comes from clock source, not format descriptor
                                    if (uac2ClockId >= 0) {
                                        try {
                                            val rate = getUac2SampleRate(connection, uac2ClockId, control)
                                            if (rate > 0) {
                                                currentSampleRate = rate
                                                sampleRates.add(rate)
                                            }
                                        } catch (e: Exception) {
                                            Log.w(TAG, "Failed to read UAC2 sample rate: ${e.message}")
                                        }
                                    }

                                    expectingFormat = false
                                    isUac2Format = false
                                    expectingEndpoint = true
                                }
                            }
                        }
                    }
                }

                DESC_TYPE_ENDPOINT -> {
                    if (bLength >= 7 && expectingEndpoint) {
                        val bEndpointAddress = raw[offset + 2].toInt() and 0xFF
                        val bmAttributes = raw[offset + 3].toInt() and 0xFF
                        val wMaxPacketSize = (raw[offset + 4].toInt() and 0xFF) or
                                ((raw[offset + 5].toInt() and 0xFF) shl 8)

                        // Check: input direction (bit 7 set) + isochronous transfer (bits 0-1 == 1),
                        // and a data endpoint (usage bits 4-5 == 0), not a feedback endpoint.
                        val isInput = (bEndpointAddress and 0x80) != 0
                        val isIsochronous = (bmAttributes and 0x03) == 1
                        val isData = (bmAttributes and 0x30) == 0

                        if (isInput && isIsochronous && isData) {
                            Log.d(TAG, "Audio endpoint: addr=0x${bEndpointAddress.toString(16)} maxPkt=$wMaxPacketSize")
                            lastEndpointAddress = bEndpointAddress
                            lastMaxPacketSize = wMaxPacketSize
                            lastInterval = raw[offset + 6].toInt() and 0xFF
                            expectingEndpoint = false
                            inputEndpointPending = true
                        }
                    }
                }

                DESC_TYPE_CS_ENDPOINT -> {
                    // Audio class endpoint descriptor — check if sample rate is settable
                    if (bLength >= 4 && inputEndpointPending) {
                        inputEndpointPending = false
                        val bmAttr = raw[offset + 3].toInt() and 0xFF
                        // UAC1: bit 0 is the sampling frequency control. UAC2 has no such bit
                        // here: the clock source's controls say whether the rate can be set.
                        sampleRateSettable = if (uacVersion == 2) uac2ClockProgrammable else (bmAttr and 0x01) != 0

                        // This completes an endpoint discovery — record it
                        if (currentSampleRate > 0) {
                            endpoints.add(AudioEndpointInfo(
                                address = lastEndpointAddress,
                                maxPacketSize = lastMaxPacketSize,
                                channels = currentChannels,
                                bitResolution = currentBitResolution,
                                subslotSize = currentSubslotSize,
                                isFloat = currentIsFloat,
                                sampleRate = currentSampleRate,
                                sampleRateSettable = sampleRateSettable,
                                interfaceNumber = currentInterfaceNumber,
                                alternateSetting = currentAlternateSetting,
                                interval = lastInterval,
                                channelNamesIndex = currentChannelNamesIndex
                            ))
                        }
                    }
                }
            }

            offset += bLength
        }

        // A UAC2 clock lists its rates in its GET RANGE answer.
        if (uac2ClockId >= 0) {
            try {
                val listed = getUac2SampleRates(connection, uac2ClockId, control)
                if (listed.isNotEmpty()) {
                    sampleRates.clear()
                    sampleRates.addAll(listed)
                }
            } catch (e: Exception) {
                Log.w(TAG, "Failed to read UAC2 sample rates: ${e.message}")
            }
        }

        // If we found a UAC2 clock source but haven't read its rate yet, try now
        if (uac2ClockId >= 0 && sampleRates.isEmpty()) {
            try {
                val rate = getUac2SampleRate(connection, uac2ClockId, control)
                if (rate > 0) sampleRates.add(rate)
            } catch (e: Exception) {
                Log.w(TAG, "Failed to read UAC2 sample rate: ${e.message}")
            }
        }

        return AudioDeviceInfo(
            uacVersion = if (uacVersion == 0) 1 else uacVersion,
            sampleRates = sampleRates.sorted(),
            endpoints = endpoints
        )
    }

    /**
     * The names of the widest input setting's channels, read from the device with
     * GET_DESCRIPTOR(string) at the setting's iChannelNames and the indices after it.
     * Empty when the setting names none or any read fails.
     */
    private fun readChannelNames(
        connection: UsbDeviceConnection,
        first: Int,
        widest: Int
    ): List<String> {
        val names = mutableListOf<String>()
        for (i in 0 until widest) {
            val name = readStringDescriptor(connection, first + i) ?: return emptyList()
            names.add(name)
        }
        Log.i(TAG, "Channel names from string $first: $names")
        return names
    }

    /**
     * The first string index and the count of the channel names of the widest input
     * setting, or null when that setting names none.
     */
    private fun channelNamesRange(endpoints: List<AudioEndpointInfo>): Pair<Int, Int>? {
        val inputs = endpoints.filter { (it.address and 0x80) != 0 }
        val widest = inputs.maxOfOrNull { it.channels } ?: return null
        val first = inputs.firstOrNull { it.channels == widest && it.channelNamesIndex != 0 }
            ?.channelNamesIndex ?: return null
        if (widest < 1 || widest > MAX_CHANNEL_NAMES || first + widest - 1 > 255) return null
        return Pair(first, widest)
    }

    /** One string descriptor in US English, or null when it can't be read or is blank. */
    private fun readStringDescriptor(connection: UsbDeviceConnection, index: Int): String? {
        val buf = ByteArray(255)
        val n = connection.controlTransfer(
            DEVICE_TO_HOST_STANDARD_DEVICE,
            USB_REQUEST_GET_DESCRIPTOR,
            (DESC_TYPE_STRING shl 8) or index,
            LANG_EN_US,
            buf,
            buf.size,
            STRING_TIMEOUT_MS
        )
        if (n < 2) return null
        val len = minOf(n, buf[0].toInt() and 0xFF)
        if (len < 2 || (buf[1].toInt() and 0xFF) != DESC_TYPE_STRING) return null
        // UTF-16LE after the 2-byte header; an odd last byte is dropped.
        val text = String(buf, 2, (len - 2) and 1.inv(), Charsets.UTF_16LE)
        return text.trim { it.isWhitespace() || it == '\u0000' }.ifEmpty { null }
    }

    /**
     * A Portacapture X8's input report, as its bytes (0 to 255), when the reply starts
     * with "X8" and version 1. A stock X8 may answer with other bytes, so any other reply
     * returns null.
     */
    private fun readX8Report(connection: UsbDeviceConnection): JSONArray? {
        val buf = ByteArray(X8_REPORT_MAX_LEN)
        val n = connection.controlTransfer(
            DEVICE_TO_HOST_VENDOR_DEVICE,
            X8_REQUEST_REPORT,
            1,
            0,
            buf,
            buf.size,
            X8_REPORT_TIMEOUT_MS
        )
        if (n < 3) return null
        val b0 = buf[0].toInt() and 0xFF
        val b1 = buf[1].toInt() and 0xFF
        val version = buf[2].toInt() and 0xFF
        if (b0 != 0x58 || b1 != 0x38 || version != 1) {
            Log.i(TAG, "X8 vendor request 0x58: no report ($n bytes)")
            return null
        }
        val bytes = JSONArray()
        for (i in 0 until n) bytes.put(buf[i].toInt() and 0xFF)
        Log.i(TAG, "X8 input report: $n bytes")
        return bytes
    }

    /**
     * Read UAC2 sample rate via GET_CUR control transfer to clock source.
     */
    private fun getUac2SampleRate(connection: UsbDeviceConnection, clockId: Int, control: Int = 0): Int {
        val buffer = ByteArray(4)
        val csSamFreqControl = 1

        val result = connection.controlTransfer(
            DEVICE_TO_HOST_CLASS_INTERFACE,  // 0xA1
            GET_CUR,                         // 0x01
            csSamFreqControl shl 8,          // 0x0100
            (clockId shl 8) or control,      // clock ID, audio control interface
            buffer,
            buffer.size,
            1000
        )

        if (result != 4) {
            throw RuntimeException("UAC2 GET_CUR failed: result=$result (expected 4)")
        }

        val sampleRate = ByteBuffer.wrap(buffer).order(ByteOrder.LITTLE_ENDIAN).int
        Log.i(TAG, "UAC2 sample rate: $sampleRate Hz")
        return sampleRate
    }

    /** Read a 3-byte little-endian integer (used for UAC1 sample rates). */
    private fun read3ByteLE(data: ByteArray, offset: Int): Int {
        return (data[offset].toInt() and 0xFF) or
                ((data[offset + 1].toInt() and 0xFF) shl 8) or
                ((data[offset + 2].toInt() and 0xFF) shl 16)
    }
}

// Argument data classes for Tauri command deserialization
@InvokeArg
data class RequestPermissionArgs(val deviceName: String = "")

@InvokeArg
data class DeviceNameArgs(val deviceName: String = "")

@InvokeArg
data class OpenUsbDeviceArgs(
    val deviceName: String = "",
    val sampleRate: Int = 0,
    val maxBitDepth: Int = 0,
    /** The input interface and alternate setting to stream, or -1 for the plugin's choice. */
    val interfaceNumber: Int = -1,
    val alternateSetting: Int = -1
)
