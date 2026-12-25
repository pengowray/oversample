/**
 * Rules for uploading a recording to Google Drive in parts, the same ones as in
 * `src/cloud/rules/upload.rs`, which explains how Drive's resumable upload
 * works. The tests of both read `src/cloud/rules/upload_cases.json`.
 *
 * Nothing in this folder uses Android, so that its tests run without a phone
 * (`src-tauri/gen/android/drive-upload-tests`).
 */
package com.oversample.app.driveupload

/** Drive takes multiples of 256 KiB only, except for the last part. */
const val PART_BYTES = 8L * 1024 * 1024

private const val DAY_MS = 24L * 3600 * 1000

/** Drive forgets a session after a week. An older one is not asked about. */
const val SESSION_MAX_AGE_MS = 13 * DAY_MS / 2

/** A recording whose file could not be read for this long leaves the queue. */
private const val UNREADABLE_MAX_MS = 7 * DAY_MS

/** Where a recording's WAV is. */
data class Source(val kind: Kind, val address: String) {
    enum class Kind(val key: String) {
        /** A file on this device, as a path. */
        PATH("path"),

        /** A recording in Android's shared storage (`content://`). */
        SHARED("shared"),
    }
}

/**
 * The upload session of a recording. Whoever has [url] can write to the file, so
 * it must not get into a log or an answer to the page.
 */
data class Session(
    val url: String,
    val startedMs: Long,
    /** Tries in a row that Drive answered with "later". */
    val failed: Int = 0,
) {
    override fun toString() = "Session"
}

/** Why an upload stopped. It is tried again after `retry`. */
enum class Stopped(val key: String) {
    /** The Drive storage is full. */
    FULL("full"),

    /** Drive refused the upload. */
    REFUSED("refused"),

    /** The recording's file can't be read. */
    UNREADABLE("unreadable"),
}

/** A recording that is to be uploaded. */
data class Entry(
    val id: String,
    /**
     * The Google account it goes to (its Drive `permissionId`). Empty: the one
     * that is signed in, whose id is not known yet.
     */
    val account: String,
    /** File name in Drive. */
    val name: String,
    val size: Long,
    val source: Source,
    /** Length and sample rate, as the text of the Drive file's properties. */
    val seconds: String?,
    val sampleRate: String?,
    val queuedMs: Long,
    /**
     * An upload was started before. Drive can then have the whole file,
     * although its last answer never came.
     */
    val tried: Boolean = false,
    val session: Session? = null,
    /** How many bytes Drive had at its last answer in [session]. */
    val have: Long = 0,
    /** When its file could not be read for the first time, if it still can't. */
    val unreadableMs: Long? = null,
    val stopped: Stopped? = null,
    /** The page has not told the user yet that the upload stopped. */
    val news: Boolean = false,
) {
    /** The session to go on with at [nowMs], if there is one Drive still knows. */
    fun usableSession(nowMs: Long): Session? =
        session?.takeIf { nowMs - it.startedMs < SESSION_MAX_AGE_MS }

    /** Whether to give up on the recording, whose file can't be read at [nowMs] either. */
    fun isGone(nowMs: Long): Boolean =
        unreadableMs != null && nowMs - unreadableMs > UNREADABLE_MAX_MS
}

class Part(val start: Long, val length: Long)

/** The bytes to send next, when Drive has [have] of [size]. */
fun nextPart(have: Long, size: Long): Part {
    val start = minOf(have, size)
    return Part(start, minOf(PART_BYTES, size - start))
}

/** `Content-Range` of a part. */
fun contentRange(part: Part, size: Long): String =
    "bytes ${part.start}-${part.start + part.length - 1}/$size"

/** `Content-Range` of the question how much Drive has. */
fun statusRange(size: Long): String = "bytes */$size"

/**
 * How many bytes Drive has, from the `Range` of a 308 reply ("bytes=0-999" is
 * 1000 bytes). No `Range`: none. Null: not understood.
 */
fun bytesHeld(range: String?): Long? {
    if (range == null) return 0
    val text = range.trim()
    if (!text.startsWith("bytes=0-")) return null
    return text.removePrefix("bytes=0-").toLongOrNull()?.plus(1)
}

/** What a reply to a part, or to the question how much Drive has, means. */
sealed interface PartReply {
    /** Drive has this many bytes and wants the rest. */
    data class Have(val bytes: Long) : PartReply

    /** The file is complete. */
    data object Done : PartReply

    /** Drive does not know the session (any more): start a new one. */
    data object SessionGone : PartReply

    /** Worth trying again later. */
    data object TryLater : PartReply

    /** The access token has to be renewed. */
    data object TokenRefused : PartReply
    data object Full : PartReply
    data object Refused : PartReply
}

fun partReply(status: Int, range: String?, body: String): PartReply = when {
    status == 200 || status == 201 -> PartReply.Done
    status == 308 -> bytesHeld(range)?.let { PartReply.Have(it) } ?: PartReply.SessionGone
    status == 401 -> PartReply.TokenRefused
    status == 403 && "storageQuotaExceeded" in body -> PartReply.Full
    // "rateLimitExceeded" and "userRateLimitExceeded"
    status == 403 && "ateLimitExceeded" in body -> PartReply.TryLater
    status == 404 || status == 410 -> PartReply.SessionGone
    status == 408 || status == 429 || status in 500..599 -> PartReply.TryLater
    else -> PartReply.Refused
}

/** A percentage of [size], 99 at most: 100 would read as uploaded. */
fun percent(have: Long, size: Long): Int =
    if (size <= 0) 0 else minOf(have.toDouble() / size * 100, 99.0).toInt()

/** The recording to upload next for [account]: the oldest that has not stopped. */
fun nextEntry(entries: List<Entry>, account: String): Entry? =
    entries.filter { it.account == account && it.stopped == null }
        .minWithOrNull(compareBy({ it.queuedMs }, { it.id }))
