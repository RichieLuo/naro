package chat.bato.naro

import android.graphics.Bitmap
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test

/**
 * Exercises the installed client against the isolated Rust host started by tests/run-desktop.mjs.
 */
class DesktopFlowTest {
    @get:Rule val screen = createAndroidComposeRule<MainActivity>()
    private val runner = InstrumentationRegistry.getInstrumentation()
    private val args = InstrumentationRegistry.getArguments()

    private fun visible(matcher: SemanticsMatcher) =
        screen.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()

    private fun waitFor(matcher: SemanticsMatcher) {
        screen.waitUntil(30_000) { visible(matcher) }
    }

    private fun capture(name: String) {
        if (args.getString("screenshots") != "1") return
        screen.waitForIdle()
        runner.uiAutomation.waitForIdle(350, 3000)
        val bitmap = runner.uiAutomation.takeScreenshot()
        File(screen.activity.getExternalFilesDir(null), "$name.png").outputStream().use {
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
        }
        bitmap.recycle()
    }

    @Test
    fun pairNavigateSendAndRestore() {
        val link = args.getString("pairing") ?: ""
        val cwd = args.getString("cwd") ?: ""
        assumeTrue(link.startsWith("http://127.0.0.1:") && cwd.isNotEmpty())
        val directory = (screen.activity.application as NaroApplication).directory
        screen.runOnIdle { directory.connect(link) }
        val firstAddress = requireNotNull(PairingLink.parse(link)).address
        screen.waitUntil(15_000) { directory.client?.address == firstAddress }
        waitFor(hasContentDescription("打开会话列表"))
        waitFor(hasText("Model Two", substring = true))
        capture("android-chat")
        screen.onNodeWithContentDescription("智能团队").performClick()
        waitFor(hasText("添加团队成员"))
        screen.onNodeWithText("添加团队成员").performScrollTo().performClick()
        waitFor(hasText("保存并启用"))
        screen.onNodeWithContentDescription("关闭").performClick()

        // Open the full-width session page from the middle of the conversation.
        screen.onRoot().performTouchInput {
            swipe(Offset(width * .22f, height * .56f), Offset(width * .77f, height * .57f), 270)
        }
        waitFor(hasContentDescription("搜索会话"))
        screen.onNodeWithContentDescription("搜索会话").performClick()
        screen.onNodeWithContentDescription("搜索会话或目录").performTextInput("test")
        screen.onNodeWithContentDescription("取消搜索").performClick()
        screen.waitForIdle()
        val right = screen.onRoot().getUnclippedBoundsInRoot().right
        val close = screen.onNodeWithContentDescription("返回会话")
        val searchBounds = screen.onNodeWithContentDescription("搜索会话").getUnclippedBoundsInRoot()
        val closeBounds = close.getUnclippedBoundsInRoot()
        assertTrue(searchBounds.right <= closeBounds.left)
        assertTrue(closeBounds.right >= right - 32.dp)
        screen.onNodeWithContentDescription("打开会话列表").assertDoesNotExist()
        screen.onNodeWithText("Android A").assertExists()
        capture("android-sidebar")
        screen.onRoot().performTouchInput {
            swipe(Offset(width * .69f, height * .56f), Offset(width * .20f, height * .56f), 250)
        }
        waitFor(hasContentDescription("打开会话列表"))

        screen.onNodeWithContentDescription("打开会话列表").performClick()
        close.performClick()
        waitFor(hasContentDescription("打开会话列表"))
        screen.onNodeWithContentDescription("打开会话列表").performClick()
        close.assertIsDisplayed()
        screen.runOnIdle { screen.activity.onBackPressedDispatcher.onBackPressed() }
        waitFor(hasContentDescription("打开会话列表"))
        screen.onNodeWithContentDescription("打开会话列表").performClick()
        screen.onNodeWithContentDescription("设置").performClick()
        waitFor(hasText("回复期间的发送方式"))
        screen.onNodeWithText("跟随系统").performClick()
        screen.onNodeWithText("深色").performClick()
        capture("android-settings-dark")
        screen.onNodeWithText("深色").performClick()
        screen.onNodeWithText("跟随系统").performClick()
        screen.runOnUiThread { screen.activity.onBackPressedDispatcher.onBackPressed() }
        waitFor(hasText("选择项目或文件夹"))
        screen.onNodeWithText("更多设置").assertDoesNotExist()
        screen.onNodeWithText("选择项目或文件夹").performClick()
        screen.onNodeWithText("电脑上的文件夹路径").performTextReplacement(cwd)
        screen.onNodeWithText("完成").performClick()
        val secondLink = requireNotNull(args.getString("secondPairing"))
        val secondCwd = requireNotNull(args.getString("secondCwd"))
        val firstHost = requireNotNull(directory.client)
        val sidebar = screen.onNodeWithContentDescription("打开会话列表")
        val input = screen.onNodeWithContentDescription("消息")
        // The mock Codex CLI holds this resumed image turn until explicitly stopped.
        val fixtureImage = json("name" to "fixture.png", "data" to
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC")
        val heldRun = kotlinx.coroutines.runBlocking {
            firstHost.post("/runs", json("provider" to "codex", "cwd" to cwd,
                "session_id" to "d637f227-050d-484d-bfa7-d43678be869a", "prompt" to "wait until cancelled",
                "model" to "model-two", "reasoning_effort" to "high", "fast_mode" to true,
                "images" to org.json.JSONArray().put(fixtureImage))).getString("id")
        }
        input.performTextInput("draft for first host")
        sidebar.performClick()
        screen.onNodeWithContentDescription("添加设备").performClick()
        screen.onNodeWithTag("pairing.manual").performScrollTo().performClick()
        screen.onNodeWithTag("pairing.address").performScrollTo().performTextInput(secondLink)
        screen.onNodeWithTag("pairing.connect").performScrollTo().performClick()
        val secondAddress = requireNotNull(PairingLink.parse(secondLink)).address
        screen.waitUntil(15_000) { directory.client?.address == secondAddress }
        screen.onNodeWithTag("devices.tabs").performScrollToKey(secondAddress)
        screen.onNodeWithText("Android B").assertExists()
        close.performClick()
        screen.onNodeWithText("draft for first host").assertDoesNotExist()
        screen.onNodeWithText("选择项目或文件夹").performClick()
        screen.onNodeWithText("电脑上的文件夹路径").performTextReplacement(secondCwd)
        screen.onNodeWithText("完成").performClick()
        screen.onNodeWithText("Claude Code").performClick()
        val prompt = "Android session check"
        val composer = screen.onNodeWithContentDescription("消息")
        composer.performTextInput(prompt)
        screen.onNodeWithContentDescription("发送").performClick()
        waitFor(hasText("Claude reply", substring = true))
        val modelChange = hasTestTag("conversation.modelChange")
        screen.onAllNodes(modelChange).assertCountEquals(0)
        screen.onNodeWithText("Claude Code · model-two").assertDoesNotExist()

        screen.onNodeWithTag("conversation.models").performClick()
        waitFor(hasText("模型设置"))
        val engineChoice = hasText("Codex") and !SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)
        screen.onNode(engineChoice).performClick()
        waitFor(hasText("Model Two"))
        screen.onNodeWithText("Model Two").performClick()
        waitFor(hasText("Model Listed Default"))
        screen.onNodeWithText("Model Listed Default").performClick()
        screen.onNodeWithTag("conversation.models").performClick()
        val switchNotice = modelChange and hasText("模型已从 Model Two 切换为 Model Listed Default")
        waitFor(switchNotice)
        screen.onNode(switchNotice).assertIsDisplayed()
        screen.onAllNodes(modelChange).assertCountEquals(1)
        capture("android-reply")

        val secondHost = requireNotNull(directory.client)
        sidebar.performClick()
        screen.onNodeWithTag("devices.tabs").performScrollToKey(firstHost.address)
        screen.onNodeWithTag("device." + firstHost.address).performClick()
        screen.waitUntil(15_000) { directory.client?.cacheScope == firstHost.cacheScope }
        close.performClick()
        waitFor(hasText("draft for first host"))
        val running = kotlinx.coroutines.runBlocking { firstHost.get("/activity").getJSONArray("running") }
        assertTrue("First host must still be running after the second host replied",
            (0 until running.length()).any { running.getJSONObject(it).optString("id") == heldRun })
        sidebar.performClick()
        screen.onNodeWithTag("devices.tabs").performScrollToKey(secondHost.address)
        screen.onNodeWithTag("device." + secondHost.address).performClick()
        screen.waitUntil(15_000) { directory.client?.cacheScope == secondHost.cacheScope }
        close.performClick()
        waitFor(hasText("Claude reply", substring = true))
        screen.onNodeWithText("draft for first host").assertDoesNotExist()
        val scope = directory.client!!.cacheScope
        screen.activityRule.scenario.recreate()
        waitFor(hasContentDescription("打开会话列表"))
        assertTrue(directory.client?.cacheScope == scope)
    }
}
