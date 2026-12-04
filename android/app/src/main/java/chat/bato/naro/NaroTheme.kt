package chat.bato.naro

import android.app.Activity
import android.content.Context
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import org.json.JSONObject

@Immutable
data class WorkspaceColors(val dark: Boolean) {
    private fun color(light: Int, night: Int) =
        Color(0xff000000.toInt() or if (dark) night else light)

    val ink = color(0x11161d, 0xf2f2f2)
    val muted = color(0x4a5565, 0xababab)
    val placeholder = color(0x6c6c6c, 0x8b8b8b)
    val paper = color(0xffffff, 0x121212)
    val canvas = color(0xf3f6fb, 0x000000)
    val soft = color(0xeef3f9, 0x202020)
    val line = color(0xdce5f0, 0x363636)
    val accent = color(0x3570b5, 0x82b7f5)
    val tint = color(0xe6f0fb, 0x223752)
    val tintLine = color(0xbdd6f0, 0x45658a)
    val onAccent = color(0xffffff, 0x111111)
    val danger = color(0xba3e4c, 0xff94a1)
    val dangerSurface = color(0xfbeff1, 0x3b242d)
    val warning = color(0x9e600d, 0xf4b55e)
    val online = color(0x3a8f7a, 0x7bd8bd)
    val backdrop = color(0x334155, 0x000000).copy(alpha = if (dark) .55f else .22f)
    val panel = paper
    val field = soft
    val green = accent
    val softGreen = tint
    val background = if (dark) canvas else paper
}

internal class Preferences(context: Context) {
    private val store = context.getSharedPreferences("naro.settings", Context.MODE_PRIVATE)
    var language by mutableStateOf(store.getString("language", "zh-CN") ?: "zh-CN")
        private set

    var appearance by mutableStateOf(store.getString("appearance", "system") ?: "system")
        private set

    var sendMode by mutableStateOf(store.getString("sendMode", "queue") ?: "queue")
        private set

    fun change(key: String, value: String) {
        when (key) {
            "language" -> language = value
            "appearance" -> appearance = value
            "sendMode" -> sendMode = value
        }
        store.edit().putString(key, value).apply()
    }
}

private val LocalColors = staticCompositionLocalOf { WorkspaceColors(false) }
internal val LocalPrefs = staticCompositionLocalOf<Preferences> { error("No Naro settings") }
private val LocalCatalog = staticCompositionLocalOf { JSONObject() }

object NaroTheme {
    val colors: WorkspaceColors
        @Composable get() = LocalColors.current

    @Composable
    fun outlinedTextFieldColors(): TextFieldColors {
        val p = colors
        return OutlinedTextFieldDefaults.colors(
            focusedTextColor = p.ink,
            unfocusedTextColor = p.ink,
            errorTextColor = p.ink,
            cursorColor = p.accent,
            focusedPlaceholderColor = p.placeholder,
            unfocusedPlaceholderColor = p.placeholder,
            disabledPlaceholderColor = p.placeholder,
            errorPlaceholderColor = p.placeholder,
            // Material labels also occupy the hint position in empty, unfocused fields.
            focusedLabelColor = p.placeholder,
            unfocusedLabelColor = p.placeholder,
        )
    }
}

@Composable
fun tr(zh: String, en: String = zh, ja: String = zh): String {
    val entries = LocalCatalog.current.optJSONArray(zh)
    return when (LocalPrefs.current.language) {
        "en" -> if (en != zh) en else entries?.optString(0, en) ?: en
        "ja" -> if (ja != zh) ja else entries?.optString(1, ja) ?: ja
        else -> zh
    }
}

@Composable
internal fun NaroAppearance(prefs: Preferences, content: @Composable () -> Unit) {
    val dark =
        when (prefs.appearance) {
            "dark" -> true
            "light" -> false
            else -> isSystemInDarkTheme()
        }
    val context = LocalContext.current
    val colors = remember(dark) { WorkspaceColors(dark) }
    val catalog = remember {
        context.assets.open("i18n.json").bufferedReader().use { JSONObject(it.readText()) }
    }
    val scheme =
        (if (dark) darkColorScheme() else lightColorScheme()).copy(
            primary = colors.accent,
            onPrimary = colors.onAccent,
            primaryContainer = colors.tint,
            onPrimaryContainer = colors.ink,
            secondary = colors.accent,
            secondaryContainer = colors.tint,
            onSecondaryContainer = colors.ink,
            background = colors.background,
            onBackground = colors.ink,
            surface = colors.paper,
            onSurface = colors.ink,
            surfaceContainer = colors.soft,
            surfaceContainerHigh = colors.paper,
            surfaceContainerHighest = colors.soft,
            surfaceVariant = colors.soft,
            onSurfaceVariant = colors.muted,
            outline = colors.line,
            outlineVariant = colors.line,
            error = colors.danger,
            errorContainer = colors.dangerSurface,
        )
    SideEffect {
        (context as? Activity)?.window?.let { window ->
            WindowCompat.getInsetsController(window, window.decorView).apply {
                isAppearanceLightStatusBars = !dark
                isAppearanceLightNavigationBars = !dark
            }
        }
    }
    CompositionLocalProvider(
        LocalColors provides colors,
        LocalPrefs provides prefs,
        LocalCatalog provides catalog,
    ) {
        MaterialTheme(colorScheme = scheme) {
            CompositionLocalProvider(LocalContentColor provides colors.ink, content = content)
        }
    }
}

internal val languageNames = listOf("zh-CN" to "简体中文", "en" to "English", "ja" to "日本語")

@Composable
fun NaroLanguageSwitch() {
    val prefs = LocalPrefs.current
    var open by remember { mutableStateOf(false) }
    val colors = NaroTheme.colors
    val teal = if (colors.dark) Color(0xff5ac0cb) else Color(0xff256a7a)
    val label = tr("界面语言")
    Box {
        Box(
            Modifier.size(44.dp)
                .clip(CircleShape)
                .background(colors.paper.copy(alpha = .86f))
                .clickable { open = true }
                .semantics { contentDescription = label },
            contentAlignment = Alignment.Center,
        ) {
            Canvas(Modifier.size(20.dp)) {
                val stroke = Stroke(1.6.dp.toPx())
                drawCircle(teal, size.minDimension * .45f, style = stroke)
                drawOval(
                    teal,
                    Offset(size.width * .28f, size.height * .05f),
                    Size(size.width * .44f, size.height * .90f),
                    style = stroke,
                )
                for (y in listOf(.35f, .65f)) drawLine(
                    teal,
                    Offset(size.width * .1f, size.height * y),
                    Offset(size.width * .9f, size.height * y),
                    stroke.width,
                )
            }
        }
        DropdownMenu(
            expanded = open,
            onDismissRequest = { open = false },
            shape = RoundedCornerShape(16.dp),
            containerColor = colors.paper,
        ) {
            languageNames.forEach { (id, label) ->
                DropdownMenuItem(
                    text = { Text(label) },
                    trailingIcon = { if (id == prefs.language) Text("✓", color = colors.accent) },
                    onClick = {
                        prefs.change("language", id)
                        open = false
                    },
                )
            }
        }
    }
}

/** Layered fill and directional edge used by the floating phone controls. */
@Composable
internal fun Modifier.naroGlass(
    shape: Shape,
    raised: Boolean = false,
    focused: Boolean = false,
): Modifier {
    val p = NaroTheme.colors
    val surface = if (p.dark) Color(0xff242426) else Color(0xfffbfcfd)
    val fill =
        if (p.dark) listOf(Color(0xff2a2a2c), surface, Color(0xff1a1a1c))
        else
            listOf(
                Color.White.copy(alpha = .82f),
                surface.copy(alpha = .75f),
                p.soft.copy(alpha = .46f),
            )
    val edge =
        if (focused) listOf(p.tintLine, p.tintLine)
        else
            listOf(
                (if (p.dark) Color.White else p.ink).copy(alpha = if (p.dark) .18f else .15f),
                Color.White.copy(alpha = if (p.dark) .045f else .8f),
                (if (p.dark) Color.White else p.ink).copy(alpha = .16f),
            )
    return shadow(
            if (raised) 10.dp else 3.dp,
            shape,
            clip = false,
            ambientColor = Color.Black.copy(alpha = .24f),
            spotColor = Color.Black.copy(alpha = .22f),
        )
        .clip(shape)
        .background(Brush.verticalGradient(fill))
        .border(.7.dp, Brush.linearGradient(edge), shape)
}
