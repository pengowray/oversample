package com.oversample.app.usb

/**
 * The questions whether the app may use a USB device, and the calls that wait for
 * the user's answer.
 *
 * Android has one question on the screen at a time, and when it is asked for a second
 * one it can show the first again. So only one is asked at a time: all calls about a
 * device get its one answer, and then the next device is asked about.
 *
 * Doesn't use Android, so that the tests in `src-tauri/gen/android/jvm-tests` can run
 * it. Not for use on several threads. [W] is a call that waits.
 *
 * @param ask shows the question about a device and returns null, or returns the
 *   answer when it is known without a question
 * @param answer gives a call its answer
 * @param now a clock in ms that only goes forward
 */
class PermissionQuestions<W>(
    private val ask: (device: String) -> Boolean?,
    private val answer: (call: W, device: String, granted: Boolean) -> Unit,
    private val now: () -> Long,
) {
    /** The calls of each device. The open question is about the first device. */
    private val waiting = LinkedHashMap<String, MutableList<W>>()
    private var askedAt = 0L

    /** [call] waits for the user's answer about [device]. */
    fun request(device: String, call: W) {
        val open = waiting.isNotEmpty()
        waiting.getOrPut(device) { mutableListOf() } += call
        // An open question covers the page, so a press that comes later than this means
        // that the user can't see it.
        if (!open || now() - askedAt >= ON_SCREEN_WITHIN_MS) askAgain()
    }

    /**
     * Android closed its question about [device]. It can be another device than the one
     * asked about last, when Android showed an older question again.
     */
    fun answered(device: String, granted: Boolean) {
        finish(device, granted)
        askAgain()
    }

    fun unplugged(device: String) {
        val open = waiting.keys.firstOrNull()
        finish(device, false)
        if (device == open) askAgain()
    }

    /**
     * Shows the open question again if calls still wait. Android closes a question
     * without an answer when the user goes to the Home screen while another app is over
     * it, so this is called when the app's window gets the focus.
     */
    fun askAgain() {
        while (true) {
            val device = waiting.keys.firstOrNull() ?: return
            askedAt = now()
            finish(device, ask(device) ?: return)
        }
    }

    private fun finish(device: String, granted: Boolean) {
        waiting.remove(device)?.forEach { answer(it, device, granted) }
    }

    private companion object {
        /** Android has the question on the screen this soon after it was asked for. */
        const val ON_SCREEN_WITHIN_MS = 2_000L
    }
}
