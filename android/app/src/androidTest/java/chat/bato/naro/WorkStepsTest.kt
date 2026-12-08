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
        screen.onNodeWithContentDescription("回到底部").assertDoesNotExist()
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

    @Test
    fun runningThinkingFollowsNewContentOnlyAtTheBottom() {
        val context = screen.activity
        val state = ChatState(
            NaroApi(PairingLink.parse("http://127.0.0.1:18900")!!, PairingVault(context), { null }),
            context,
            null,
        )
        fun thinking(count: Int, status: String = "running") = ChatTurn(
            "assistant",
            "",
            chatJson("work" to chatJson("steps" to JSONArray(listOf(chatJson(
                "id" to "thought",
                "kind" to "reasoning",
                "status" to status,
                "text" to (1..count).joinToString("\n\n") { "Thinking line $it" },
            ))))),
        )
        val turn = mutableStateOf(thinking(24))
        screen.runOnUiThread {
            context.setContent {
                NaroAppearance(Preferences(context)) {
                    ChatMessage(state, turn.value, "", {}, {}, {}, {})
                }
            }
        }
        val header = screen.onNodeWithText("正在思考")
        val body = screen.onNode(hasScrollAction())
        val jump = screen.onNodeWithContentDescription("回到底部")
        fun position() = body.fetchSemanticsNode().config[SemanticsProperties.VerticalScrollAxisRange]
        fun assertBottom() {
            val axis = position()
            assertEquals(axis.maxValue(), axis.value(), 1f)
            jump.assertDoesNotExist()
        }
        body.assertDoesNotExist()
        header.performClick()
        assertBottom()
        screen.runOnIdle { turn.value = thinking(36) }
        assertBottom()

        body.performTouchInput { swipeDown(durationMillis = 600) }
        jump.assertIsDisplayed()
        val reading = position().value()
        screen.runOnIdle { turn.value = thinking(48) }
        assertEquals(reading, position().value(), 1f)
        jump.performClick()
        assertBottom()
        screen.runOnIdle { turn.value = thinking(60) }
        assertBottom()

        body.performTouchInput { swipeDown(durationMillis = 600) }
        jump.assertIsDisplayed()
        header.performClick()
        body.assertDoesNotExist()
        header.performClick()
        assertBottom()
        body.performTouchInput { swipeDown(durationMillis = 600) }
        jump.assertIsDisplayed()
        screen.runOnIdle { turn.value = thinking(60, "complete") }
        jump.assertDoesNotExist()
    }
}
