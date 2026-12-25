import com.oversample.app.driveupload.*
import com.oversample.app.driveupload.UploadQueue.Added
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What the commands of the page do to the queue. */
class UploadQueueTest : UploadTestCase() {
    private fun accountOf(name: String) = phone.entry(name)?.getString("account")

    @Test
    fun `an entry is in the queue once`() {
        val entry = phone.recording("a")
        assertEquals(Added.ADDED to "id-a", queue.add(entry))
        assertEquals(Added.QUEUED to "id-a", queue.add(entry))
        assertEquals(Added.QUEUED to "id-a", queue.add(entry.copy(id = "other")))
        assertFalse(queue.remove("id-a"))

        queue.add(entry)
        queue.add(entry.copy(id = "other", tried = true))
        assertTrue(queue.remove("id-a"))
    }

    @Test
    fun `an entry without an account gets the one that is signed in`() {
        queue.add(phone.recording("a", account = ""))
        assertEquals("ann", accountOf("a"))
    }

    @Test
    fun `an entry waits for the name of the account`() {
        queue.signedIn()
        phone.enqueued = null
        assertEquals(Added.ADDED to "id-a", queue.add(phone.recording("a", account = "")))
        assertEquals("", accountOf("a"))
        assertNull(phone.enqueued)
        queue.setAccount("ann@example.org", "ann")
        assertEquals("ann", accountOf("a"))
        assertEquals(false, phone.enqueued)
        assertFalse(phone.work())
        assertUploaded("a")
    }

    @Test
    fun `an entry without an account is dropped at a new sign-in and at sign-out`() {
        for (end in listOf<() -> Unit>({ queue.signedIn() }, { queue.signedOut() })) {
            queue.signedIn()
            queue.add(phone.recording("a", account = ""))
            queue.add(phone.recording("b", account = "ben"))
            end()
            assertNull(accountOf("a"))
            assertEquals("ben", accountOf("b"))
        }
        assertEquals(Added.DROPPED to "id-c", queue.add(phone.recording("c", account = "")))
        // The account is known, so the recording waits for it.
        assertEquals(Added.ADDED to "id-d", queue.add(phone.recording("d", account = "ann")))
        assertNull(phone.enqueued)
        // Late, after the sign-out.
        queue.setAccount("ann@example.org", "ann")
        assertNull(phone.accounts.account)
        assertNull(phone.enqueued)
    }

    @Test
    fun `the queue is the same after a restart`() {
        queue.configure(true, null, null)
        queue.add(phone.recording("a").copy(size = 5_000_000_000, queuedMs = 1_766_620_000_000))
        queue.add(phone.recording("b", kind = Source.Kind.SHARED).copy(seconds = null))
        drive.before = { if (it == "part") MockDrive.refusal(403, "storageQuotaExceeded") else null }
        phone.recordings.clear()
        phone.work()
        val before = phone.state().toString()
        val file = phone.file
        phone.restart()
        assertEquals(before, phone.state().toString())
        // Read and written again, the file has the same text.
        queue.configure(false, null, null)
        queue.configure(true, null, null)
        assertEquals(file, phone.file)
        assertTrue("5000000000" in file!! && "1766620000000" in file)
    }

    @Test
    fun `a damaged file is set aside, and the queue starts empty`() {
        queue.add(phone.recording("a"))
        val text = phone.file!!
        for (damaged in listOf(text.dropLast(5), "", "[]", text.replace("\"path\"", "\"tape\""))) {
            phone.file = damaged
            phone.restart()
            assertEquals(0, phone.state().getJSONArray("entries").length())
            assertEquals(damaged, phone.setAside)
            assertEquals(Added.ADDED to "id-a", queue.add(phone.recording("a")))
        }
        // It can have the address of a session.
        queue.signedOut()
        assertNull(phone.setAside)
    }

    @Test
    fun `a change that can't be written is refused and not made`() {
        phone.beforeWrite = { throw java.io.IOException("disk full") }
        val entry = phone.recording("a")
        assertTrue(runCatching { queue.add(entry) }.isFailure)
        assertNull(phone.entry("a"))
        phone.beforeWrite = {}
        assertEquals(Added.ADDED to "id-a", queue.add(entry))

        // Nothing is sent before the session is on disk.
        phone.beforeWrite = { throw java.io.IOException("disk full") }
        assertTrue(phone.work())
        assertFalse("part" in drive.stepsOnce())
        // Signing out ends the uploads all the same.
        assertTrue(runCatching { queue.signedOut() }.isFailure)
        assertFalse(phone.accounts.signedIn)
        phone.beforeWrite = {}
        assertFalse(phone.work())
        assertEquals(emptyList<String>(), drive.stepsOnce())
    }

    @Test
    fun `a run that finds nothing to do has ended when the next command comes`() {
        val folder = UploadQueue.Folder("ann", "folder")
        val a = phone.recording("a")
        val run = UploadQueue.Run()
        fun enqueuedBy(command: () -> Unit): Boolean {
            phone.enqueued = null
            command()
            return phone.enqueued != null
        }
        queue.uploading(run) {
            // This run takes the entry.
            assertFalse(enqueuedBy { queue.add(a) })
            assertEquals("id-a", queue.nextOrEnd(run)!!.entry.id)
            queue.remove("id-a")
            // This one does not.
            assertNull(queue.nextOrEnd(run))
            assertTrue(enqueuedBy { queue.add(a) })
        }
        queue.uploading(run) {
            queue.nextOrEnd(run)
            assertFalse(enqueuedBy { queue.retry() })
            queue.hold(run, UploadQueue.Hold.FOLDER_NEEDED, queue.folder())
            assertTrue(enqueuedBy { queue.configure(null, folder, null) })
        }
        queue.configure(null, UploadQueue.Folder("ben", "ben's"), null)
        queue.uploading(run) {
            assertNull(queue.nextOrEnd(run))
            assertEquals("folderNeeded", phone.hold())
            assertTrue(enqueuedBy { queue.configure(null, folder, null) })
        }
    }

    @Test
    fun `an upload that ends after a cancel or a sign-out has no result`() {
        for (end in listOf<() -> Unit>({ queue.remove("id-a") }, { queue.signedOut() })) {
            phone.signIn("ann")
            queue.add(phone.recording("a"))
            val run = UploadQueue.Run()
            queue.uploading(run) {
                queue.nextOrEnd(run)
                end()
                queue.finish(run, "id-a", "file", null)
            }
            assertEquals(emptyList<String>(), phone.done())
        }
        // After the sign-out it is still there, for the next sign-in.
        assertNotNull(phone.entry("a"))
    }

    @Test
    fun `the worker is enqueued only when it has something to do`() {
        phone.enqueued = null
        queue.retry()
        queue.configure(true, null, null)
        queue.configure(false, null, null)
        assertNull(phone.enqueued)
        queue.add(phone.recording("a", account = "ben"))
        assertNull(phone.enqueued)
        queue.add(phone.recording("b"))
        assertEquals(false, phone.enqueued)
        queue.configure(true, null, null)
        assertEquals(true, phone.enqueued)
    }
}
