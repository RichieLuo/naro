package chat.bato.naro

import android.content.ContextWrapper
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import java.util.UUID
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class ConversationParityTest {
    @get:Rule val screen = createAndroidComposeRule<MainActivity>()

    @Test
    fun conversationReferenceLinksUseTheStoredIdAndCanBeDisabled() {
        val state = chatState()
        val missing = mutableStateOf(false)
        var opened = ""
        val reference = ChatReference("source-session", "Earlier conversation")
        val turn = ChatTurn("user", "Review the previous work", chatJson(
            "conversation_references" to JSONArray(listOf(reference.json())),
        ))
        screen.runOnUiThread {
            screen.activity.setContent {
                NaroAppearance(Preferences(state.context)) {
                    ChatMessage(
                        state, turn, "", {}, {}, {}, {},
                        unavailableReferences = if (missing.value) listOf(reference.id) else emptyList(),
                        onReference = { opened = it.id },
                    )
                }
            }
        }
        val link = screen.onNodeWithTag("conversation.reference.source-session")
        link.assertIsDisplayed().performClick()
        screen.runOnIdle {
            assertEquals(reference.id, opened)
            missing.value = true
        }
        link.assertIsNotEnabled()
    }

    @Test
    fun engineNamesFitInOneLineInEqualWidthSegments() {
        val selected = mutableStateOf("codex")
        val fontScale = mutableStateOf(1f)
        screen.runOnUiThread {
            screen.activity.setContent {
                NaroAppearance(Preferences(screen.activity)) {
                    val density = Density(LocalDensity.current.density, fontScale.value)
                    CompositionLocalProvider(LocalDensity provides density) {
                        // The quota card leaves 258 dp for the picker on a 320 dp phone.
                        Column(Modifier.width(258.dp)) {
                            ChatModelPicker(selected.value, null, "", { selected.value = it }, {}, {})
                        }
                    }
                }
            }
        }

        fun assertFullName(name: String) {
            val label = screen.onNodeWithText(name, useUnmergedTree = true).assertIsDisplayed()
            val layouts = mutableListOf<TextLayoutResult>()
            label.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            val layout = layouts.single()
            val message = "$name at font scale ${fontScale.value}"
            assertEquals(message, 1, layout.lineCount)
            assertEquals(message, name.length, layout.getLineEnd(0, visibleEnd = true))
            assertTrue(message, layout.getLineRight(0) <= label.fetchSemanticsNode().boundsInRoot.width + 1f)
        }

        for (scale in listOf(1f, 2f)) {
            screen.runOnIdle { fontScale.value = scale }
            for (provider in chatEngines) {
                val current = chatEngine(selected.value)
                assertFullName(current)
                screen.onNode(hasText(current) and hasClickAction()).performClick()
                val name = chatEngine(provider)
                screen.onAllNodes(hasText(name) and hasClickAction()).onLast().performClick()
                screen.runOnIdle { assertEquals(provider, selected.value) }
                assertFullName(name)
            }
        }
    }

    @Test
    fun fileChangesSummarizeHiddenFilesAndRevealEachDiff() {
        val state = chatState()
        val path = "src/preview/" + "long_directory_name_".repeat(5) + "Binary.png"
        val patch = "@@ -1 +1 @@\n-old\n+" + "new".repeat(120)
        val entries =
            JSONArray(
                listOf(
                    chatJson(
                        "path" to "README.md",
                        "added" to 1,
                        "removed" to 1,
                        "diff" to patch,
                        "truncated" to true,
                    ),
                    chatJson("path" to path, "added" to 0, "removed" to 0),
                    chatJson(
                        "path" to "src/Preview.kt",
                        "added" to 2,
                        "removed" to 0,
                        "diff" to "First\nSecond",
                    ),
                    chatJson("path" to "tests/PreviewTest.kt", "added" to 4, "removed" to 2),
                )
            )
        val turn =
            ChatTurn(
                "assistant",
                "Preview updated.",
                chatJson("work" to chatJson("changes" to entries)),
            )
        screen.runOnUiThread {
            screen.activity.setContent {
                NaroAppearance(Preferences(state.context)) {
                    Column(
                        Modifier.fillMaxWidth().padding(16.dp).verticalScroll(rememberScrollState())
                    ) {
                        ChatMessage(state, turn, "", {}, {}, {}, {})
                    }
                }
            }
        }
        val header = screen.onNodeWithText("已更改 4 个文件")
        header.assert(hasText("+7") and hasText("−3"))
        screen.onNodeWithText(path).assertIsDisplayed().assertHasNoClickAction()
        val hidden = screen.onNodeWithText("tests/PreviewTest.kt")
        hidden.assertDoesNotExist()
        screen.onNodeWithText("查看另外 1 个文件").performClick()
        hidden.assertIsDisplayed()
        screen.onNodeWithText("收起另外 1 个文件").performClick()
        hidden.assertDoesNotExist()

        val readme = screen.onNodeWithText("README.md")
        val diff = screen.onNodeWithText("仅显示部分变更", substring = true)
        diff.assertDoesNotExist()
        screen.onNodeWithText("README.md", useUnmergedTree = true).performTouchInput { click() }
        diff.assertIsDisplayed()
        val horizontalScroll =
            screen.onNode(
                SemanticsMatcher.keyIsDefined(SemanticsProperties.HorizontalScrollAxisRange)
            )
        horizontalScroll.performTouchInput { swipeLeft() }
        horizontalScroll.assert(
            SemanticsMatcher("diff has scrolled") {
                it.config[SemanticsProperties.HorizontalScrollAxisRange].value() > 0f
            }
        )
        readme.performClick()
        diff.assertDoesNotExist()
        header.performClick()
        readme.assertDoesNotExist()
        header.performClick()
        readme.assertIsDisplayed()
    }

    @Test
    fun effortTrackFollowsModelDefaultsAndSelectsOnlyAvailableTiers() {
        val state = chatState()
        fun model(id: String, default: String, vararg efforts: String) =
            chatJson(
                "id" to id,
                "label" to id,
                "default_reasoning_effort" to default,
                "reasoning_efforts" to JSONArray(efforts.map { chatJson("id" to it) }),
            )
        screen.runOnUiThread {
            state.model = "tiered-model"
            state.catalogs["codex"] =
                chatJson(
                    "models" to
                        JSONArray(
                            listOf(
                                model("tiered-model", "medium", "low", "medium", "high", "max"),
                                model("single-tier", "", "deep"),
                            )
                        )
                )
            screen.activity.setContent {
                NaroAppearance(Preferences(state.context)) {
                    Column(
                        Modifier.fillMaxWidth().padding(16.dp).verticalScroll(rememberScrollState())
                    ) {
                        ChatModels(state)
                    }
                }
            }
        }
        val rail = screen.onNodeWithTag("conversation.effort")
        val value = screen.onNodeWithTag("conversation.effortSelection")
        chatEngines.forEach { provider ->
            screen.onNodeWithTag("engine.picker.$provider", useUnmergedTree = true).assertIsDisplayed()
        }
        screen.onNodeWithTag("dropdown.selected.engine.codex", useUnmergedTree = true).assertDoesNotExist()
        value.assertTextEquals("medium")
        screen.onNode(hasText("medium") and hasClickAction()).assertIsSelected()
        screen.runOnIdle { assertEquals("", state.effort) }

        rail.performTouchInput { swipe(percentOffset(.02f, .5f), percentOffset(.98f, .5f)) }
        value.assertTextEquals("max")
        screen.onNode(hasText("low") and hasClickAction()).performClick().assertIsSelected()
        value.assertTextEquals("low")
        rail.performSemanticsAction(SemanticsActions.SetProgress) { it(2f) }
        value.assertTextEquals("high")
        screen.runOnIdle { assertEquals("high", state.effort) }

        screen.onNodeWithText("tiered-model").performClick()
        screen.onNodeWithTag("dropdown.option.engine.codex", useUnmergedTree = true).assertDoesNotExist()
        screen.onNode(hasText("tiered-model") and isSelected()).assertIsDisplayed()
        screen.onNodeWithText("single-tier").performClick()
        screen.onNode(hasText("tiered-model") and isSelected()).assertDoesNotExist()
        value.assertTextEquals("—")
        rail.performTouchInput { click() }
        value.assertTextEquals("deep")
        screen.runOnIdle { assertEquals("deep", state.effort) }
    }

    private fun chatState(): ChatState {
        val prefix = "parity-${UUID.randomUUID()}-"
        val context =
            object : ContextWrapper(screen.activity) {
                override fun getSharedPreferences(name: String, mode: Int) =
                    baseContext.getSharedPreferences(prefix + name, mode)
            }
        return ChatState(
            NaroApi(PairingLink.parse("http://127.0.0.1:18900")!!, PairingVault(context), { null }),
            context,
            ConversationTarget("codex", UUID.randomUUID().toString(), "/work"),
        )
    }
}
