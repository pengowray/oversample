import com.oversample.app.driveupload.Schedule
import com.oversample.app.driveupload.UploadQueue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Collections
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.random.Random

/** The page's commands while the worker runs on another thread, many times. */
class TwoThreadsTest : UploadTestCase() {
    private val rounds = System.getProperty("rounds").toInt()

    /**
     * WorkManager with one unique work: `enqueue` stops the run there is and
     * starts another one, and a run that asks for it is started again.
     */
    private inner class Worker : Schedule {
        private val threads = Executors.newCachedThreadPool()
        private var current: UploadQueue.Run? = null
        val failures: MutableList<Throwable> = Collections.synchronizedList(mutableListOf())

        override fun enqueue(mobileData: Boolean) = replace(UploadQueue.Run())
        override fun enqueueNext(mobileData: Boolean) = error("not used")
        override fun cancel() = replace(null)

        private fun replace(next: UploadQueue.Run?) {
            val before = synchronized(this) { current.also { current = next } }
            // Android tells the worker later, on a thread of its own.
            if (before != null) threads.execute { phone.queue.stop(before) }
            if (next != null) threads.execute { work(next) }
        }

        private fun work(run: UploadQueue.Run) {
            try {
                var again = true
                while (again && synchronized(this) { current === run }) again = phone.uploader(run).upload()
            } catch (e: Throwable) {
                failures += e
            }
        }

        fun close() {
            threads.shutdown()
            assertTrue("the worker does not end", threads.awaitTermination(30, TimeUnit.SECONDS))
            assertEquals(emptyList<Throwable>(), failures)
        }
    }

    private fun withWorker(test: () -> Unit) {
        val worker = Worker()
        phone.schedule = worker
        val failed = runCatching(test).exceptionOrNull()
        val alsoFailed = runCatching(worker::close).exceptionOrNull()
        failed?.let { throw it.apply { alsoFailed?.let(::addSuppressed) } }
        alsoFailed?.let { throw it }
    }

    private fun waitFor(what: String, done: () -> Boolean) {
        val end = System.nanoTime() + 20_000_000_000
        while (!done()) {
            if (System.nanoTime() > end) throw AssertionError("$what: ${phone.state()} ${phone.log.takeLast(5)}")
            // Without a sleep, to be there in the microseconds in which a run ends.
            Thread.onSpinWait()
        }
    }

    /** Waits up to [most] microseconds. */
    private fun moment(random: Random, most: Long) {
        val end = System.nanoTime() + random.nextLong(most * 1000)
        while (System.nanoTime() < end) Thread.onSpinWait()
    }

    @Test
    fun `a recording added at the end of a run is uploaded`() = withWorker {
        val random = Random(1)
        for (n in 1..rounds) {
            queue.add(phone.recording("a$n"))
            waitFor("a$n") { "id-a$n" in phone.done() }
            // The run is about to find nothing left.
            moment(random, 100)
            queue.add(phone.recording("b$n"))
            waitFor("b$n") { "id-b$n" in phone.done() }
            queue.seen(setOf("id-a$n", "id-b$n"))
        }
        assertEquals(2 * rounds, drive.files.size)
    }

    @Test
    fun `what ends a hold at the end of a run starts the next one`() = withWorker {
        val random = Random(2)
        val folder = UploadQueue.Folder("ann", "folder-${MockDrive.SECRET}")
        for (n in 1..rounds) {
            queue.configure(null, UploadQueue.Folder("ann", "gone"), null)
            queue.add(phone.recording("a$n"))
            waitFor("hold $n") { phone.hold() == "folderNeeded" }
            moment(random, 100)
            queue.configure(null, folder, null)
            waitFor("a$n") { "id-a$n" in phone.done() }
            queue.seen(setOf("id-a$n"))
        }
        assertEquals(rounds, drive.files.size)
    }

    @Test
    fun `cancel at any moment leaves no result, and says that Drive can have the file`() = withWorker {
        val random = Random(3)
        for (n in 1..rounds) {
            queue.add(phone.recording("a$n"))
            queue.add(phone.recording("b$n"))
            moment(random, 3000)
            val mayBeInDrive = queue.remove("id-a$n")
            waitFor("b$n") { "id-b$n" in phone.done() }
            assertNull(phone.entry("a$n"))
            assertFalse("id-a$n" in phone.done())
            val inDrive = drive.live().any { it.properties.getString("osUpload") == "id-a$n" }
            assertTrue("round $n", mayBeInDrive || !inDrive)
            queue.seen(setOf("id-b$n"))
        }
    }

    @Test
    fun `after a sign-out at any moment nothing is sent, and later there is one file`() = withWorker {
        val random = Random(4)
        for (n in 1..rounds) {
            queue.add(phone.recording("a$n"))
            queue.add(phone.recording("b$n"))
            moment(random, 3000)
            queue.signedOut()
            val signedOut = System.nanoTime()
            assertFalse(secretsIn(phone.file?.substringBefore("\"done\"")))
            Thread.sleep(5)
            assertTrue("sent after the sign-out", phone.lastSent.get() < signedOut)
            assertFalse(secretsIn(org.json.JSONObject(phone.file!!).getJSONArray("entries").toString()))
            phone.signIn("ann")
            waitFor("round $n") { phone.done().containsAll(listOf("id-a$n", "id-b$n")) }
            for (name in listOf("a$n", "b$n")) assertUploaded(name)
            queue.seen(setOf("id-a$n", "id-b$n"))
        }
        assertEquals(2 * rounds, drive.files.size)
    }

    @Test
    fun `commands from several threads while uploads run`() = withWorker {
        val random = Random(5)
        val names = (1..rounds).map { "a$it" }
        val entries = names.map { phone.recording(it) }
        val threads = listOf(
            thread { entries.forEach { queue.add(it); moment(random, 3000) } },
            thread { repeat(rounds) { queue.retry(); queue.setAccount("ann@example.org", "ann"); moment(random, 3000) } },
            thread { repeat(rounds) { queue.configure(it % 2 == 0, null, null); moment(random, 3000) } },
            thread { repeat(rounds) { phone.state(); moment(random, 3000) } },
        )
        threads.forEach { it.join() }
        val done = mutableListOf<String>()
        for (name in names) waitFor(name) {
            phone.done().let { done += it; queue.seen(it.toSet()) }
            "id-$name" in done
        }
        assertEquals(rounds, done.toSet().size)
        names.forEach(::assertUploaded)
        assertEquals(rounds, drive.files.size)
    }
}
