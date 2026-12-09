package chat.bato.naro

import android.annotation.SuppressLint
import android.content.Context
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.CancellationException
import org.json.JSONObject

internal sealed interface ConversationMarkupPart {
    val offset: Int

    data class Markdown(override val offset: Int, val text: String) : ConversationMarkupPart

    data class Visualization(override val offset: Int, val path: String, val title: String) :
        ConversationMarkupPart
}

private val visualizationFilePath = Regex("/api/file-previews/[a-f0-9]{64}")

internal fun conversationMarkupParts(
    text: String,
    offset: Int,
    references: List<JSONObject>,
): List<ConversationMarkupPart> {
    if (references.isEmpty()) return listOf(ConversationMarkupPart.Markdown(offset, text))
    val length = text.codePointCount(0, text.length)
    return buildList {
        var cursor = 0
        var cursorOffset = offset
        var start = offset
        val markdown = StringBuilder()
        for (reference in references) {
            val at = reference.optInt("offset", -1)
            val source = reference.s("source")
            val end = at + source.codePointCount(0, source.length)
            if (source.isEmpty() || at < cursorOffset || end > offset + length) continue
            val first = text.offsetByCodePoints(cursor, at - cursorOffset)
            if (!text.startsWith(source, first)) continue
            markdown.append(text, cursor, first)
            val path = reference.s("url")
            if (reference.optBoolean("visualization") && visualizationFilePath.matches(path)) {
                if (markdown.isNotBlank()) add(ConversationMarkupPart.Markdown(start, markdown.toString()))
                add(ConversationMarkupPart.Visualization(at, path, reference.s("label")))
                markdown.clear()
                start = end
            } else {
                markdown.append(reference.s("markdown"))
            }
            cursor = first + source.length
            cursorOffset = end
        }
        markdown.append(text, cursor, text.length)
        if (markdown.isNotBlank()) add(ConversationMarkupPart.Markdown(start, markdown.toString()))
    }
}

@Composable
internal fun ConversationVisualization(
    api: NaroApi,
    preview: ConversationMarkupPart.Visualization,
    onFile: (String) -> Unit,
) {
    val document by produceState<Result<String>?>(null, api, preview.path) {
        value = null
        try {
            val html = api.get(preview.path + "/visualization").s("html")
            check(html.isNotEmpty()) { "文件预览已失效，请刷新会话。" }
            value = Result.success(html)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            value = Result.failure(error)
        }
    }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(5.dp)) {
        ChatChip(preview.title) { onFile(preview.path) }
        val html = document?.getOrNull()
        if (html != null) {
            AndroidView(
                factory = ::VisualizationWebView,
                modifier = Modifier.fillMaxWidth().height(320.dp)
                    .clip(RoundedCornerShape(10.dp)).testTag("conversation.visualization"),
                onRelease = { it.destroy() },
                update = { it.show(html) },
            )
        } else {
            ChatLabel(tr(document?.exceptionOrNull()?.message ?: "正在读取文件…"), 12, color = NaroTheme.colors.muted)
        }
    }
}

@SuppressLint("SetJavaScriptEnabled")
private class VisualizationWebView(context: Context) : WebView(context) {
    @Volatile private var document: String? = null

    init {
        settings.javaScriptEnabled = true
        settings.javaScriptCanOpenWindowsAutomatically = false
        settings.allowFileAccess = false
        settings.allowContentAccess = false
        settings.mixedContentMode = android.webkit.WebSettings.MIXED_CONTENT_NEVER_ALLOW
        webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true

            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                if (!request.isForMainFrame || request.url.toString() != localDocument) return null
                return WebResourceResponse(
                    "text/html",
                    "UTF-8",
                    200,
                    "OK",
                    mapOf(
                        "Content-Security-Policy" to "sandbox allow-scripts; frame-ancestors 'none'",
                        "Cache-Control" to "no-store",
                    ),
                    document.orEmpty().byteInputStream(),
                )
            }
        }
    }

    fun show(html: String) {
        if (document == html) return
        document = html
        loadUrl(localDocument)
    }

    // The WebView gets a sandboxed document from memory, outside the paired host's origin.
    private val localDocument = "https://naro-visualization.invalid/"
}
