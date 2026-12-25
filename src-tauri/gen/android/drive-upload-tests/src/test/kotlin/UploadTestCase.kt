import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse

/** A phone on which "ann" is signed in, and her Drive. */
abstract class UploadTestCase {
    val drive = MockDrive()
    val phone = Phone(drive).apply {
        addAccount("ann")
        addAccount("ben")
        signIn("ann")
    }
    val queue get() = phone.queue

    /** Drive has recording [name] once, with all its bytes. */
    fun assertUploaded(name: String) {
        val files = drive.live().filter { it.properties.getString("osUpload") == "id-$name" }
        assertEquals("files of $name in Drive", 1, files.size)
        assertArrayEquals(phone.bytes(name), files[0].bytes)
    }

    fun secretsIn(text: String?) = MockDrive.SECRET in text.orEmpty()

    @After
    fun `no secret is in the log or in an answer to the page`() {
        drive.close()
        phone.state()
        phone.log.toList().forEach { line ->
            assertFalse(line, secretsIn(line) || "http" in line || "@" in line || "id-" in line || ".wav" in line)
        }
        // The page gets the id and the link of a finished upload, and nothing else.
        phone.answers.toList().forEach { text ->
            val answer = org.json.JSONObject(text)
            answer.remove("done")
            assertFalse(answer.toString(), secretsIn(answer.toString()) || "session" in answer.toString())
        }
    }
}
