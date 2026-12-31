import com.oversample.app.driveupload.*
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** The cases that the Rust rules are tested with too. */
class UploadRulesTest {
    private val all = JSONObject(File(System.getProperty("uploadCases")).readText())

    private fun each(name: String, check: (JSONObject) -> Unit) {
        val list = all.getJSONArray(name)
        assertTrue(list.length() > 0)
        for (i in 0 until list.length()) check(list.getJSONObject(i))
    }

    private fun JSONObject.long(name: String) = if (isNull(name)) null else getLong(name)

    private fun entry(id: String, account: String, queuedMs: Long) = Entry(
        id, account, "$id.wav", 1000, Source(Source.Kind.PATH, "/rec/$id.wav"), null, null, queuedMs,
    )

    @Test
    fun `parts and ranges`() {
        each("nextPart") {
            val part = nextPart(it.getLong("have"), it.getLong("size"))
            assertEquals("$it", it.getLong("start") to it.getLong("length"), part.start to part.length)
        }
        each("contentRange") {
            val part = Part(it.getLong("start"), it.getLong("length"))
            assertEquals(it.getString("text"), contentRange(part, it.getLong("size")))
        }
        each("statusRange") { assertEquals(it.getString("text"), statusRange(it.getLong("size"))) }
        each("bytesHeld") {
            val range = if (it.isNull("range")) null else it.getString("range")
            assertEquals("$it", it.long("bytes"), bytesHeld(range))
        }
        assertEquals(0L, PART_BYTES % (256 * 1024))
    }

    @Test
    fun replies() = each("partReply") {
        val range = if (it.isNull("range")) null else it.getString("range")
        val want = when (val reply = it.getString("reply")) {
            "have" -> PartReply.Have(it.getLong("bytes"))
            "done" -> PartReply.Done
            "sessionGone" -> PartReply.SessionGone
            "tryLater" -> PartReply.TryLater
            "tokenRefused" -> PartReply.TokenRefused
            "full" -> PartReply.Full
            "refused" -> PartReply.Refused
            else -> error(reply)
        }
        assertEquals("$it", want, partReply(it.getInt("status"), range, it.getString("body")))
    }

    @Test
    fun percentages() = each("percent") {
        assertEquals("$it", it.getInt("percent"), percent(it.getLong("have"), it.getLong("size")))
    }

    @Test
    fun `ages of sessions and of files that can't be read`() {
        each("sessionUsable") {
            val e = entry("a", "1", 0).copy(session = Session("https://example.org/s", it.getLong("startedMs")))
            assertEquals("$it", it.getBoolean("usable"), e.usableSession(it.getLong("nowMs")) != null)
        }
        each("givenUp") {
            val e = entry("a", "1", 0).copy(unreadableMs = it.long("unreadableMs"))
            assertEquals("$it", it.getBoolean("givenUp"), e.isGone(it.getLong("nowMs")))
        }
    }

    @Test
    fun `the next entry`() = each("nextEntry") {
        val list = it.getJSONArray("entries")
        val entries = (0 until list.length()).map { i ->
            val e = list.getJSONObject(i)
            entry(e.getString("id"), e.getString("account"), e.getLong("queuedMs"))
                .copy(stopped = if (e.getBoolean("stopped")) Stopped.REFUSED else null)
        }
        val want = if (it.isNull("next")) null else it.getString("next")
        assertEquals("$it", want, nextEntry(entries, it.getString("account"))?.id)
    }
}
