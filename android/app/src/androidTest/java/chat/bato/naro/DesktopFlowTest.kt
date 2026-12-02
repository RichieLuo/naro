package chat.bato.naro

import android.graphics.Bitmap
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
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
        waitFor(hasContentDescription("打开会话列表"))
        waitFor(hasText("Model Two", substring = true))
        capture("android-chat")
        screen.onNodeWithContentDescription("智能团队").performClick()
        waitFor(hasText("添加团队成员"))
        screen.onNodeWithText("添加团队成员").performScrollTo().performClick()
        waitFor(hasText("保存并启用"))
        screen.onNodeWithContentDescription("关闭").performClick()

        // The drawer must follow a gesture starting in the middle of the conversation.
        screen.onRoot().performTouchInput {
            swipe(Offset(width * .22f, height * .56f), Offset(width * .77f, height * .57f), 270)
        }
        waitFor(hasContentDescription("搜索会话或目录"))
        capture("android-sidebar")
        screen.onRoot().performTouchInput {
            swipe(Offset(width * .69f, height * .56f), Offset(width * .20f, height * .56f), 250)
        }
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
        screen.onNodeWithText("选择项目或文件夹").performClick()
        screen.onNodeWithText("电脑上的文件夹路径").performTextReplacement(cwd)
        screen.onNodeWithText("完成").performClick()
        screen.onNodeWithText("Claude Code").performClick()
        val prompt = "Android session check"
        val composer = screen.onNodeWithContentDescription("消息")
        composer.performTextInput(prompt)
        screen.onNodeWithContentDescription("发送").performClick()
        waitFor(hasText("Claude reply", substring = true))
        capture("android-reply")

        val scope = directory.client!!.cacheScope
        screen.activityRule.scenario.recreate()
        waitFor(hasContentDescription("打开会话列表"))
        assertTrue(directory.client?.cacheScope == scope)
    }
}
