package com.oversample.app

import android.app.Activity
import android.util.Log
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.oversample.app.driveupload.Entry
import com.oversample.app.driveupload.Source
import com.oversample.app.driveupload.UploadQueue

private const val TAG = "DriveUploadsPlugin"

/** `kind`: "path" with `path`, or "shared" with `uri`. */
@InvokeArg
class UploadSourceArgs {
    var kind: String = ""
    var path: String = ""
    var uri: String = ""
}

@InvokeArg
class AddUploadArgs {
    lateinit var id: String

    /** The account's Drive `permissionId`. Empty: the one that is signed in. */
    var account: String = ""
    lateinit var name: String
    var size: Long = 0
    lateinit var source: UploadSourceArgs
    var queuedMs: Long = 0
    var tried: Boolean = false
    var seconds: String? = null
    var sampleRate: String? = null
}

@InvokeArg
class RemoveUploadArgs {
    lateinit var id: String
}

@InvokeArg
class MovedRecordingArgs {
    lateinit var name: String
    lateinit var uri: String
}

/** What is left out stays as it is. `folderId` always comes with `account`. */
@InvokeArg
class ConfigureUploadsArgs {
    var mobileData: Boolean? = null
    var account: String? = null
    var folderId: String? = null
    var folderMissing: Boolean? = null
}

@InvokeArg
class SeenUploadsArgs {
    var ids: List<String> = emptyList()
}

/**
 * The page's side of the uploads to Google Drive, which [DriveUploadWorker] does.
 * The page adds and removes recordings, says which folder they go to, and shows
 * how far they are.
 *
 * Each command answers when its change is on disk. No answer has the address of
 * an upload or an access token, and an error says only which command failed.
 */
@TauriPlugin
class DriveUploadsPlugin(private val activity: Activity) : Plugin(activity) {

    private fun answer(invoke: Invoke, command: (UploadQueue) -> JSObject) {
        DriveUploads.thread.execute {
            val answer = try {
                command(DriveUploads.queue(activity))
            } catch (e: Exception) {
                // Its text can have the arguments.
                Log.w(TAG, "${invoke.command}: ${e.javaClass.simpleName}")
                invoke.reject("${invoke.command} failed")
                return@execute
            }
            invoke.resolve(answer)
        }
    }

    @Command
    fun state(invoke: Invoke) = answer(invoke) { JSObject(it.answer().toString()) }

    @Command
    fun add(invoke: Invoke) = answer(invoke) { queue ->
        val args = invoke.parseArgs(AddUploadArgs::class.java)
        val source = when (args.source.kind) {
            "path" -> Source(Source.Kind.PATH, args.source.path)
            "shared" -> Source(Source.Kind.SHARED, args.source.uri)
            else -> throw IllegalArgumentException()
        }
        val (result, id) = queue.add(
            Entry(
                id = args.id,
                account = args.account,
                name = args.name,
                size = args.size,
                source = source,
                seconds = args.seconds,
                sampleRate = args.sampleRate,
                queuedMs = args.queuedMs,
                tried = args.tried,
            )
        )
        JSObject().apply {
            put("result", result.key)
            put("id", id)
        }
    }

    @Command
    fun remove(invoke: Invoke) = answer(invoke) {
        val id = invoke.parseArgs(RemoveUploadArgs::class.java).id
        JSObject().apply { put("mayBeInDrive", it.remove(id)) }
    }

    @Command
    fun retry(invoke: Invoke) = answer(invoke) {
        it.retry()
        JSObject()
    }

    @Command
    fun moved(invoke: Invoke) = answer(invoke) {
        val args = invoke.parseArgs(MovedRecordingArgs::class.java)
        it.moved(args.name, args.uri)
        JSObject()
    }

    @Command
    fun configure(invoke: Invoke) = answer(invoke) {
        val args = invoke.parseArgs(ConfigureUploadsArgs::class.java)
        val folder = args.folderId?.let { id -> UploadQueue.Folder(args.account!!, id) }
        it.configure(args.mobileData, folder, args.folderMissing)
        JSObject()
    }

    @Command
    fun seen(invoke: Invoke) = answer(invoke) {
        it.seen(invoke.parseArgs(SeenUploadsArgs::class.java).ids.toSet())
        JSObject()
    }
}
