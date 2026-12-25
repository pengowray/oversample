package com.oversample.app.driveupload

import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/** The file that keeps the queue. It has the addresses of upload sessions. */
interface QueueStore {
    /** Null: there is none yet. */
    fun read(): String?

    /** Replaces the file. Returns when the new text is on disk. */
    fun write(text: String)

    /** Renames the file, which can't be understood. */
    fun setAside()

    /** Deletes the file that [setAside] renamed. */
    fun deleteSetAside()
}

data class Account(val email: String, val id: String)

/** The Google sign-in, as the app remembers it. */
interface Accounts {
    val signedIn: Boolean

    /** Null: signed out, or Drive has not said yet which account it is. */
    val account: Account?

    /** Remembers a new sign-in. It can be another account, so the old one is forgotten. */
    fun signIn()

    fun setAccount(email: String, id: String)

    fun signOut()
}

/** Starts the worker (WorkManager). */
interface Schedule {
    /** Has the worker run as soon as there is a network it may use, in place of the one now. */
    fun enqueue(mobileData: Boolean)

    /** Has new work begin some time after the run that calls this. */
    fun enqueueNext(mobileData: Boolean)

    fun cancel()
}

/**
 * The recordings to upload, the settings for it, and which run of the worker is
 * uploading. There is one object in the app's process. The page changes it
 * through the plugin while a run uploads, so everything here is under one lock,
 * and every change is on disk before the call returns. A change that can't be
 * written is not made, except one that forbids mobile data ([configure]).
 *
 * A command that leaves something to upload enqueues the worker, unless a run is
 * at work that will find the entry. For that, a run that finds nothing left ends
 * in the same locked step ([nextOrEnd], [hold]).
 */
class UploadQueue(
    private val store: QueueStore,
    private val accounts: Accounts,
    private val schedule: Schedule,
    private val log: (String) -> Unit,
    private val now: () -> Long = System::currentTimeMillis,
) {
    /** Why no recording is uploaded until the user or the page has done something. */
    enum class Hold(val key: String) {
        NONE("none"),

        /** Google wants the user to sign in again. */
        NEEDS_SIGN_IN("needsSignIn"),

        /** The page has to look up the "recordings" folder, or make it. */
        FOLDER_NEEDED("folderNeeded"),

        /** The "Oversample" folder is gone, and the user has to say what to do. */
        FOLDER_MISSING("folderMissing"),
    }

    /** The "recordings" folder of an account. */
    data class Folder(val account: String, val id: String)

    /** An upload that ended, until the page has seen it. */
    private data class Done(val id: String, val driveId: String, val link: String?)

    private data class State(
        val entries: List<Entry> = emptyList(),
        val mobileData: Boolean = false,
        val folder: Folder? = null,
        val hold: Hold = Hold.NONE,
        /** The last request got no useful answer. */
        val unreachable: Boolean = false,
        val done: List<Done> = emptyList(),
    )

    /** One run of the worker. */
    class Run {
        internal var stopping = false
        internal var entryId: String? = null

        /** Ends the request that is under way. */
        internal var cancel: (() -> Unit)? = null
    }

    /** What a run uploads next. */
    class Job(val entry: Entry, val account: Account)

    enum class Added(val key: String) {
        ADDED("added"), QUEUED("queued"), DONE("done"), DROPPED("dropped")
    }

    private val lock = ReentrantLock()
    private val stopped = lock.newCondition()

    /** Held by the run that uploads, so that there is one at a time. */
    private val oneRun = ReentrantLock()

    /** Held while the worker is enqueued, so that the last one has the latest setting. */
    private val scheduling = Any()

    private var loaded: State? = null

    /** The file does not have [loaded], because it could not be written. */
    private var unsaved = false
    private var run: Run? = null

    private val state: State
        get() = loaded ?: load().also { loaded = it }

    private fun load(): State {
        val text = store.read() ?: return State()
        return try {
            stateOf(JSONObject(text))
        } catch (e: Exception) {
            log("The upload queue can't be read and starts empty")
            store.setAside()
            State()
        }
    }

    private fun save(next: State) {
        if (next == state && !unsaved) return
        store.write(json(next).toString())
        loaded = next
        unsaved = false
    }

    private fun saveEntries(change: (Entry) -> Entry) =
        save(state.copy(entries = state.entries.map(change)))

    // ── Commands of the page ────────────────────────────────────────────

    /** Runs [change] in the lock, then enqueues the worker if it is needed. */
    private fun <T> command(change: () -> T): T {
        val (answer, needed) = lock.withLock {
            val answer = change()
            val idle = run.let { it == null || it.stopping }
            answer to (idle && next() != null)
        }
        if (needed) {
            synchronized(scheduling) {
                schedule.enqueue(lock.withLock { state.mobileData })
            }
        }
        return answer
    }

    /** Puts [entry] in the queue. Returns what became of it, and its id there. */
    fun add(entry: Entry): Pair<Added, String> = command {
        val same = state.entries.find { it.id == entry.id || it.source == entry.source }
        when {
            state.done.any { it.id == entry.id } -> Added.DONE to entry.id
            same != null -> {
                if (entry.tried) saveEntries { if (it.id == same.id) it.copy(tried = true) else it }
                Added.QUEUED to same.id
            }
            entry.account.isEmpty() && !accounts.signedIn -> Added.DROPPED to entry.id
            else -> {
                val account = entry.account.ifEmpty { accounts.account?.id.orEmpty() }
                save(state.copy(entries = state.entries + entry.copy(account = account)))
                Added.ADDED to entry.id
            }
        }
    }

    /**
     * Takes [id] out of the queue. Returns whether Drive can have the file, or
     * have it soon.
     */
    fun remove(id: String): Boolean {
        val (mayBeInDrive, cancel) = lock.withLock {
            val tried = state.entries.any { it.id == id && it.tried }
            val done = state.done.any { it.id == id }
            save(
                state.copy(
                    entries = state.entries.filter { it.id != id },
                    done = state.done.filter { it.id != id },
                )
            )
            (tried || done) to run?.takeIf { it.entryId == id }?.cancel
        }
        cancel?.invoke()
        return mayBeInDrive
    }

    /** Tries the uploads that stopped once more, and doesn't wait for the next try. */
    fun retry() = command { saveEntries { it.copy(stopped = null, news = false) } }

    /** The recording that was the file [name] in the app's folder is now at [address]. */
    fun moved(name: String, address: String) = lock.withLock {
        val kind = if (address.startsWith("content://")) Source.Kind.SHARED else Source.Kind.PATH
        saveEntries {
            val same = it.source.kind == Source.Kind.PATH &&
                it.source.address.substringAfterLast('/') == name
            // The content is the same, so the session goes on.
            if (same) it.copy(source = Source(kind, address)) else it
        }
    }

    /** Null: as it was. */
    fun configure(mobileData: Boolean?, folder: Folder?, folderMissing: Boolean?) {
        var cancel: (() -> Unit)? = null
        var notWritten: Exception? = null
        try {
            command {
                val before = state
                var next = before
                if (mobileData != null) next = next.copy(mobileData = mobileData)
                if (folder != null) {
                    val solved = next.hold == Hold.FOLDER_NEEDED || next.hold == Hold.FOLDER_MISSING
                    next = next.copy(folder = folder, hold = if (solved) Hold.NONE else next.hold)
                }
                if (folderMissing == true) {
                    next = next.copy(hold = Hold.FOLDER_MISSING)
                } else if (folderMissing == false && next.hold == Hold.FOLDER_MISSING) {
                    next = next.copy(hold = Hold.NONE)
                }
                try {
                    save(next)
                } catch (e: Exception) {
                    if (mobileData != false) throw e
                    // Mobile data can cost the user money, so its use ends in any
                    // case. The next change that can be written has this one too.
                    loaded = before.copy(mobileData = false)
                    unsaved = true
                    notWritten = e
                }
                // The worker has to wait for another kind of network now.
                if (state.mobileData != before.mobileData) cancel = halt(run)
            }
        } finally {
            cancel?.invoke()
        }
        notWritten?.let { throw it }
    }

    /** The page has shown the results of [ids]. */
    fun seen(ids: Set<String>) = lock.withLock {
        save(
            state.copy(
                entries = state.entries.map { if (it.id in ids) it.copy(news = false) else it },
                done = state.done.filter { it.id !in ids },
            )
        )
    }

    /** The queue for the page, without the addresses of upload sessions. */
    fun answer(): JSONObject = lock.withLock {
        val current = run?.takeIf { !it.stopping }?.entryId
            ?.let { id -> state.entries.find { it.id == id && it.stopped == null } }
        JSONObject()
            .put("entries", JSONArray(state.entries.map {
                JSONObject()
                    .put("id", it.id)
                    .put("name", it.name)
                    .put("account", it.account)
                    .put("stopped", it.stopped?.key ?: JSONObject.NULL)
                    .put("news", it.news)
            }))
            .put("current", current?.let {
                JSONObject().put("id", it.id).put("percent", percent(it.have, it.size))
            } ?: JSONObject.NULL)
            .put("hold", state.hold.key)
            .put("unreachable", state.unreachable)
            .put("done", JSONArray(state.done.map {
                JSONObject()
                    .put("id", it.id)
                    .put("driveId", it.driveId)
                    .put("link", it.link ?: JSONObject.NULL)
            }))
    }

    // ── The sign-in ─────────────────────────────────────────────────────

    /** The user signed in. Which account it is comes later ([setAccount]). */
    fun signedIn() {
        lock.withLock {
            accounts.signIn()
            halt(run)
        }?.invoke()
        lock.withLock { save(state.copy(entries = withAccount())) }
    }

    /** Drive says that the signed-in account is [email], with [id]. */
    fun setAccount(email: String, id: String) = command {
        if (accounts.signedIn && email.isNotEmpty()) {
            accounts.setAccount(email, id)
            val hold = state.hold.takeIf { it != Hold.NEEDS_SIGN_IN } ?: Hold.NONE
            val entries = state.entries.map { if (it.account.isEmpty()) it.copy(account = id) else it }
            save(state.copy(entries = entries, hold = hold))
        }
    }

    /**
     * Signs out. The entries stay for the next time that the same account signs
     * in. Without a session, a copy that Drive has by then is found by the
     * entry's id.
     */
    fun signedOut() {
        lock.withLock {
            accounts.signOut()
            halt(run)
        }?.invoke()
        try {
            lock.withLock {
                store.deleteSetAside()
                save(
                    state.copy(
                        entries = withAccount().map { it.copy(session = null, have = 0) },
                        folder = null,
                        hold = Hold.NONE,
                        unreachable = false,
                    )
                )
            }
        } finally {
            synchronized(scheduling) { schedule.cancel() }
        }
    }

    /** The entries without those of which nobody knows any more whose they are. */
    private fun withAccount() = state.entries.filter { it.account.isNotEmpty() }

    // ── The worker ──────────────────────────────────────────────────────

    /** Runs [upload] when no other run uploads any more. */
    fun <T> uploading(run: Run, upload: () -> T): T = oneRun.withLock {
        lock.withLock { this.run = run }
        try {
            upload()
        } finally {
            lock.withLock { if (this.run === run) this.run = null }
        }
    }

    /** Has [run] end soon: Android stops the worker. */
    fun stop(run: Run) {
        lock.withLock { halt(run) }?.invoke()
    }

    /** Goes on with new work after the one that is running, and not with a retry of it. */
    fun goOnLater() = synchronized(scheduling) {
        schedule.enqueueNext(lock.withLock { state.mobileData })
    }

    /** Returns what ends the request of [run], to be called outside the lock. */
    private fun halt(run: Run?): (() -> Unit)? {
        run?.stopping = true
        stopped.signalAll()
        return run?.cancel
    }

    private fun next(): Entry? =
        accounts.account?.takeIf { state.hold == Hold.NONE }?.let { nextEntry(state.entries, it.id) }

    /** What [run] uploads now. Null: nothing, and the run has ended. */
    fun nextOrEnd(run: Run): Job? = lock.withLock {
        val entry = next().takeIf { !run.stopping }
        val account = accounts.account
        if (entry == null || account == null) {
            end(run)
            return@withLock null
        }
        if (folder() == null) {
            save(state.copy(hold = Hold.FOLDER_NEEDED))
            end(run)
            return@withLock null
        }
        run.entryId = entry.id
        Job(entry, account)
    }

    private fun end(run: Run) {
        run.entryId = null
        if (this.run === run) this.run = null
    }

    /** The folder for the signed-in account's recordings. */
    fun folder(): Folder? =
        lock.withLock { state.folder?.takeIf { it.account == accounts.account?.id } }

    /** Entry [id], if [run] may go on with it. */
    private fun entry(run: Run, id: String): Entry? =
        state.entries.find { it.id == id && it.account == accounts.account?.id }
            ?.takeIf { !run.stopping }

    enum class Start { YES, NO, ON_MOBILE_DATA }

    /**
     * Asks whether [run] may send a request for entry [id], and keeps [cancel],
     * which ends it. [onMobile]: it would go over mobile data. After NO, the run
     * goes on with [nextOrEnd].
     */
    fun startCall(run: Run, id: String, onMobile: Boolean, cancel: () -> Unit): Start =
        lock.withLock {
            when {
                entry(run, id) == null || state.hold != Hold.NONE -> Start.NO
                onMobile && !state.mobileData -> Start.ON_MOBILE_DATA
                else -> {
                    run.cancel = cancel
                    Start.YES
                }
            }
        }

    fun endCall(run: Run) = lock.withLock { run.cancel = null }

    /**
     * Changes entry [id] and returns it. Null: nothing is changed, because the
     * entry is gone or [run] is to end.
     */
    fun update(run: Run, id: String, change: (Entry) -> Entry = { it }): Entry? = lock.withLock {
        val changed = entry(run, id)?.let(change) ?: return@withLock null
        saveEntries { if (it.id == id) changed else it }
        changed
    }

    /** Drive has all of [id]. */
    fun finish(run: Run, id: String, driveId: String, link: String?) = lock.withLock {
        if (entry(run, id) == null) return@withLock
        save(
            state.copy(
                entries = state.entries.filter { it.id != id },
                done = state.done + Done(id, driveId, link),
            )
        )
    }

    /** Entry [id] is not tried again until [retry]. */
    fun stopEntry(run: Run, id: String, why: Stopped) = lock.withLock {
        val entry = entry(run, id) ?: return@withLock
        when (why) {
            Stopped.REFUSED -> saveEntries {
                if (it.id == id) it.copy(stopped = why, news = true) else it
            }
            // A full Drive takes none of the others either.
            Stopped.FULL -> saveEntries {
                val also = it.account == entry.account && it.stopped == null
                if (also) it.copy(stopped = why, news = true) else it
            }
            // Its disk or folder can come back, so it is tried for a week. The
            // user is told the first time.
            Stopped.UNREADABLE -> {
                val since = entry.unreadableMs ?: now()
                val stopped = entry.copy(
                    stopped = why,
                    unreadableMs = since,
                    news = entry.unreadableMs == null,
                )
                if (stopped.isGone(now())) {
                    log("A recording could not be read for a week and is not uploaded")
                    save(state.copy(entries = state.entries.filter { it.id != id }))
                } else {
                    saveEntries { if (it.id == id) stopped else it }
                }
            }
        }
    }

    /**
     * Ends [run], because nothing can be uploaded until [why] is solved.
     * [folder]: the folder that Drive does not have. Nothing is held if the page
     * has set another one by now.
     */
    fun hold(run: Run, why: Hold, folder: Folder? = null) = lock.withLock {
        if (run.stopping || state.hold != Hold.NONE) return@withLock
        if (folder != null && folder != folder()) return@withLock
        save(state.copy(hold = why))
        end(run)
    }

    fun setUnreachable(run: Run, unreachable: Boolean) = lock.withLock {
        if (!run.stopping) save(state.copy(unreachable = unreachable))
    }

    /** Waits, but not longer than until [run] is to end. */
    fun pause(run: Run, ms: Long) = lock.withLock {
        var left = TimeUnit.MILLISECONDS.toNanos(ms)
        while (left > 0 && !run.stopping) left = stopped.awaitNanos(left)
    }

    // ── The file ────────────────────────────────────────────────────────

    private fun json(state: State): JSONObject = JSONObject()
        .put("entries", JSONArray(state.entries.map { e ->
            JSONObject()
                .put("id", e.id)
                .put("account", e.account)
                .put("name", e.name)
                .put("size", e.size)
                .put("source", JSONObject().put("kind", e.source.kind.key).put("address", e.source.address))
                // `put` leaves out a value that is null.
                .put("seconds", e.seconds)
                .put("sampleRate", e.sampleRate)
                .put("queuedMs", e.queuedMs)
                .put("tried", e.tried)
                .put("session", e.session?.let {
                    JSONObject().put("url", it.url).put("startedMs", it.startedMs).put("failed", it.failed)
                })
                .put("have", e.have)
                .put("unreadableMs", e.unreadableMs)
                .put("stopped", e.stopped?.key)
                .put("news", e.news)
        }))
        .put("settings", JSONObject()
            .put("mobileData", state.mobileData)
            .put("folderAccount", state.folder?.account)
            .put("folderId", state.folder?.id))
        .put("hold", state.hold.key)
        .put("unreachable", state.unreachable)
        .put("done", JSONArray(state.done.map {
            JSONObject().put("id", it.id).put("driveId", it.driveId).put("link", it.link)
        }))

    private fun stateOf(json: JSONObject): State {
        val settings = json.getJSONObject("settings")
        return State(
            entries = json.getJSONArray("entries").objects().map { e ->
                val source = e.getJSONObject("source")
                Entry(
                    id = e.getString("id"),
                    account = e.getString("account"),
                    name = e.getString("name"),
                    size = e.getLong("size"),
                    source = Source(
                        Source.Kind.entries.first { it.key == source.getString("kind") },
                        source.getString("address"),
                    ),
                    seconds = e.text("seconds"),
                    sampleRate = e.text("sampleRate"),
                    queuedMs = e.getLong("queuedMs"),
                    tried = e.getBoolean("tried"),
                    session = e.optJSONObject("session")?.let {
                        Session(it.getString("url"), it.getLong("startedMs"), it.getInt("failed"))
                    },
                    have = e.getLong("have"),
                    unreadableMs = if (e.has("unreadableMs")) e.getLong("unreadableMs") else null,
                    stopped = e.text("stopped")?.let { key -> Stopped.entries.first { it.key == key } },
                    news = e.getBoolean("news"),
                )
            },
            mobileData = settings.getBoolean("mobileData"),
            folder = settings.text("folderId")?.let { Folder(settings.getString("folderAccount"), it) },
            hold = Hold.entries.first { it.key == json.getString("hold") },
            unreachable = json.getBoolean("unreachable"),
            done = json.getJSONArray("done").objects().map {
                Done(it.getString("id"), it.getString("driveId"), it.text("link"))
            },
        )
    }
}

internal fun JSONArray.objects(): List<JSONObject> = (0 until length()).map { getJSONObject(it) }

/** Android's `optString` gives "null" for a JSON null. */
internal fun JSONObject.text(name: String): String? = if (isNull(name)) null else get(name).toString()
