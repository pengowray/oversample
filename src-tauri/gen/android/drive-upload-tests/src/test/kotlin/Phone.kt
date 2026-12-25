import com.oversample.app.driveupload.*
import com.oversample.app.driveupload.UploadQueue.Folder
import org.json.JSONObject
import java.io.FileNotFoundException
import java.io.OutputStream
import java.net.InetAddress
import java.net.Socket
import java.util.Collections
import java.util.concurrent.atomic.AtomicLong
import javax.net.SocketFactory
import kotlin.random.Random

/**
 * What the Android app has around the uploads: storage, the Google sign-in,
 * recordings, and a clock. What is here is still there after [restart].
 */
class Phone(val drive: MockDrive) {
    /** The queue's file. */
    @Volatile
    var file: String? = null
    var setAside: String? = null

    /** Called before the file gets this text. An exception stands for a full disk. */
    @Volatile
    var beforeWrite: (String) -> Unit = {}

    val log: MutableList<String> = Collections.synchronizedList(mutableListOf())
    var clock = 1_000_000L
    var onMobileData = false

    val recordings: MutableMap<Source, ByteArray> = Collections.synchronizedMap(mutableMapOf())
    @Volatile
    var opened = 0

    // ── The sign-in ─────────────────────────────────────────────────────

    val accounts = object : Accounts {
        @Volatile override var signedIn = false
        @Volatile override var account: Account? = null
        override fun signIn() { signedIn = true; account = null }
        override fun setAccount(email: String, id: String) {
            account = if (id.isEmpty()) null else Account(email, id)
        }
        override fun signOut() { signedIn = false; account = null }
    }

    /** Google's tokens by email. None: Google wants to show a screen. */
    val google: MutableMap<String, ArrayDeque<String>> = mutableMapOf()
    val refusedTokens = mutableListOf<String>()

    /** Called while Google is asked for a token. */
    var beforeToken: () -> Unit = {}
    private val tokens = object : Tokens {
        override fun token(email: String): String? {
            beforeToken()
            return google[email]?.firstOrNull()
        }
        override fun refused(token: String) {
            refusedTokens += token
            // The last one stays, as in Google's cache.
            google.values.forEach { if (it.size > 1) it.remove(token) }
        }
    }

    /** Google has an account on this phone, and Drive accepts its token. */
    fun addAccount(name: String) {
        val token = "token-${MockDrive.SECRET}-$name"
        google["$name@example.org"] = ArrayDeque(listOf(token))
        drive.owners[token] = name
    }

    /** The user signs in, and the page tells which account it is and its folder. */
    fun signIn(name: String) {
        queue.signedIn()
        queue.setAccount("$name@example.org", name)
        queue.configure(null, Folder(name, "folder-${MockDrive.SECRET}"), null)
    }

    // ── The queue and the worker ────────────────────────────────────────

    /** The worker is enqueued, for mobile data too (true) or not (false). */
    @Volatile
    var enqueued: Boolean? = null

    var schedule: Schedule = object : Schedule {
        override fun enqueue(mobileData: Boolean) { enqueued = mobileData }
        override fun enqueueNext(mobileData: Boolean) = enqueue(mobileData)
        override fun cancel() { enqueued = null }
    }

    var queue = newQueue()
        private set

    private fun newQueue() = UploadQueue(
        object : QueueStore {
            override fun read() = file
            override fun write(text: String) {
                beforeWrite(text)
                file = text
            }
            override fun setAside() { setAside = file; file = null }
            override fun deleteSetAside() { setAside = null }
        },
        accounts,
        object : Schedule {
            override fun enqueue(mobileData: Boolean) = schedule.enqueue(mobileData)
            override fun enqueueNext(mobileData: Boolean) = schedule.enqueueNext(mobileData)
            override fun cancel() = schedule.cancel()
        },
        { log += it },
        { clock },
    )

    /** The app's process ended and starts again. */
    fun restart() { queue = newQueue() }

    /** When (`System.nanoTime`) the app last began to send bytes that did go out. */
    val lastSent = AtomicLong()

    private val http = DriveUploader.client().socketFactory(object : SocketFactory() {
        override fun createSocket() = object : Socket() {
            override fun getOutputStream(): OutputStream {
                val out = super.getOutputStream()
                return object : OutputStream() {
                    override fun write(byte: Int) = write(byteArrayOf(byte.toByte()), 0, 1)
                    override fun write(bytes: ByteArray, from: Int, count: Int) {
                        val start = System.nanoTime()
                        out.write(bytes, from, count)
                        lastSent.accumulateAndGet(start, ::maxOf)
                    }
                    override fun flush() = out.flush()
                    override fun close() = out.close()
                }
            }
        }
        override fun createSocket(host: String, port: Int) = error("not used")
        override fun createSocket(host: String, port: Int, local: InetAddress, localPort: Int) = error("not used")
        override fun createSocket(host: InetAddress, port: Int) = error("not used")
        override fun createSocket(host: InetAddress, port: Int, local: InetAddress, localPort: Int) = error("not used")
    }).build()

    /** Without this, OkHttp keeps the connections, and with them this object, for minutes. */
    fun close() = http.connectionPool.evictAll()

    fun uploader(run: UploadQueue.Run) = DriveUploader(
        queue, run, tokens,
        object : Recordings {
            override fun open(source: Source): OpenRecording {
                opened += 1
                val bytes = recordings[source] ?: throw FileNotFoundException(source.address)
                return object : OpenRecording {
                    override val size = bytes.size.toLong()
                    override fun read(position: Long, into: ByteArray, count: Int): Int {
                        check(into.size <= 64 * 1024) { "a part is read into one array" }
                        val left = bytes.size - position.toInt()
                        if (left <= 0) return -1
                        // A file can give less than was asked for.
                        val n = minOf(left, count, 50_000)
                        bytes.copyInto(into, 0, position.toInt(), position.toInt() + n)
                        return n
                    }
                    override fun close() {}
                }
            }
        },
        http, { onMobileData }, { log += it }, { clock },
        pauseMs = 1, google = drive.url,
    )

    /** One run of the worker on this thread. Returns whether it is to run again later. */
    fun work(run: UploadQueue.Run = UploadQueue.Run()): Boolean {
        enqueued = null
        // The queue can end a request before the command that did it has returned.
        return uploader(run).upload().also { drive.waitForAnswers() }
    }

    // ── Recordings ──────────────────────────────────────────────────────

    /** A recording of [size] bytes in the file [name], as an entry that the page adds. */
    fun recording(
        name: String,
        size: Int = 1000,
        account: String = "ann",
        kind: Source.Kind = Source.Kind.PATH,
        tried: Boolean = false,
    ): Entry {
        val address = if (kind == Source.Kind.PATH) "/data/recordings/$name.wav" else "content://media/$name"
        val source = Source(kind, address)
        recordings[source] = Random(name.hashCode()).nextBytes(size)
        clock += 1
        return Entry(
            "id-$name", account, "$name.wav", size.toLong(), source, "1.500", "384000", clock, tried = tried,
        )
    }

    fun bytes(name: String): ByteArray =
        recordings.entries.first { it.key.address.substringAfterLast('/').removeSuffix(".wav") == name }.value

    // ── What the page sees ──────────────────────────────────────────────

    fun state(): JSONObject = queue.answer().also {
        check(it.length() == 5)
        // The page gets the id and the link of a finished upload, and nothing else.
        val rest = JSONObject(it, "entries", "current", "hold", "unreachable").toString()
        if (MockDrive.SECRET in rest || "session" in rest) answerWithSecret = rest
    }

    /** An answer of [state] that had what it must not have. */
    @Volatile
    var answerWithSecret: String? = null

    fun entry(name: String): JSONObject? =
        state().getJSONArray("entries").map { it as JSONObject }.find { it.getString("id") == "id-$name" }

    fun stopped(name: String): String? = entry(name)!!.let { if (it.isNull("stopped")) null else it.getString("stopped") }
    fun hold(): String = state().getString("hold")
    fun unreachable(): Boolean = state().getBoolean("unreachable")
    fun done(): List<String> =
        state().getJSONArray("done").map { (it as JSONObject).getString("id") }
}
