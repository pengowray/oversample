import com.oversample.app.usb.PermissionQuestions
import org.junit.Assert.assertEquals
import org.junit.Test

private const val BAT_MIC = "/dev/bus/usb/001/002"
private const val OTHER_MIC = "/dev/bus/usb/001/003"

/** Calls that ask for permission to use a USB mic while a question is open. */
class PermissionQuestionsTest {
    private var clock = 1_000_000L
    private val connected = mutableSetOf(BAT_MIC, OTHER_MIC)
    private val allowed = mutableSetOf<String>()

    /** The devices of the questions that the app asked Android to show. */
    private val asked = mutableListOf<String>()
    /** The device of the question on the screen. A second one shows the first again. */
    private var shown: String? = null

    /** Each answer that a call got: "call device granted". */
    private val answers = mutableListOf<String>()

    private val questions = PermissionQuestions<String>(
        ask = { device ->
            when (device) {
                !in connected -> false
                in allowed -> true
                else -> {
                    asked += device
                    shown = shown ?: device
                    null
                }
            }
        },
        answer = { call, device, granted -> answers += "$call ${device.takeLast(1)} $granted" },
        now = { clock },
    )

    /** The user answers the question on the screen. */
    private fun press(allow: Boolean) {
        val device = shown ?: error("No question is on the screen")
        shown = null
        if (allow) allowed += device
        questions.answered(device, device in allowed)
    }

    @Test
    fun `a call gets the user's answer`() {
        questions.request(BAT_MIC, "a")
        assertEquals(emptyList<String>(), answers)
        press(allow = true)
        questions.request(OTHER_MIC, "b")
        press(allow = false)
        assertEquals(listOf("a 2 true", "b 3 false"), answers)
    }

    @Test
    fun `two calls about one device get the same answer, from one question`() {
        questions.request(BAT_MIC, "a")
        questions.request(BAT_MIC, "b")
        press(allow = true)
        assertEquals(listOf("a 2 true", "b 2 true"), answers)
        assertEquals(listOf(BAT_MIC), asked)
    }

    @Test
    fun `a call about a second device gets the answer about that device`() {
        questions.request(BAT_MIC, "a")
        questions.request(OTHER_MIC, "b")
        press(allow = true)
        assertEquals(listOf("a 2 true"), answers)
        press(allow = false)
        assertEquals(listOf("a 2 true", "b 3 false"), answers)
        assertEquals(listOf(BAT_MIC, OTHER_MIC), asked)
    }

    @Test
    fun `a device that is unplugged before its question is not asked about`() {
        questions.request(BAT_MIC, "a")
        questions.request(OTHER_MIC, "b")
        connected -= OTHER_MIC
        questions.unplugged(OTHER_MIC)
        assertEquals(listOf("b 3 false"), answers)
        press(allow = true)
        assertEquals(listOf("b 3 false", "a 2 true"), answers)
        assertEquals(listOf(BAT_MIC), asked)
    }

    @Test
    fun `unplugging the device of the open question answers its calls and asks the next question`() {
        questions.request(BAT_MIC, "a")
        questions.request(OTHER_MIC, "b")
        connected -= BAT_MIC
        questions.unplugged(BAT_MIC)
        assertEquals(listOf("a 2 false"), answers)
        // The first device's question was still on the screen, and Android closes it now.
        assertEquals(BAT_MIC, shown)
        press(allow = false)
        assertEquals(listOf("a 2 false"), answers)
        press(allow = true)
        assertEquals(listOf("a 2 false", "b 3 true"), answers)
    }

    @Test
    fun `a call that comes later shows the question again, in case it was hidden`() {
        questions.request(BAT_MIC, "a")
        clock += 1_900
        questions.request(BAT_MIC, "b")
        assertEquals(listOf(BAT_MIC), asked)
        clock += 200
        shown = null
        questions.request(OTHER_MIC, "c")
        assertEquals(listOf(BAT_MIC, BAT_MIC), asked)
        press(allow = true)
        press(allow = true)
        assertEquals(listOf("a 2 true", "b 2 true", "c 3 true"), answers)
    }

    @Test
    fun `a question that Android closed without an answer is asked again`() {
        questions.askAgain()
        assertEquals(emptyList<String>(), asked)
        questions.request(BAT_MIC, "a")
        shown = null
        questions.askAgain()
        assertEquals(listOf(BAT_MIC, BAT_MIC), asked)
        press(allow = true)
        questions.askAgain()
        assertEquals(listOf("a 2 true"), answers)
        assertEquals(listOf(BAT_MIC, BAT_MIC), asked)
    }

    @Test
    fun `a device that was allowed in the meantime needs no question`() {
        questions.request(BAT_MIC, "a")
        questions.request(OTHER_MIC, "b")
        allowed += OTHER_MIC
        press(allow = false)
        assertEquals(listOf("a 2 false", "b 3 true"), answers)
        assertEquals(listOf(BAT_MIC), asked)
    }
}
