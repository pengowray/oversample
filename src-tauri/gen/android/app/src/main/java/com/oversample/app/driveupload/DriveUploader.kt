package com.oversample.app.driveupload

import com.oversample.app.driveupload.UploadQueue.Hold
import com.oversample.app.driveupload.UploadQueue.Start
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okio.BufferedSink
import org.json.JSONArray
import org.json.JSONObject
import java.io.Closeable
import java.io.EOFException
import java.io.IOException
import java.util.concurrent.TimeUnit

/** Google's access tokens for Drive. */
interface Tokens {
    /**
     * A token for the account [email], without showing anything. Null: Google
     * wants to show a screen first. Throws when it can't be asked.
     */
    fun token(email: String): String?

    /** Drive did not accept [token]: the next one must be new. */
    fun refused(token: String)
}

/** The files of recordings. */
interface Recordings {
    /** Throws when the file can't be read. */
    fun open(source: Source): OpenRecording
}

interface OpenRecording : Closeable {
    val size: Long

    /** Reads up to [count] bytes at [position] into [into]. Returns how many, or -1 at the end. */
    fun read(position: Long, into: ByteArray, count: Int): Int
}

/**
 * Uploads the recordings of the queue to Google Drive, one at a time, the oldest
 * first. One object is for one run of the worker.
 *
 * The log gets the step, the status and the class of an exception, and nothing
 * else: a request, a reply and the text of an exception can have the address of
 * an upload session, an access token or the id of a file.
 */
class DriveUploader(
    private val queue: UploadQueue,
    private val run: UploadQueue.Run,
    private val tokens: Tokens,
    private val recordings: Recordings,
    /** From [client], perhaps bound to a network. */
    private val http: OkHttpClient,
    /** Whether a request would go over mobile data now. */
    private val onMobileData: () -> Boolean,
    private val log: (String) -> Unit,
    private val now: () -> Long = System::currentTimeMillis,
    private val pauseMs: Long = 2_000,
    private val google: HttpUrl = "https://www.googleapis.com/".toHttpUrl(),
) {
    /** The account of [token], which Drive has confirmed. */
    private var account: Account? = null
    private var token: String? = null
    private var tokenRefused = false

    /** Ends what is under way, like an error. */
    private sealed class End : Exception(null, null, false, false)

    /** The entry is gone, or this run is to end: ask the queue what is next. */
    private class Over : End()

    /** Worth trying again later. [unreachable]: because Drive gave no useful answer. */
    private class Later(val unreachable: Boolean = true) : End()

    /** The recording's file can't be read. */
    private class Unreadable : End()

    private class StopEntry(val why: Stopped) : End()

    /** Uploads until nothing is left or possible. Returns whether to run again later. */
    fun upload(): Boolean = queue.uploading(run) {
        try {
            while (true) upload(queue.nextOrEnd(run) ?: break)
            false
        } catch (e: Exception) {
            if (e !is End) log("upload: ${e.javaClass.simpleName}")
            if (e is Later && e.unreachable) runCatching { queue.setUnreachable(run, true) }
            true
        }
    }

    private fun upload(job: UploadQueue.Job) {
        if (account != job.account) {
            account = job.account
            token = null
        }
        val id = job.entry.id
        var unreadable = 0
        while (true) {
            try {
                // Also for an upload that is under way, which needs no token: nothing
                // is sent before Drive has confirmed the account.
                confirmedToken(id)
                uploadFile(id)
                return
            } catch (e: Over) {
                return
            } catch (e: StopEntry) {
                queue.stopEntry(run, id, e.why)
                return
            } catch (e: Unreadable) {
                // Another program can have it open.
                unreadable += 1
                if (unreadable == FILE_TRIES) {
                    queue.stopEntry(run, id, Stopped.UNREADABLE)
                    return
                }
                queue.pause(run, pauseMs)
            }
        }
    }

    private fun entry(id: String): Entry = queue.update(run, id) ?: throw Over()

    private fun change(id: String, change: (Entry) -> Entry): Entry =
        queue.update(run, id, change) ?: throw Over()

    // ── The recording ───────────────────────────────────────────────────

    private fun uploadFile(id: String) {
        val entry = entry(id)
        val file = try {
            recordings.open(entry.source)
        } catch (e: Exception) {
            log("open recording: ${e.javaClass.simpleName}")
            throw Unreadable()
        }
        file.use {
            if (file.size != entry.size) {
                // A recording in shared storage stays as it is, so this is another file.
                if (entry.source.kind == Source.Kind.SHARED) throw StopEntry(Stopped.UNREADABLE)
                change(id) { it.copy(size = file.size, session = null, have = 0) }
            }
            change(id) { it.copy(unreadableMs = null) }
            uploadParts(id, file)
        }
    }

    private fun uploadParts(id: String, file: OpenRecording) {
        // How much Drive has; not known when an earlier try is taken up.
        var have: Long? = null
        // Answers in a row without progress.
        var stuck = 0
        var sessionsLost = 0
        while (true) {
            val entry = entry(id)
            if (stuck >= STUCK_MAX) refuse(id, "upload gets no further")
            if (sessionsLost > 1) throw Later()
            val session = entry.usableSession(now())
            if (session == null) {
                if (entry.tried) {
                    alreadyUploaded(entry)?.let { return finish(id, it) }
                }
                startSession(entry)
                have = 0
                continue
            }
            val part = have?.let { nextPart(it, entry.size) }?.takeIf { it.length > 0 }
            val request = Request.Builder().url(session.url)
            // The address alone gives the right to upload, so no token is sent.
            val reply = if (part != null) {
                request.header("Content-Range", contentRange(part, entry.size))
                send("part", id, request.put(FilePart(file, part)).build())
            } else {
                request.header("Content-Range", statusRange(entry.size))
                send("status of upload", id, request.put(ByteArray(0).toRequestBody()).build())
            }
            when (val meaning = reply.meaning) {
                is PartReply.Have -> {
                    val further = meaning.bytes > entry.have
                    if (further) stuck = 0 else if (part != null) stuck += 1
                    if (meaning.bytes >= entry.size) {
                        // All of it, but Drive has not said that it is complete.
                        stuck += 1
                        queue.pause(run, pauseMs)
                    }
                    have = meaning.bytes
                    // Drive can say how much it has in a session that takes no more parts.
                    val failed = if (further) 0 else session.failed
                    change(id) { it.copy(have = meaning.bytes, session = session.copy(failed = failed)) }
                }
                PartReply.Done -> {
                    val made = uploadedFrom(reply.body) ?: findUploaded(id)
                    if (made != null && made.trashed) {
                        // Its folder went to the trash: upload it again.
                        dropSession(id)
                        have = null
                        stuck += 1
                        continue
                    }
                    if (made?.size != entry.size) refuse(id, "Drive has another size")
                    return finish(id, made)
                }
                PartReply.SessionGone, PartReply.TokenRefused -> {
                    dropSession(id)
                    have = null
                    sessionsLost += 1
                }
                PartReply.TryLater -> {
                    val failed = session.failed + 1
                    if (failed >= SESSION_TRIES) {
                        dropSession(id)
                    } else {
                        change(id) { it.copy(session = session.copy(failed = failed)) }
                    }
                    throw Later()
                }
                PartReply.Full -> throw StopEntry(Stopped.FULL)
                PartReply.Refused -> refuse(id, "part refused")
            }
        }
    }

    private fun finish(id: String, file: Uploaded) = queue.finish(run, id, file.id, file.link)

    private fun dropSession(id: String) = change(id) { it.copy(session = null, have = 0) }

    private fun refuse(id: String, why: String): Nothing {
        log(why)
        dropSession(id)
        throw StopEntry(Stopped.REFUSED)
    }

    /** Sends [part] of [file] in small pieces, so that it is never in memory as a whole. */
    private class FilePart(private val file: OpenRecording, private val part: Part) : RequestBody() {
        /** Why sending failed: reading, not the network. */
        var unreadable = false
            private set

        override fun contentType(): MediaType? = null
        override fun contentLength() = part.length
        override fun isOneShot() = true

        override fun writeTo(sink: BufferedSink) {
            val piece = ByteArray(PIECE_BYTES)
            var sent = 0L
            while (sent < part.length) {
                val n = try {
                    file.read(part.start + sent, piece, minOf(part.length - sent, piece.size.toLong()).toInt())
                        .also { if (it <= 0) throw EOFException() }
                } catch (e: IOException) {
                    unreadable = true
                    throw e
                }
                sink.write(piece, 0, n)
                sent += n
            }
        }
    }

    // ── Google Drive ────────────────────────────────────────────────────

    /** An uploaded recording as Drive has it. */
    private class Uploaded(val id: String, val size: Long, val link: String?, val trashed: Boolean)

    private class Reply(val meaning: PartReply, val location: String?, val body: String)

    private fun send(step: String, id: String, request: Request): Reply {
        val call = http.newCall(request)
        when (queue.startCall(run, id, onMobileData(), call::cancel)) {
            Start.YES -> {}
            Start.NO -> throw Over()
            Start.ON_MOBILE_DATA -> throw Later(unreachable = false)
        }
        val reply = try {
            call.execute().use {
                val body = it.body.string()
                val meaning = partReply(it.code, it.header("Range"), body)
                if (meaning != PartReply.Done && meaning !is PartReply.Have) log("$step: ${it.code}")
                Reply(meaning, it.header("Location"), body)
            }
        } catch (e: IOException) {
            log("$step: ${e.javaClass.simpleName}")
            // Cancelled, or the worker was stopped.
            entry(id)
            if ((request.body as? FilePart)?.unreadable == true) throw Unreadable()
            throw Later()
        } finally {
            queue.endCall(run)
        }
        if (reply.meaning != PartReply.TryLater) queue.setUnreachable(run, false)
        return reply
    }

    /** The body of the reply to an API request with the access token. Null: Drive does not have it. */
    private fun api(step: String, id: String, request: Request.Builder): Reply? {
        while (true) {
            val token = confirmedToken(id)
            val reply = send(step, id, request.header("Authorization", "Bearer $token").build())
            when (reply.meaning) {
                PartReply.Done -> return reply
                PartReply.SessionGone -> return null
                PartReply.TokenRefused -> renew(token)
                PartReply.TryLater -> throw Later()
                PartReply.Full -> throw StopEntry(Stopped.FULL)
                PartReply.Refused, is PartReply.Have -> throw StopEntry(Stopped.REFUSED)
            }
        }
    }

    /** Once in a run. After that the run ends, and the next one tries again. */
    private fun renew(refused: String) {
        tokens.refused(refused)
        token = null
        if (tokenRefused) throw Later()
        tokenRefused = true
    }

    /** A token of [account]: Drive is asked whose it is. */
    private fun confirmedToken(id: String): String {
        token?.let { return it }
        val account = checkNotNull(account)
        val fresh = try {
            tokens.token(account.email)
        } catch (e: Exception) {
            log("token: ${e.javaClass.simpleName}")
            throw Later()
        }
        if (fresh == null) {
            log("token: Google wants to show a screen")
            queue.hold(run, Hold.NEEDS_SIGN_IN)
            throw Over()
        }
        val about = Request.Builder().url(drive("about", "user(permissionId)").build())
        val reply = send("account", id, about.header("Authorization", "Bearer $fresh").build())
        when (reply.meaning) {
            PartReply.Done -> {}
            PartReply.TokenRefused -> {
                renew(fresh)
                return confirmedToken(id)
            }
            else -> throw Later()
        }
        if (JSONObject(reply.body).getJSONObject("user").getString("permissionId") != account.id) {
            log("token: of another account")
            queue.hold(run, Hold.NEEDS_SIGN_IN)
            throw Over()
        }
        token = fresh
        return fresh
    }

    private fun drive(path: String, fields: String): HttpUrl.Builder =
        google.newBuilder().addPathSegments("drive/v3").addPathSegments(path)
            .addQueryParameter("fields", fields)

    /**
     * Starts the upload of [entry] as a new file. If Drive does not have the
     * folder, the queue waits for the page, or has another folder by now.
     */
    private fun startSession(entry: Entry) {
        val folder = queue.folder() ?: throw Over()
        // Drive takes files into a folder that is in its trash.
        val found = api("folder", entry.id, Request.Builder().url(file(folder.id, "id,trashed").build()))
        val there = found != null && !JSONObject(found.body).optBoolean("trashed")
        val reply = if (there) api("start upload", entry.id, startRequest(entry, folder.id)) else null
        if (reply == null) {
            log("the folder is not in Drive")
            queue.hold(run, Hold.FOLDER_NEEDED, folder)
            throw Over()
        }
        val url = reply.location ?: refuse(entry.id, "upload has no address")
        // On disk before the first part: from then on Drive can have the file.
        change(entry.id) { it.copy(tried = true, session = Session(url, now()), have = 0) }
    }

    /** The same details as `drive::start_upload` in `src/cloud/drive.rs`. */
    private fun startRequest(entry: Entry, folder: String): Request.Builder {
        val properties = JSONObject()
            .put("osKind", "recording")
            .put(UPLOAD_PROPERTY, entry.id)
            .put("osSeconds", entry.seconds)
            .put("osRate", entry.sampleRate)
        val details = JSONObject()
            .put("name", entry.name)
            .put("mimeType", WAV)
            .put("parents", JSONArray().put(folder))
            .put("appProperties", properties)
        val url = google.newBuilder().addPathSegments("upload/drive/v3/files")
            .addQueryParameter("uploadType", "resumable")
            .addQueryParameter("fields", UPLOADED_FIELDS)
        return Request.Builder().url(url.build())
            .header("X-Upload-Content-Type", WAV)
            .header("X-Upload-Content-Length", entry.size.toString())
            .post(details.toString().toRequestBody(JSON))
    }

    private fun file(id: String, fields: String) = google.newBuilder()
        .addPathSegments("drive/v3/files").addPathSegment(id).addQueryParameter("fields", fields)

    /**
     * The file that an earlier try of [entry] made in Drive. One of another size
     * (the recording was changed since) goes to the trash.
     */
    private fun alreadyUploaded(entry: Entry): Uploaded? {
        val found = findUploaded(entry.id) ?: return null
        if (found.size == entry.size) return found
        val trash = """{"trashed":true}""".toRequestBody(JSON)
        api("trash", entry.id, Request.Builder().url(file(found.id, "id").build()).patch(trash))
        return null
    }

    /** The recording that entry [id] made in Drive, if it is there. */
    private fun findUploaded(id: String): Uploaded? {
        val value = id.replace("\\", "\\\\").replace("'", "\\'")
        val url = drive("files", "files($UPLOADED_FIELDS)")
            .addQueryParameter("spaces", "drive")
            .addQueryParameter(
                "q",
                "appProperties has { key='$UPLOAD_PROPERTY' and value='$value' } and trashed=false",
            )
        val reply = api("find upload", id, Request.Builder().url(url.build())) ?: throw Later()
        return JSONObject(reply.body).getJSONArray("files").objects().firstNotNullOfOrNull(::uploadedFrom)
    }

    private fun uploadedFrom(body: String): Uploaded? =
        runCatching { JSONObject(body) }.getOrNull()?.let(::uploadedFrom)

    /** Null: the size is missing. */
    private fun uploadedFrom(json: JSONObject): Uploaded? {
        // Drive gives the size as text.
        val size = json.text("size")?.toLongOrNull() ?: return null
        return Uploaded(json.text("id").orEmpty(), size, json.text("webViewLink"), json.optBoolean("trashed"))
    }

    companion object {
        /** How often in a row a file is tried before the next recording has its turn. */
        private const val FILE_TRIES = 3

        /** How often in a row an upload may get no further before it stops. */
        private const val STUCK_MAX = 3

        /**
         * After this many tries without progress that Drive answered with "later",
         * the upload starts from its beginning, in a new session.
         */
        private const val SESSION_TRIES = 5

        private const val PIECE_BYTES = 64 * 1024

        /** Names the entry, so that a file whose upload ended without an answer is found. */
        private const val UPLOAD_PROPERTY = "osUpload"
        private const val UPLOADED_FIELDS = "id,size,webViewLink,trashed"
        private const val WAV = "audio/wav"
        private val JSON = "application/json; charset=UTF-8".toMediaType()

        /**
         * A client that sends each request once and follows no redirect: Drive's
         * 308 means "go on".
         */
        fun client(): OkHttpClient.Builder = OkHttpClient.Builder()
            .followRedirects(false)
            .retryOnConnectionFailure(false)
            .connectTimeout(30, TimeUnit.SECONDS)
            .readTimeout(60, TimeUnit.SECONDS)
            .writeTimeout(60, TimeUnit.SECONDS)
    }
}
