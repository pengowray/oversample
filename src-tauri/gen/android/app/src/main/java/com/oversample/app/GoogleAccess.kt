package com.oversample.app

import android.app.Activity
import android.content.Context
import android.util.Log
import com.google.android.gms.auth.api.identity.AuthorizationClient
import com.google.android.gms.auth.api.identity.AuthorizationRequest
import com.google.android.gms.auth.api.identity.ClearTokenRequest
import com.google.android.gms.auth.api.identity.Identity
import com.google.android.gms.common.ConnectionResult
import com.google.android.gms.common.GoogleApiAvailability
import com.google.android.gms.common.api.Scope
import com.google.android.gms.tasks.Task
import com.google.android.gms.tasks.Tasks
import com.oversample.app.driveupload.Account
import com.oversample.app.driveupload.Accounts
import com.oversample.app.driveupload.Tokens
import java.util.concurrent.TimeUnit

private const val TAG = "GoogleAccess"
internal const val DRIVE_FILE_SCOPE = "https://www.googleapis.com/auth/drive.file"
private const val PREFS = "google_auth"
private const val PREF_SIGNED_IN = "signed_in"
private const val PREF_EMAIL = "account"
private const val PREF_ID = "account_id"
private const val WAIT_S = 30L

/**
 * What the app remembers of the Google sign-in, and access tokens from Google
 * Play services. `GoogleAuthPlugin` has the sign-in screen. The upload worker
 * uses this without an activity.
 *
 * The app keeps a flag that the user signed in, and the account's email and
 * Drive id, which the page passes once Drive has reported them (`setAccount`).
 */
class GoogleAccess(private val context: Context) : Accounts, Tokens {

    private val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    val client: AuthorizationClient by lazy {
        if (context is Activity) Identity.getAuthorizationClient(context)
        else Identity.getAuthorizationClient(context)
    }

    fun available(): Boolean =
        GoogleApiAvailability.getInstance().isGooglePlayServicesAvailable(context) ==
            ConnectionResult.SUCCESS

    override val signedIn: Boolean
        get() = prefs.getBoolean(PREF_SIGNED_IN, false)

    val email: String?
        get() = prefs.getString(PREF_EMAIL, null)

    override val account: Account?
        get() {
            val email = email ?: return null
            return prefs.getString(PREF_ID, null)?.let { Account(email, it) }
        }

    // `UploadQueue` calls these three, under its lock.

    override fun signIn() {
        prefs.edit().clear().putBoolean(PREF_SIGNED_IN, true).commit()
    }

    override fun setAccount(email: String, id: String) {
        val edit = prefs.edit().putString(PREF_EMAIL, email)
        if (id.isEmpty()) edit.remove(PREF_ID) else edit.putString(PREF_ID, id)
        edit.commit()
    }

    override fun signOut() {
        prefs.edit().clear().commit()
    }

    fun request(email: String?, selectAccount: Boolean): AuthorizationRequest {
        val b = AuthorizationRequest.builder()
            .setRequestedScopes(listOf(Scope(DRIVE_FILE_SCOPE)))
        if (email != null) b.setAccount(googleAccount(email))
        if (selectAccount) b.setPrompt(AuthorizationRequest.Prompt.SELECT_ACCOUNT)
        return b.build()
    }

    /** Drops [token] from Google's cache. */
    fun clearToken(token: String): Task<Void> =
        client.clearToken(ClearTokenRequest.builder().setToken(token).build())

    // For the worker's thread.

    override fun token(email: String): String? {
        val asked = client.authorize(request(email, selectAccount = false))
        val result = Tasks.await(asked, WAIT_S, TimeUnit.SECONDS)
        return if (result.hasResolution()) null else result.accessToken
    }

    override fun refused(token: String) {
        try {
            Tasks.await(clearToken(token), WAIT_S, TimeUnit.SECONDS)
        } catch (e: Exception) {
            Log.w(TAG, "token not cleared: ${e.javaClass.simpleName}")
        }
    }
}

internal fun googleAccount(email: String) = android.accounts.Account(email, "com.google")
