package chat.bato.naro

import android.util.Xml
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.*
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.*
import java.io.StringReader
import org.xmlpull.v1.XmlPullParser

/**
 * Parse the desktop's escaped document format. Only text, formatting and user-activated links are
 * rendered.
 */
internal class WorkspaceMarkup(
    val tag: String,
    val attrs: Map<String, String> = emptyMap(),
    val text: String = "",
) {
    val children = mutableListOf<WorkspaceMarkup>()

    fun plain(): String = if (tag == "#text") text else children.joinToString("") { it.plain() }

    companion object {
        fun parse(markup: String): WorkspaceMarkup? =
            runCatching {
                    val parser =
                        Xml.newPullParser().apply {
                            setFeature(XmlPullParser.FEATURE_PROCESS_DOCDECL, false)
                            setInput(StringReader("<document>" + markup + "</document>"))
                        }
                    val stack = ArrayDeque<WorkspaceMarkup>()
                    var root: WorkspaceMarkup? = null
                    while (parser.eventType != XmlPullParser.END_DOCUMENT) {
                        when (parser.eventType) {
                            XmlPullParser.START_TAG -> {
                                val node =
                                    WorkspaceMarkup(
                                        parser.name,
                                        (0 until parser.attributeCount).associate {
                                            parser.getAttributeName(it) to
                                                parser.getAttributeValue(it)
                                        },
                                    )
                                if (stack.isEmpty()) root = node else stack.last().children += node
                                stack.addLast(node)
                            }
                            XmlPullParser.TEXT,
                            XmlPullParser.CDSECT ->
                                stack
                                    .lastOrNull()
                                    ?.children
                                    ?.add(WorkspaceMarkup("#text", text = parser.text))
                            XmlPullParser.END_TAG -> stack.removeLast()
                        }
                        parser.next()
                    }
                    root
                }
                .getOrNull()
    }
}

private val inlineMarkup =
    setOf("#text", "a", "code", "strong", "b", "em", "i", "s", "del", "span", "input", "br")
private val blankSpace = Regex("[\\t\\r\\n ]+")

internal fun WorkspaceMarkup.inline(
    colors: WorkspaceColors,
    preserve: Boolean,
    onLink: (String) -> Unit,
): AnnotatedString = buildAnnotatedString {
    fun AnnotatedString.Builder.visit(node: WorkspaceMarkup) {
        when (node.tag) {
            "#text" -> {
                append(if (preserve) node.text else node.text.replace(blankSpace, " "))
                return
            }
            "br" -> {
                append("\n")
                return
            }
            "input" -> {
                append(if (node.attrs.containsKey("checked")) "☑ " else "☐ ")
                return
            }
        }
        val start = length
        node.children.forEach { visit(it) }
        if (start == length) return
        if (node.tag == "a") {
            node.attrs["href"]?.let { href ->
                addLink(
                    LinkAnnotation.Clickable(
                        href,
                        TextLinkStyles(
                            SpanStyle(
                                color = colors.green,
                                textDecoration = TextDecoration.Underline,
                            )
                        ),
                    ) {
                        onLink(href)
                    },
                    start,
                    length,
                )
            }
            return
        }
        val style =
            when (node.tag) {
                "strong",
                "b",
                "th" -> SpanStyle(fontWeight = FontWeight.SemiBold)
                "em",
                "i" -> SpanStyle(fontStyle = FontStyle.Italic)
                "del",
                "s" -> SpanStyle(textDecoration = TextDecoration.LineThrough)
                "code" -> SpanStyle(fontFamily = FontFamily.Monospace)
                "span" -> {
                    val color =
                        when (node.attrs["class"]) {
                            "tok-comment",
                            "tok-operator" -> colors.muted
                            "tok-keyword",
                            "tok-tag",
                            "tok-removed" -> colors.danger
                            "tok-fn" -> if (colors.dark) Color(0xffc2a0fb) else Color(0xff8243a6)
                            "tok-type",
                            "tok-escape" -> colors.warning
                            "tok-string",
                            "tok-added",
                            "tok-property" -> colors.online
                            "tok-number",
                            "tok-constant" -> colors.green
                            else -> return
                        }
                    SpanStyle(color = color)
                }
                else -> return
            }
        addStyle(style, start, length)
    }
    visit(this@inline)
}

@Composable
internal fun WorkspaceBlock(node: WorkspaceMarkup, onLink: (String) -> Unit) {
    val p = NaroTheme.colors
    val clipboard = LocalClipboardManager.current
    when (node.tag) {
        "document",
        "li",
        "blockquote" -> {
            val blocks =
                remember(node) {
                    buildList<WorkspaceMarkup> {
                        for (child in node.children) {
                            if (child.tag !in inlineMarkup) add(child)
                            else if (lastOrNull()?.tag == "inline") last().children += child
                            else if (child.tag != "#text" || child.text.isNotBlank())
                                add(WorkspaceMarkup("inline").also { it.children += child })
                        }
                    }
                }
            Row(
                Modifier.fillMaxWidth().height(IntrinsicSize.Min),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (node.tag == "blockquote")
                    Spacer(
                        Modifier.width(3.dp).fillMaxHeight().background(p.green.copy(alpha = .5f))
                    )
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    blocks.forEach { WorkspaceBlock(it, onLink) }
                }
            }
        }
        "ul",
        "ol" ->
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                val start = node.attrs["start"]?.toIntOrNull() ?: 1
                node.children
                    .filter { it.tag == "li" }
                    .forEachIndexed { index, child ->
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(if (node.tag == "ol") "${start+index}." else "•", color = p.muted)
                            WorkspaceBlock(child, onLink)
                        }
                    }
            }
        "pre" ->
            Column(
                Modifier.fillMaxWidth().background(p.soft, RoundedCornerShape(11.dp)).padding(10.dp)
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ToolLabel(
                        node.children
                            .firstOrNull()
                            ?.attrs
                            ?.get("class")
                            .orEmpty()
                            .removePrefix("language-")
                    )
                    Spacer(Modifier.weight(1f))
                    ToolAction(tr("复制代码")) { clipboard.setText(AnnotatedString(node.plain())) }
                }
                HorizontalDivider(color = p.line)
                SelectionContainer {
                    Text(
                        node.inline(p, true, onLink),
                        Modifier.horizontalScroll(rememberScrollState()).padding(top = 8.dp),
                        fontSize = 13.sp,
                        lineHeight = 20.sp,
                        fontFamily = FontFamily.Monospace,
                        softWrap = false,
                        color = p.ink,
                    )
                }
            }
        "table" -> {
            val rows =
                node.children.flatMap {
                    if (it.tag == "tr") listOf(it) else it.children.filter { r -> r.tag == "tr" }
                }
            val columns =
                rows.maxOfOrNull { it.children.count { c -> c.tag in setOf("td", "th") } } ?: 0
            Row(
                Modifier.horizontalScroll(rememberScrollState())
                    .background(p.soft, RoundedCornerShape(8.dp))
                    .padding(4.dp)
            ) {
                for (i in 0 until columns) {
                    Column(Modifier.width(IntrinsicSize.Max)) {
                        rows.forEach { row ->
                            val cell =
                                row.children
                                    .filter { it.tag == "td" || it.tag == "th" }
                                    .getOrNull(i)
                            Text(
                                cell?.inline(p, false, onLink) ?: AnnotatedString(""),
                                Modifier.padding(horizontal = 7.dp, vertical = 6.dp),
                                fontSize = 14.sp,
                                lineHeight = 20.sp,
                                color = p.ink,
                                softWrap = false,
                            )
                            HorizontalDivider(color = p.line)
                        }
                    }
                }
            }
        }
        "hr" -> HorizontalDivider(color = p.line)
        else -> {
            val heading = node.tag in listOf("h1", "h2", "h3", "h4", "h5", "h6")
            val font =
                when (node.tag) {
                    "h1" -> 26
                    "h2" -> 22
                    else -> 16
                }
            SelectionContainer {
                Text(
                    node.inline(p, false, onLink),
                    if (heading) Modifier.semantics { heading() } else Modifier,
                    fontWeight = if (heading) FontWeight.Bold else FontWeight.Normal,
                    fontSize = font.sp,
                    lineHeight = (font + 7).sp,
                    color = p.ink,
                )
            }
        }
    }
}
