import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import mockwebserver3.SocketEffect
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import javax.net.ServerSocketFactory

/**
 * The parts of Google Drive that uploads use. Session addresses, tokens, file
 * ids and links have [SECRET] in them, so that a test can look for them where
 * they must not be.
 */
class MockDrive {
    class File(val id: String, val details: JSONObject, val bytes: ByteArray, var trashed: Boolean = false) {
        val properties: JSONObject = details.getJSONObject("appProperties")
    }

    private class Upload(val details: JSONObject, val size: Long) {
        val received = ByteArrayOutputStream()
        var file: File? = null
    }

    /** What the app asked for: "about", "find", "trash", "folder", "start", "part" or "status". */
    val steps = mutableListOf<String>()
    val files = mutableListOf<File>()

    /** The owner (`permissionId`) of each access token that is accepted. */
    val owners = mutableMapOf<String, String>()

    /** The folders by id, and whether they are in the trash. */
    val folders = mutableMapOf("folder-$SECRET" to false)

    /**
     * Called for each request, before Drive does anything and outside its lock.
     * An answer that is not null replaces Drive's.
     */
    @Volatile
    var before: (step: String) -> MockResponse? = { null }

    /** Changes what Drive answers, after it has done what was asked. */
    @Volatile
    var after: (step: String, answer: MockResponse) -> MockResponse = { _, answer -> answer }

    /** Keeps only this many bytes of a part. */
    @Volatile
    var keepOfPart: Int = Int.MAX_VALUE

    /** How many requests are between [before] and the end of [after]. */
    private val answering = AtomicInteger()

    private val sessions = mutableMapOf<String, Upload>()
    private var count = 0

    private val server = MockWebServer().apply {
        // Without this each answer with a body takes 40 ms.
        serverSocketFactory = object : ServerSocketFactory() {
            override fun createServerSocket() = object : ServerSocket() {
                override fun accept(): Socket = super.accept().apply { tcpNoDelay = true }
            }
            override fun createServerSocket(port: Int) = error("not used")
            override fun createServerSocket(port: Int, backlog: Int) = error("not used")
            override fun createServerSocket(port: Int, backlog: Int, address: InetAddress?) = error("not used")
        }
        dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                // The server keeps each request with its body until it is taken.
                this@apply.takeRequest()
                answering.incrementAndGet()
                try {
                    return answer(request)
                } finally {
                    answering.decrementAndGet()
                }
            }
        }
        start()
    }
    val url = server.url("/")

    fun close() = server.close()

    /** Waits for the commands that a test gives in [before] and [after]. */
    fun waitForAnswers() {
        while (answering.get() > 0) Thread.sleep(1)
    }

    @Synchronized
    fun stepsOnce(): List<String> = steps.toList().also { steps.clear() }

    @Synchronized
    fun forgetSessions() = sessions.clear()

    @Synchronized
    fun live(): List<File> = files.filter { !it.trashed }

    private fun stepOf(request: RecordedRequest): String {
        val path = request.url.encodedPath
        return when {
            path.startsWith("/session/") ->
                if (request.headers["Content-Range"].orEmpty().startsWith("bytes */")) "status" else "part"
            path == "/upload/drive/v3/files" -> "start"
            path == "/drive/v3/about" -> "about"
            path == "/drive/v3/files" -> "find"
            request.method == "PATCH" -> "trash"
            else -> "folder"
        }
    }

    private fun answer(request: RecordedRequest): MockResponse {
        // The app went away in the middle of the request.
        if (request.failure != null) return MockResponse(code = 500)
        val step = stepOf(request)
        synchronized(this) { steps += step }
        before(step)?.let { return it }
        val answer = synchronized(this) {
            if (step == "part" || step == "status") {
                check(request.headers["Authorization"] == null) { "a token was sent to a session" }
                part(request)
            } else {
                val token = request.headers["Authorization"].orEmpty().removePrefix("Bearer ")
                if (token in owners) api(step, request, owners.getValue(token)) else MockResponse(code = 401)
            }
        }
        return after(step, answer)
    }

    private fun json(value: JSONObject) = MockResponse(body = value.toString())

    private fun describe(file: File) = JSONObject()
        .put("id", file.id)
        .put("size", file.bytes.size.toString())
        .put("webViewLink", "https://drive.example/$SECRET/${file.id}")
        .put("trashed", file.trashed)

    private fun api(step: String, request: RecordedRequest, owner: String): MockResponse {
        val id = request.url.pathSegments.last()
        return when (step) {
            "about" -> json(JSONObject().put("user", JSONObject().put("permissionId", owner)))
            "find" -> {
                val id = Regex("key='osUpload' and value='([^']*)' } and trashed=false$")
                    .find(request.url.queryParameter("q")!!)!!.groupValues[1]
                val found = files.filter { it.properties.getString("osUpload") == id && !it.trashed }
                json(JSONObject().put("files", JSONArray(found.map(::describe))))
            }
            "trash" -> {
                files.first { it.id == id }.trashed = true
                json(JSONObject().put("id", id))
            }
            "folder" -> {
                val trashed = folders[id] ?: return MockResponse(code = 404)
                json(JSONObject().put("id", id).put("trashed", trashed))
            }
            "start" -> {
                val details = JSONObject(request.body!!.utf8())
                if (details.getJSONArray("parents").getString(0) !in folders) return MockResponse(code = 404)
                val key = "$SECRET-${++count}"
                sessions[key] = Upload(details, request.headers["X-Upload-Content-Length"]!!.toLong())
                MockResponse.Builder().addHeader("Location", "${url}session/$key").build()
            }
            else -> error(step)
        }
    }

    private fun part(request: RecordedRequest): MockResponse {
        val upload = sessions[request.url.pathSegments.last()] ?: return MockResponse(code = 404)
        val body = request.body?.toByteArray() ?: ByteArray(0)
        val range = request.headers["Content-Range"]!!
        val total = range.substringAfter('/').toLong()
        check(total == upload.size) { "another size than at the start" }
        if (body.isNotEmpty() && upload.file == null) {
            val start = range.removePrefix("bytes ").substringBefore('-').toLong()
            check(start == upload.received.size().toLong()) { "the part does not go on where Drive is" }
            check(start + body.size == total || body.size % (256 * 1024) == 0) { "part of ${body.size} bytes" }
            upload.received.write(body, 0, minOf(body.size, keepOfPart))
        }
        if (upload.file == null && upload.received.size().toLong() == total) {
            upload.file = File("file-$SECRET-${++count}", upload.details, upload.received.toByteArray())
                .also { files += it }
        }
        upload.file?.let { return json(describe(it)) }
        val have = upload.received.size()
        val answer = MockResponse.Builder().code(308)
        if (have > 0) answer.addHeader("Range", "bytes=0-${have - 1}")
        return answer.build()
    }

    companion object {
        const val SECRET = "sEcReT"

        /** Drive did what was asked, and the connection broke before its answer. */
        fun lost(): MockResponse =
            MockResponse.Builder().onResponseStart(SocketEffect.CloseSocket()).build()

        /** Drive's answer takes [ms]. */
        fun slow(answer: MockResponse, ms: Long): MockResponse =
            answer.newBuilder().headersDelay(ms, TimeUnit.MILLISECONDS).build()

        fun refusal(status: Int, reason: String = "") =
            MockResponse(code = status, body = """{"error":{"errors":[{"reason":"$reason"}]}}""")
    }
}
