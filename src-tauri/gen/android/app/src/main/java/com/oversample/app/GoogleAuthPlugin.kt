package com.oversample.app

import android.app.Activity
import android.content.Intent
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.android.gms.auth.api.identity.AuthorizationResult
import com.google.android.gms.auth.api.identity.RevokeAccessRequest
import com.google.android.gms.common.api.ApiException
import com.google.android.gms.common.api.CommonStatusCodes
import com.google.android.gms.common.api.Scope
import com.oversample.app.driveupload.UploadQueue

private const val TAG = "GoogleAuthPlugin"

/** Google's usual access-token lifetime; the authorization result does not give one. */
private const val TOKEN_LIFETIME_S = 3600

/** In the text of Google's error for an app whose package name and signing key it does not know. */
private const val NOT_REGISTERED = "[28444]"

@InvokeArg
class AccessTokenArgs {
    var force: Boolean = false
}

@InvokeArg
class SetAccountArgs {
    var email: String = ""

    /** Its Drive `permissionId`. */
    var accountId: String = ""
}

/**
 * Google sign-in for the Drive copies of annotations and projects, through
 * Google Play services' AuthorizationClient (scope `drive.file`).
 *
 * Google finds this app's Android OAuth client from the package name and the
 * signing certificate, so no client id is in the app. There is no refresh
 * token: once the user has allowed access, `authorize()` hands out a new
 * access token without showing anything. The app keeps only a flag that the
 * user signed in and the account's email and Drive id ([GoogleAccess]), so that
 * a phone with several Google accounts asks the right one. Google's reply does
 * not name the account when only `drive.file` is asked for (the call that would
 * is deprecated), so the webview passes what Drive reports (`setAccount`).
 *
 * The upload queue ([DriveUploads]) hears of every sign-in and sign-out first.
 *
 * Replies match the desktop commands (`cmd_google.rs`). Errors are resolved
 * as `{ "error": code }` with the codes "unavailable", "cancelled",
 * "denied", "not_registered", "signed_out" and "failed".
 */
@TauriPlugin
class GoogleAuthPlugin(private val activity: Activity) : Plugin(activity) {

    private val access = GoogleAccess(activity)

    /** The sign-in waiting for Google's account and consent screen. */
    private var pendingSignIn: Invoke? = null
    private var launcher: ActivityResultLauncher<IntentSenderRequest>? = null
    private var launchCount = 0

    /** The last token handed out, so that a forced renewal can clear it. */
    private var lastToken: String? = null

    private fun status(signedIn: Boolean): JSObject {
        val r = JSObject()
        r.put("available", true)
        r.put("signedIn", signedIn)
        r.put("persistent", true)
        return r
    }

    private fun error(invoke: Invoke, code: String) {
        val r = JSObject()
        r.put("error", code)
        invoke.resolve(r)
    }

    private fun tokenReply(token: String): JSObject {
        val r = JSObject()
        r.put("accessToken", token)
        r.put("expiresIn", TOKEN_LIFETIME_S)
        return r
    }

    /**
     * Tells the upload queue, which also remembers it ([GoogleAccess]), then runs
     * [next]. The sign-in goes on if the queue's file can't be written.
     */
    private fun tellQueue(change: (UploadQueue) -> Unit, next: () -> Unit) {
        DriveUploads.thread.execute {
            try {
                change(DriveUploads.queue(activity))
            } catch (e: Exception) {
                Log.w(TAG, "upload queue not changed: ${e.javaClass.simpleName}")
            }
            next()
        }
    }

    @Command
    fun status(invoke: Invoke) {
        if (!access.available()) {
            val r = JSObject()
            r.put("available", false)
            r.put("signedIn", false)
            r.put("persistent", false)
            invoke.resolve(r)
            return
        }
        invoke.resolve(status(access.signedIn))
    }

    @Command
    fun signIn(invoke: Invoke) {
        if (!access.available()) return error(invoke, "unavailable")
        // A second press replaces a sign-in that is still waiting.
        pendingSignIn?.let { error(it, "cancelled") }
        pendingSignIn = invoke
        access.client.authorize(access.request(null, selectAccount = true))
            .addOnSuccessListener { result ->
                if (pendingSignIn !== invoke) return@addOnSuccessListener
                if (result.hasResolution()) {
                    val intent = result.pendingIntent
                    if (intent == null) {
                        finishSignIn(invoke, null, "failed")
                    } else {
                        launch(invoke, IntentSenderRequest.Builder(intent.intentSender).build())
                    }
                } else {
                    finishSignIn(invoke, result, null)
                }
            }
            .addOnFailureListener { e ->
                Log.w(TAG, "authorize failed", e)
                if (pendingSignIn === invoke) finishSignIn(invoke, null, "failed")
            }
    }

    /** Show Google's account and consent screen. */
    private fun launch(invoke: Invoke, req: IntentSenderRequest) {
        val host = activity as? ComponentActivity
        if (host == null) {
            finishSignIn(invoke, null, "failed")
            return
        }
        launcher?.unregister()
        launchCount += 1
        launcher = host.activityResultRegistry.register(
            "google-auth-sign-in-$launchCount",
            ActivityResultContracts.StartIntentSenderForResult()
        ) { activityResult ->
            launcher?.unregister()
            launcher = null
            if (pendingSignIn !== invoke) return@register
            if (activityResult.resultCode != Activity.RESULT_OK) {
                finishSignIn(invoke, null, whyClosed(activityResult.data))
                return@register
            }
            try {
                val result = access.client.getAuthorizationResultFromIntent(activityResult.data)
                finishSignIn(invoke, result, null)
            } catch (e: Exception) {
                Log.w(TAG, "sign-in result unreadable", e)
                finishSignIn(invoke, null, "failed")
            }
        }
        launcher?.launch(req)
    }

    /**
     * Why Google's screen closed without giving access. The result code is the same
     * when the user closed the screen and when Google refused the app: only the
     * status in [data] tells them apart.
     */
    private fun whyClosed(data: Intent?): String {
        if (data == null) return "denied"
        try {
            access.client.getAuthorizationResultFromIntent(data)
        } catch (e: ApiException) {
            Log.w(TAG, "sign-in ended without access: ${e.statusCode} ${e.status.statusMessage}")
            return when {
                e.statusCode == CommonStatusCodes.DEVELOPER_ERROR ||
                    e.status.statusMessage?.contains(NOT_REGISTERED) == true -> "not_registered"
                e.statusCode == CommonStatusCodes.CANCELED -> "denied"
                else -> "failed"
            }
        }
        return "denied"
    }

    private fun finishSignIn(invoke: Invoke, result: AuthorizationResult?, code: String?) {
        if (pendingSignIn === invoke) pendingSignIn = null
        val token = result?.accessToken
        if (code != null || token == null) {
            error(invoke, code ?: "failed")
            return
        }
        lastToken = token
        // The account's email and id come afterwards through `setAccount`.
        tellQueue(UploadQueue::signedIn) { invoke.resolve(status(true)) }
    }

    @Command
    fun cancelSignIn(invoke: Invoke) {
        pendingSignIn?.let { error(it, "cancelled") }
        pendingSignIn = null
        invoke.resolve()
    }

    @Command
    fun accessToken(invoke: Invoke) {
        if (!access.available()) return error(invoke, "unavailable")
        if (!access.signedIn) return error(invoke, "signed_out")
        val force = try {
            invoke.parseArgs(AccessTokenArgs::class.java).force
        } catch (e: Exception) {
            false
        }
        val old = lastToken
        if (force && old != null) {
            // Drive refused it: drop it from Google's cache first.
            access.clearToken(old).addOnCompleteListener { silentToken(invoke) }
        } else {
            silentToken(invoke)
        }
    }

    /** A token without showing anything; access that needs the screen again is signed out. */
    private fun silentToken(invoke: Invoke) {
        access.client.authorize(access.request(access.email, selectAccount = false))
            .addOnSuccessListener { result ->
                val token = result.accessToken
                if (result.hasResolution() || token == null) {
                    Log.i(TAG, "access needs the consent screen again; signed out")
                    lastToken = null
                    tellQueue(UploadQueue::signedOut) { error(invoke, "signed_out") }
                } else {
                    lastToken = token
                    invoke.resolve(tokenReply(token))
                }
            }
            .addOnFailureListener { e ->
                Log.w(TAG, "token renewal failed", e)
                error(invoke, "failed")
            }
    }

    /** The signed-in account's email and id, as Drive reports them. */
    @Command
    fun setAccount(invoke: Invoke) {
        val args = try {
            invoke.parseArgs(SetAccountArgs::class.java)
        } catch (e: Exception) {
            SetAccountArgs()
        }
        tellQueue({ it.setAccount(args.email, args.accountId) }) { invoke.resolve() }
    }

    @Command
    fun signOut(invoke: Invoke) {
        pendingSignIn?.let { error(it, "cancelled") }
        pendingSignIn = null
        val email = access.email
        val token = lastToken
        lastToken = null
        tellQueue(UploadQueue::signedOut) { revoke(invoke, email, token) }
    }

    private fun revoke(invoke: Invoke, email: String?, token: String?) {
        if (!access.available()) {
            invoke.resolve()
            return
        }
        token?.let { access.clearToken(it) }
        val revoke = RevokeAccessRequest.builder()
            .setScopes(listOf(Scope(DRIVE_FILE_SCOPE)))
        if (email != null) revoke.setAccount(googleAccount(email))
        try {
            access.client.revokeAccess(revoke.build())
                .addOnFailureListener { e -> Log.w(TAG, "revoke failed", e) }
                .addOnCompleteListener { invoke.resolve() }
        } catch (e: Exception) {
            // revokeAccess wants an account; without one the grant stays until the user removes it.
            Log.w(TAG, "revoke not possible", e)
            invoke.resolve()
        }
    }
}
