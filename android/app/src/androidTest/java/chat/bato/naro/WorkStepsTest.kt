package chat.bato.naro

import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.unit.dp
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class WorkStepsTest {
    @get:Rule val screen = createAndroidComposeRule<MainActivity>()

    @Test
    fun longWorkGroupsScrollUnderTheirHeaderAndStayOpenDuringUpdates() {
        val context = screen.activity
        val state =
            ChatState(
                NaroApi(
                    PairingLink.parse("http://127.0.0.1:18900")!!,
                    PairingVault(context),
                    { null },
                ),
                context,
                null,
            )
        fun message(status: String): ChatTurn {
            fun step(id: String, kind: String, text: String, state: String = "complete") =
                chatJson("id" to id, "kind" to kind, "text" to text, "status" to state)
            val steps =
                listOf(
                    step("thought", "reasoning", (1..35).joinToString("\n") { "Working line $it" }),
                    step("cmd", "command", "Last command", status),
                    step("note", "note", "Progress update"),
                    step("another", "thinking", "Brief thought"),
                )
            return ChatTurn(
                "assistant",
                "Reply",
                chatJson("work" to chatJson("steps" to JSONArray(steps))),
            )
        }
        val turn = mutableStateOf(message("running"))
        screen.runOnUiThread {
            context.setContent {
                NaroAppearance(Preferences(context)) {
                    Column(
                        Modifier.fillMaxWidth()
                            .height(430.dp)
                            .testTag("history")
                            .verticalScroll(rememberScrollState())
                    ) {
                        ChatMessage(state, turn.value, "", {}, {}, {}, {})
                        Spacer(Modifier.height(600.dp))
                    }
                }
            }
        }
        val header = screen.onNode(hasText("2 项") and hasClickAction())
        val body = screen.onNode(hasScrollAction() and !hasTestTag("history"))
        header.assertIsDisplayed()
        body.assertDoesNotExist()
        header.performClick()
        body.assertHeightIsEqualTo(200.dp)
        val headerTop = header.fetchSemanticsNode().boundsInRoot.top
        body.performTouchInput { swipeUp(durationMillis = 700) }
        screen.waitForIdle()
        val scroll = body.fetchSemanticsNode().config[SemanticsProperties.VerticalScrollAxisRange]
        assertTrue(scroll.value() > 0f)
        screen.onNodeWithText("Last command").performScrollTo().assertIsDisplayed()
        screen.runOnIdle { turn.value = message("complete") }
        screen.onNodeWithText("工作过程").assertIsDisplayed()
        screen.onNodeWithText("Last command").assertIsDisplayed()
        assertEquals(headerTop, header.fetchSemanticsNode().boundsInRoot.top, 1f)
        header.performClick()
        body.assertDoesNotExist()
        screen.onNodeWithText("Progress update").assertIsDisplayed()
        screen.onNodeWithText("思考").performClick()
        screen.onNodeWithText("Brief thought").assertIsDisplayed()
        val bounds = body.getUnclippedBoundsInRoot()
        assertTrue(bounds.bottom - bounds.top < 200.dp)
    }
}
