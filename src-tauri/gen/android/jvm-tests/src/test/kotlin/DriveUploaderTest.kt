import com.oversample.app.driveupload.*
import com.oversample.app.driveupload.UploadQueue.Added
import com.oversample.app.driveupload.UploadQueue.Folder
import mockwebserver3.MockResponse
import okhttp3.Dns
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.InetAddress

private const val MIB = 1024 * 1024
private val FOLDER = "folder-${MockDrive.SECRET}"

/** Runs of the worker against a mock Drive. */
class DriveUploaderTest : UploadTestCase() {

    // ── An upload ───────────────────────────────────────────────────────

    @Test
    fun `a recording is uploaded in parts, with its details`() {
        assertEquals(Added.ADDED to "id-a", queue.add(phone.recording("a", 16 * MIB + 5)))
        assertEquals(false, phone.enqueued)
        val percents = mutableListOf<Int>()
        drive.before = { step ->
            if (step == "part") percents += phone.state().getJSONObject("current").getInt("percent")
            null
        }

        assertFalse(phone.work())

        assertUploaded("a")
        assertEquals(listOf("about", "folder", "start", "part", "part", "part"), drive.stepsOnce())
        assertEquals(listOf(0, 49, 99), percents)
        val details = drive.files[0].details
        assertEquals("a.wav", details.getString("name"))
        assertEquals("audio/wav", details.getString("mimeType"))
        assertEquals(listOf(FOLDER), details.getJSONArray("parents").toList())
        assertEquals(
            mapOf("osKind" to "recording", "osUpload" to "id-a", "osSeconds" to "1.500", "osRate" to "384000"),
            details.getJSONObject("appProperties").toMap(),
        )
        val done = phone.state().getJSONArray("done").getJSONObject(0)
        assertEquals("id-a", done.getString("id"))
        assertEquals(drive.files[0].id, done.getString("driveId"))
        assertTrue(done.getString("link").endsWith(drive.files[0].id))
        assertNull(phone.entry("a"))
        assertTrue(phone.state().isNull("current"))
        queue.seen(setOf("id-a"))
        assertEquals(emptyList<String>(), phone.done())
    }

    @Test
    fun `without a readable header the length and rate are left out`() {
        queue.add(phone.recording("a").copy(seconds = null, sampleRate = null))
        phone.work()
        assertEquals(setOf("osKind", "osUpload"), drive.files[0].properties.keySet())
    }

    @Test
    fun `the oldest is first, and an entry of another account waits`() {
        val old = phone.recording("old")
        queue.add(phone.recording("new"))
        queue.add(phone.recording("ben's", account = "ben"))
        queue.add(old)
        assertFalse(phone.work())
        assertEquals(listOf("id-old", "id-new"), phone.done())
        assertNull(phone.stopped("ben's"))
    }

    // ── Breaks ──────────────────────────────────────────────────────────

    @Test
    fun `after a break the upload goes on where Drive is`() {
        queue.add(phone.recording("a", 9 * MIB))
        drive.keepOfPart = 3 * MIB
        drive.after = { step, answer -> if (step == "part") MockDrive.lost() else answer }
        assertTrue(phone.work())
        assertTrue(phone.unreachable())
        assertEquals(listOf("about", "folder", "start", "part"), drive.stepsOnce())

        drive.keepOfPart = Int.MAX_VALUE
        drive.after = { _, answer -> answer }
        phone.restart()
        assertFalse(phone.work())
        assertUploaded("a")
        assertEquals(listOf("about", "status", "part"), drive.stepsOnce())
        assertFalse(phone.unreachable())
    }

    @Test
    fun `an upload whose last answer is lost makes one file`() {
        queue.add(phone.recording("a"))
        drive.after = { step, answer -> if (step == "part") MockDrive.lost() else answer }
        assertTrue(phone.work())
        assertEquals(1, drive.files.size)

        phone.restart()
        drive.after = { _, answer -> answer }
        assertFalse(phone.work())
        assertUploaded("a")
        assertEquals(1, drive.files.size)
        assertEquals(listOf("id-a"), phone.done())
    }

    @Test
    fun `a lost answer is found by the entry's id when the session is too old`() {
        queue.add(phone.recording("a"))
        drive.after = { step, answer -> if (step == "part") MockDrive.lost() else answer }
        assertTrue(phone.work())
        drive.stepsOnce()

        drive.after = { _, answer -> answer }
        phone.clock += SESSION_MAX_AGE_MS
        assertFalse(phone.work())
        assertEquals(listOf("about", "find"), drive.stepsOnce())
        assertEquals(1, drive.files.size)
        assertEquals(listOf("id-a"), phone.done())
    }

    @Test
    fun `an old session is not used`() {
        queue.add(phone.recording("a", 9 * MIB))
        drive.keepOfPart = MIB
        drive.after = { step, answer -> if (step == "part") MockDrive.lost() else answer }
        phone.work()
        drive.stepsOnce()

        drive.keepOfPart = Int.MAX_VALUE
        drive.after = { _, answer -> answer }
        phone.clock += SESSION_MAX_AGE_MS
        assertFalse(phone.work())
        assertEquals(listOf("about", "find", "folder", "start", "part", "part"), drive.stepsOnce())
        assertUploaded("a")
    }

    @Test
    fun `a session that Drive forgot is replaced once in a run`() {
        queue.add(phone.recording("a", 9 * MIB))
        var parts = 0
        drive.before = { step ->
            if (step == "part" && ++parts == 2) drive.forgetSessions()
            null
        }
        assertFalse(phone.work())
        assertUploaded("a")

        queue.add(phone.recording("b"))
        drive.before = { step -> if (step == "part") MockDrive.refusal(404) else null }
        drive.stepsOnce()
        assertTrue(phone.work())
        assertEquals(2, drive.stepsOnce().count { it == "start" })
        assertNull(phone.stopped("b"))
    }

    @Test
    fun `server errors are tried again later, and in a new session after five`() {
        queue.add(phone.recording("a"))
        drive.before = { step -> if (step == "part" || step == "status") MockDrive.refusal(503) else null }
        repeat(5) {
            assertTrue(phone.work())
            assertTrue(phone.unreachable())
            phone.restart()
        }
        assertEquals(1, drive.stepsOnce().count { it == "start" })

        drive.before = { null }
        assertFalse(phone.work())
        assertEquals(listOf("about", "find", "folder", "start", "part"), drive.stepsOnce())
        assertFalse(phone.unreachable())
        assertUploaded("a")
    }

    @Test
    fun `a session that takes no parts is given up after five tries, and the next recording has its turn`() {
        queue.add(phone.recording("a", 9 * MIB))
        queue.add(phone.recording("b"))
        // Drive still says how much it has.
        drive.before = { step -> if (step == "part") MockDrive.refusal(503) else null }
        repeat(5) {
            assertTrue(phone.work())
            phone.restart()
        }
        val steps = drive.stepsOnce()
        assertEquals(1, steps.count { it == "start" })
        assertEquals(4, steps.count { it == "status" })

        drive.before = { null }
        assertFalse(phone.work())
        assertEquals(2, drive.stepsOnce().count { it == "start" })
        assertUploaded("a")
        assertUploaded("b")
    }

    @Test
    fun `a session that gets further is kept, however often Drive says later`() {
        queue.add(phone.recording("a", 56 * MIB))
        var parts = 0
        // The second part of each run.
        drive.before = { step -> if (step == "part" && ++parts % 2 == 0) MockDrive.refusal(503) else null }
        repeat(6) { assertTrue(phone.work()) }
        assertFalse(phone.work())
        assertEquals(1, drive.stepsOnce().count { it == "start" })
        assertUploaded("a")
    }

    @Test
    fun `too many requests are tried again later`() {
        queue.add(phone.recording("a"))
        for (step in listOf("about", "folder", "start", "part")) {
            drive.before = { if (it == step) MockDrive.refusal(403, "userRateLimitExceeded") else null }
            assertTrue(step, phone.work())
            assertNull(step, phone.stopped("a"))
            assertTrue(step, phone.unreachable())
        }
        drive.before = { null }
        assertFalse(phone.work())
        assertUploaded("a")
    }

    @Test
    fun `no answer at any step is tried again later, and one file is made`() {
        for ((n, step) in listOf("about", "folder", "start", "part").withIndex()) {
            queue.add(phone.recording("r$n"))
            var once = true
            drive.after = { s, answer -> if (s == step && once) MockDrive.lost().also { once = false } else answer }
            assertTrue(step, phone.work())
            phone.restart()
            assertFalse(step, phone.work())
            assertUploaded("r$n")
        }
        assertEquals(4, drive.files.size)
    }

    @Test
    fun `another address of the server is used when one does not answer`() {
        // Nothing listens on 127.0.0.2.
        val addresses = listOf("127.0.0.2", "127.0.0.1").map(InetAddress::getByName)
        val http = DriveUploader.client().dns(Dns { addresses }).build()
        val url = drive.url.newBuilder().host("drive.test").build()
        http.newCall(okhttp3.Request.Builder().url(url).build()).execute().close()
    }

    // ── Refusals ────────────────────────────────────────────────────────

    @Test
    fun `a full Drive stops all recordings of the account until Retry`() {
        queue.add(phone.recording("a"))
        queue.add(phone.recording("b"))
        queue.add(phone.recording("c", account = "ben"))
        drive.before = { if (it == "part") MockDrive.refusal(403, "storageQuotaExceeded") else null }
        assertFalse(phone.work())
        assertEquals(1, drive.stepsOnce().count { it == "part" })
        for (name in listOf("a", "b")) {
            assertEquals("full", phone.stopped(name))
            assertTrue(phone.entry(name)!!.getBoolean("news"))
        }
        assertNull(phone.stopped("c"))
        queue.seen(setOf("id-a", "id-b"))
        assertFalse(phone.entry("a")!!.getBoolean("news"))
        assertEquals("full", phone.stopped("a"))

        drive.before = { null }
        phone.enqueued = null
        queue.retry()
        assertEquals(false, phone.enqueued)
        assertFalse(phone.work())
        assertEquals(listOf("id-a", "id-b"), phone.done())
        assertUploaded("a")
    }

    @Test
    fun `an upload that Drive refuses stops, and the next one goes on`() {
        queue.add(phone.recording("a"))
        queue.add(phone.recording("b"))
        var once = true
        drive.before = { if (it == "part" && once) MockDrive.refusal(400).also { once = false } else null }
        assertFalse(phone.work())
        assertEquals("refused", phone.stopped("a"))
        assertUploaded("b")

        // The file of another size is not left in Drive.
        queue.retry()
        assertFalse(phone.work())
        assertUploaded("a")
    }

    @Test
    fun `a file that has another size in Drive is not taken for the recording`() {
        queue.add(phone.recording("a"))
        drive.after = { step, answer ->
            if (step == "part") MockResponse(body = """{"id":"x","size":"999"}""") else answer
        }
        assertFalse(phone.work())
        assertEquals("refused", phone.stopped("a"))
        assertEquals(emptyList<String>(), phone.done())
    }

    @Test(timeout = 20_000)
    fun `an upload that gets no further stops`() {
        queue.add(phone.recording("a", 9 * MIB))
        drive.keepOfPart = 0
        assertFalse(phone.work())
        assertEquals(3, drive.stepsOnce().count { it == "part" })
        assertEquals("refused", phone.stopped("a"))
    }

    // ── The token ───────────────────────────────────────────────────────

    @Test
    fun `a refused token is renewed once`() {
        val google = phone.google.getValue("ann@example.org")
        google.addFirst("old-token")
        queue.add(phone.recording("a"))
        assertFalse(phone.work())
        assertEquals(listOf("old-token"), phone.refusedTokens)
        assertUploaded("a")
        assertEquals(2, drive.stepsOnce().count { it == "about" })
    }

    @Test
    fun `a token that runs out during a run is renewed, and the account is checked again`() {
        val new = "token2-${MockDrive.SECRET}"
        val google = phone.google.getValue("ann@example.org")
        queue.add(phone.recording("a"))
        queue.add(phone.recording("b"))
        drive.after = { step, answer ->
            if (step == "part" && drive.owners.remove(google.first()) != null) {
                google.addLast(new)
                drive.owners[new] = "ann"
            }
            answer
        }
        assertFalse(phone.work())
        assertUploaded("a")
        assertUploaded("b")
        assertEquals(2, drive.stepsOnce().count { it == "about" })
    }

    @Test
    fun `a token refused twice ends the run`() {
        drive.owners.clear()
        queue.add(phone.recording("a"))
        assertTrue(phone.work())
        assertEquals(2, phone.refusedTokens.size)
        assertEquals(listOf("about", "about"), drive.stepsOnce())
        assertEquals("none", phone.hold())
        assertTrue(phone.unreachable())
    }

    @Test
    fun `nothing is uploaded with a token of another account`() {
        queue.add(phone.recording("a"))
        // Also not an upload that was under way.
        drive.after = { step, answer -> if (step == "part") MockDrive.lost() else answer }
        phone.work()
        drive.stepsOnce()
        phone.google["ann@example.org"] = phone.google.getValue("ben@example.org")

        assertFalse(phone.work())
        assertEquals(listOf("about"), drive.stepsOnce())
        assertEquals("needsSignIn", phone.hold())
        assertTrue(phone.accounts.signedIn)
        // Nothing is tried until the page says which account it is.
        phone.enqueued = null
        queue.retry()
        assertNull(phone.enqueued)
        queue.setAccount("ann@example.org", "ann")
        assertEquals("none", phone.hold())
        assertEquals(false, phone.enqueued)
    }

    @Test
    fun `when Google wants to show a screen the queue waits`() {
        queue.add(phone.recording("a"))
        phone.google.clear()
        assertFalse(phone.work())
        assertEquals(emptyList<String>(), drive.stepsOnce())
        assertEquals("needsSignIn", phone.hold())
        assertNull(phone.stopped("a"))
        assertTrue(phone.accounts.signedIn)
    }

    // ── The folder ──────────────────────────────────────────────────────

    @Test
    fun `a folder that is gone or in the trash is left to the page`() {
        queue.add(phone.recording("a"))
        val gone = listOf<() -> Unit>(
            { drive.folders[FOLDER] = true },
            { drive.folders.remove(FOLDER) },
        )
        for (remove in gone) {
            remove()
            assertFalse(phone.work())
            assertEquals(listOf("about", "folder"), drive.stepsOnce())
            assertEquals("folderNeeded", phone.hold())
            assertFalse(phone.unreachable())

            drive.folders["new"] = false
            phone.enqueued = null
            queue.configure(null, Folder("ann", FOLDER), null)
            assertEquals("none", phone.hold())
            assertEquals(false, phone.enqueued)
        }
        queue.configure(null, Folder("ann", "new"), null)
        assertFalse(phone.work())
        assertUploaded("a")
        assertEquals("new", drive.files[0].details.getJSONArray("parents").getString(0))
    }

    @Test
    fun `a folder that goes away before the upload starts is left to the page`() {
        queue.add(phone.recording("a"))
        drive.after = { step, answer -> answer.also { if (step == "folder") drive.folders.clear() } }
        assertFalse(phone.work())
        assertEquals("folderNeeded", phone.hold())
        assertEquals(0, drive.files.size)
    }

    @Test
    fun `the page gives a new folder while the old one is looked up`() {
        queue.add(phone.recording("a"))
        drive.folders.clear()
        drive.folders["new"] = false
        var once = true
        drive.before = { step ->
            if (step == "folder" && once) {
                once = false
                queue.configure(null, Folder("ann", "new"), null)
            }
            null
        }
        assertFalse(phone.work())
        assertEquals("none", phone.hold())
        assertUploaded("a")
    }

    @Test
    fun `without a folder nothing is asked of Drive`() {
        queue.configure(null, Folder("ben", "ben's"), null)
        queue.add(phone.recording("a"))
        assertFalse(phone.work())
        assertEquals("folderNeeded", phone.hold())
        assertEquals(emptyList<String>(), drive.stepsOnce())
    }

    @Test
    fun `nothing starts while the user has to say what to do about the folder`() {
        queue.add(phone.recording("a", 9 * MIB))
        drive.before = { step ->
            if (step == "part") queue.configure(null, null, true)
            null
        }
        assertFalse(phone.work())
        assertEquals(1, drive.stepsOnce().count { it == "part" })
        assertEquals("folderMissing", phone.hold())
        assertFalse(phone.work())
        assertEquals(emptyList<String>(), drive.stepsOnce())

        drive.before = { null }
        phone.enqueued = null
        queue.configure(null, null, false)
        assertEquals(false, phone.enqueued)
        assertFalse(phone.work())
        assertUploaded("a")
    }

    @Test
    fun `a recording that went to the trash with its folder is uploaded again`() {
        queue.add(phone.recording("a"))
        var once = true
        drive.after = { step, answer ->
            if (step == "part" && once) {
                once = false
                drive.files[0].trashed = true
                val body = answer.body!!.let { body -> okio.Buffer().also { body.writeTo(it) }.readUtf8() }
                MockResponse(body = body.replace("\"trashed\":false", "\"trashed\":true"))
            } else answer
        }
        assertFalse(phone.work())
        assertUploaded("a")
    }

    // ── The file ────────────────────────────────────────────────────────

    @Test
    fun `a file that has changed is uploaded from its beginning`() {
        val entry = phone.recording("a", 9 * MIB)
        queue.add(entry)
        drive.after = { step, answer -> if (step == "part") MockDrive.lost() else answer }
        phone.work()
        drive.after = { _, answer -> answer }
        phone.recordings[entry.source] = ByteArray(9 * MIB + 7) { it.toByte() }
        drive.stepsOnce()
        assertFalse(phone.work())
        assertUploaded("a")
        assertEquals(listOf("about", "find", "folder", "start", "part", "part"), drive.stepsOnce())
    }

    @Test
    fun `a copy of a changed recording that is complete in Drive goes to the trash`() {
        val entry = phone.recording("a")
        queue.add(entry)
        drive.after = { step, answer -> if (step == "part") MockDrive.lost() else answer }
        phone.work()
        drive.after = { _, answer -> answer }
        phone.recordings[entry.source] = ByteArray(1200)
        assertFalse(phone.work())
        assertEquals(listOf(true, false), drive.files.map { it.trashed })
        assertUploaded("a")
    }

    @Test
    fun `another file in shared storage is not uploaded`() {
        val entry = phone.recording("a", kind = Source.Kind.SHARED)
        queue.add(entry)
        phone.recordings[entry.source] = ByteArray(1200)
        assertFalse(phone.work())
        assertEquals("unreadable", phone.stopped("a"))
        assertEquals(1, phone.opened)
        assertEquals(0, drive.files.size)
    }

    @Test
    fun `a file that can't be read is tried three times, and given up after a week`() {
        val entry = phone.recording("a")
        val bytes = phone.recordings.remove(entry.source)!!
        queue.add(entry)
        queue.add(phone.recording("b"))
        assertFalse(phone.work())
        assertEquals("unreadable", phone.stopped("a"))
        assertTrue(phone.entry("a")!!.getBoolean("news"))
        assertEquals(3 + 1, phone.opened)
        assertUploaded("b")
        assertFalse(phone.unreachable())

        // The user is told the first time only.
        phone.clock += 6 * 24 * 3600_000L
        queue.retry()
        phone.work()
        assertEquals("unreadable", phone.stopped("a"))
        assertFalse(phone.entry("a")!!.getBoolean("news"))

        // Its disk came back for a while.
        phone.recordings[entry.source] = bytes
        drive.after = { step, answer -> if (step == "part") MockDrive.lost() else answer }
        queue.retry()
        phone.work()
        phone.recordings.remove(entry.source)
        phone.clock += 6 * 24 * 3600_000L
        phone.work()
        assertEquals("unreadable", phone.stopped("a"))

        phone.clock += 8 * 24 * 3600_000L
        queue.retry()
        assertFalse(phone.work())
        assertNull(phone.entry("a"))
        assertEquals(listOf("id-b"), phone.done())
    }

    @Test
    fun `a recording that moves to shared storage goes on in its session`() {
        // Before Android 10 shared storage gives a file path.
        val places = listOf(
            "a" to Source(Source.Kind.SHARED, "content://media/a"),
            "b" to Source(Source.Kind.PATH, "/storage/emulated/0/Recordings/Oversample/b.wav"),
        )
        for ((name, place) in places) {
            val entry = phone.recording(name, 9 * MIB)
            queue.add(entry)
            drive.after = { step, answer -> if (step == "part") MockDrive.lost() else answer }
            phone.work()
            drive.after = { _, answer -> answer }
            phone.recordings[place] = phone.recordings.remove(entry.source)!!
            queue.moved("$name.wav", place.address)
            drive.stepsOnce()
            assertFalse(phone.work())
            assertEquals(listOf("about", "status", "part"), drive.stepsOnce())
            assertUploaded(name)
        }
    }

    // ── Mobile data ─────────────────────────────────────────────────────

    @Test
    fun `nothing is sent over mobile data unless the user allows it`() {
        phone.onMobileData = true
        queue.add(phone.recording("a"))
        assertTrue(phone.work())
        assertEquals(emptyList<String>(), drive.stepsOnce())
        assertFalse(phone.unreachable())

        queue.configure(true, null, null)
        assertEquals(true, phone.enqueued)
        assertFalse(phone.work())
        assertUploaded("a")
    }

    @Test
    fun `turning mobile data off ends the request that is under way`() {
        queue.configure(true, null, null)
        phone.onMobileData = true
        queue.add(phone.recording("a", 9 * MIB))
        drive.before = { step ->
            if (step == "part") queue.configure(false, null, null)
            null
        }
        phone.work()
        assertEquals(1, drive.stepsOnce().count { it == "part" })
        // Enqueued again, to wait for Wi-Fi.
        assertEquals(false, phone.enqueued)
        assertTrue(phone.state().isNull("current"))
        assertTrue(phone.work())
        assertEquals(emptyList<String>(), drive.stepsOnce())
    }

    @Test
    fun `mobile data is off at once, also when the file can't be written`() {
        queue.configure(true, null, null)
        phone.onMobileData = true
        queue.add(phone.recording("a", 9 * MIB))
        drive.before = { step ->
            if (step == "part") {
                phone.beforeWrite = { throw java.io.IOException("disk full") }
                assertTrue(runCatching { queue.configure(false, null, null) }.isFailure)
            }
            null
        }
        phone.work()
        assertEquals(1, drive.stepsOnce().count { it == "part" })
        assertEquals(false, phone.enqueued)

        // There is space again.
        drive.before = { null }
        phone.beforeWrite = {}
        assertTrue(phone.work())
        assertEquals(emptyList<String>(), drive.stepsOnce())
        // The page sends its choice at each start.
        queue.configure(false, null, null)
        phone.restart()
        queue.retry()
        assertEquals(false, phone.enqueued)
        phone.onMobileData = false
        assertFalse(phone.work())
        assertUploaded("a")
    }

    // ── Cancel, sign-out and the end of the worker ──────────────────────

    @Test
    fun `cancel before an upload, during it and after it`() {
        queue.add(phone.recording("a"))
        assertFalse("before", queue.remove("id-a"))
        assertFalse(phone.work())
        assertEquals(emptyList<String>(), drive.stepsOnce())

        // During the last part, whose answer comes too late.
        queue.add(phone.recording("b"))
        queue.add(phone.recording("c"))
        var once = true
        drive.after = { step, answer ->
            if (step == "part" && once) {
                once = false
                assertTrue("during", queue.remove("id-b"))
            }
            answer
        }
        assertFalse(phone.work())
        assertNull(phone.entry("b"))
        assertEquals(listOf("id-c"), phone.done())
        assertUploaded("c")

        assertTrue("after", queue.remove("id-c"))
        assertEquals(emptyList<String>(), phone.done())
        assertFalse(queue.remove("id-c"))
    }

    @Test
    fun `cancel, sign-in and sign-out end the request at once`() {
        val ends = listOf<() -> Unit>({ queue.remove("id-a") }, { queue.signedIn() }, { queue.signedOut() })
        for (end in ends) {
            phone.signIn("ann")
            queue.add(phone.recording("a"))
            drive.after = { step, answer ->
                if (step == "part" || step == "status") MockDrive.slow(answer, 20_000).also { end() } else answer
            }
            val start = System.nanoTime()
            assertFalse(phone.work())
            assertTrue(System.nanoTime() - start < 10_000_000_000)
        }
    }

    @Test
    fun `nothing more is sent for an account when the page says that it is another one`() {
        queue.add(phone.recording("a"))
        drive.after = { step, answer ->
            answer.also { if (step == "folder") queue.setAccount("ben@example.org", "ben") }
        }
        assertFalse(phone.work())
        assertEquals(listOf("about", "folder"), drive.stepsOnce())
        assertNull(phone.stopped("a"))
    }

    @Test
    fun `after a sign-out or a cancel at any step no more is sent for the recording`() {
        val steps = listOf("token", "about", "find", "folder", "start", "part")
        val ends = listOf<() -> Unit>({ queue.signedOut() }, { queue.remove("id-a") })
        for (end in ends) for (step in steps) {
            phone.signIn("ann")
            queue.add(phone.recording("a", tried = true))
            if (step == "token") phone.beforeToken = end
            drive.after = { s, answer -> answer.also { if (s == step) end() } }
            assertFalse(phone.work())
            assertEquals(step, steps.drop(1).take(steps.indexOf(step)), drive.stepsOnce())
            assertEquals(emptyList<String>(), phone.done())
            phone.beforeToken = {}
            queue.remove("id-a")
            drive.files.clear()
        }
    }

    @Test
    fun `signing out during a part ends the uploads and deletes the session`() {
        queue.add(phone.recording("a", 9 * MIB))
        queue.add(phone.recording("b"))
        drive.before = { step ->
            if (step == "part") {
                assertTrue(secretsIn(phone.file))
                queue.signedOut()
            }
            null
        }
        assertFalse(phone.work())
        assertEquals(listOf("about", "folder", "start", "part"), drive.stepsOnce())
        assertFalse(secretsIn(phone.file))
        assertNull(phone.enqueued)
        assertFalse(phone.accounts.signedIn)
        queue.retry()
        assertNull(phone.enqueued)
        assertFalse(phone.work())
        assertEquals(emptyList<String>(), drive.stepsOnce())

        // The same account goes on, and looks first for what Drive has.
        drive.before = { null }
        phone.signIn("ben")
        assertNull(phone.enqueued)
        phone.signIn("ann")
        assertEquals(false, phone.enqueued)
        assertFalse(phone.work())
        assertEquals(1, drive.stepsOnce().count { it == "find" })
        assertUploaded("a")
        assertUploaded("b")
    }

    @Test
    fun `an upload that Drive completed at sign-out makes one file`() {
        queue.add(phone.recording("a"))
        drive.after = { step, answer -> answer.also { if (step == "part") queue.signedOut() } }
        assertFalse(phone.work())
        assertEquals(emptyList<String>(), phone.done())
        drive.after = { _, answer -> answer }
        phone.signIn("ann")
        assertFalse(phone.work())
        assertEquals(1, drive.files.size)
        assertEquals(listOf("id-a"), phone.done())
    }

    @Test
    fun `a stopped worker ends its request at once`() {
        queue.add(phone.recording("a", 9 * MIB))
        val run = UploadQueue.Run()
        drive.after = { step, answer ->
            if (step == "part") MockDrive.slow(answer, 20_000).also { queue.stop(run) } else answer
        }
        val start = System.nanoTime()
        phone.work(run)
        assertTrue(System.nanoTime() - start < 10_000_000_000)
        assertFalse(phone.unreachable())

        drive.after = { _, answer -> answer }
        assertFalse(phone.work())
        assertUploaded("a")
    }

    // ── The end of the process ──────────────────────────────────────────

    @Test
    fun `whenever the process ends, the next runs make one file`() {
        // Each text that the file had stands for an end just after it was written.
        // One moment more: Drive has got the next request, too.
        val texts = mutableListOf<String>()
        phone.beforeWrite = { texts += it }
        queue.add(phone.recording("a", 9 * MIB))
        phone.work()
        assertTrue("${texts.size} texts", texts.size >= 4)
        for (last in texts.indices) {
            drive.files.clear()
            drive.forgetSessions()
            phone.file = texts[0]
            phone.restart()
            var writes = 0
            phone.beforeWrite = { if (++writes > last) throw java.io.IOException("the process has ended") }
            phone.work()
            phone.beforeWrite = {}
            phone.restart()
            assertFalse("after text $last", phone.work())
            assertEquals("after text $last", 1, drive.files.size)
            assertUploaded("a")
            assertEquals(listOf("id-a"), phone.done())
        }
    }

    @Test
    fun `a recording handed over again after its upload makes one file`() {
        val entry = phone.recording("a")
        queue.add(entry)
        phone.work()
        assertEquals(Added.DONE to "id-a", queue.add(entry.copy(tried = true)))
        queue.seen(setOf("id-a"))
        assertEquals(Added.ADDED to "id-a", queue.add(entry.copy(tried = true)))
        assertFalse(phone.work())
        assertEquals(1, drive.files.size)
        assertEquals(listOf("id-a"), phone.done())
    }
}
