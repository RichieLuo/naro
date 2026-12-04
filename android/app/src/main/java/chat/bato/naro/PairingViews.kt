package chat.bato.naro

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.delay

@Composable
private fun PairButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    destructive: Boolean = false,
) {
    val c = NaroTheme.colors
    val glass =
        if (c.dark) listOf(Color.White.copy(alpha = .09f), Color.White.copy(alpha = .055f))
        else listOf(Color.White.copy(alpha = .82f), Color.White.copy(alpha = .43f))
    val edge =
        if (c.dark) listOf(Color.White.copy(alpha = .26f), Color.White.copy(alpha = .1f))
        else
            listOf(
                Color.White.copy(alpha = .95f),
                Color(0xffaab4c1).copy(alpha = .50f),
                Color.White.copy(alpha = .82f),
            )
    Box(
        modifier
            .fillMaxWidth()
            .heightIn(min = 55.dp)
            .shadow(
                2.dp,
                CircleShape,
                ambientColor = Color.Black.copy(alpha = .12f),
                spotColor = Color.Black.copy(alpha = .12f),
            )
            .clip(CircleShape)
            .background(Brush.verticalGradient(glass))
            .border(0.7.dp, Brush.linearGradient(edge), CircleShape)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            fontWeight = FontWeight.SemiBold,
            fontSize = 17.sp,
            color =
                (if (destructive) c.danger
                    else if (c.dark) Color(0xff5ac0cb) else Color(0xff256a7a))
                    .copy(alpha = if (enabled) 1f else .45f),
        )
    }
}

@Composable
private fun PairField(value: String, change: (String) -> Unit, label: String, tag: String) {
    val c = NaroTheme.colors
    BasicTextField(
        value,
        change,
        Modifier.fillMaxWidth()
            .testTag(tag)
            .clip(RoundedCornerShape(16.dp))
            .background(c.paper)
            .semantics { contentDescription = label }
            .padding(14.dp),
        textStyle = TextStyle(color = c.ink, fontSize = 17.sp),
        singleLine = true,
        cursorBrush = SolidColor(c.accent),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
        decorationBox = { inner ->
            Box {
                if (value.isEmpty()) Text(label, color = c.placeholder, fontSize = 16.sp)
                inner()
            }
        },
    )
}

@Composable
private fun PageHeader(
    title: String,
    onClose: (() -> Unit)? = null,
    trailing: @Composable () -> Unit = {},
) {
    Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 12.dp)) {
        if (onClose != null)
            TextButton(onClick = onClose, modifier = Modifier.align(Alignment.CenterStart)) {
                Text(tr("关闭"))
            }
        Text(
            title,
            Modifier.align(Alignment.Center).semantics { heading() },
            fontSize = 17.sp,
            fontWeight = FontWeight.SemiBold,
        )
        Box(Modifier.align(Alignment.CenterEnd)) { trailing() }
    }
}

@Composable
private fun AmbientPage(content: @Composable ColumnScope.() -> Unit) {
    val c = NaroTheme.colors
    Column(
        Modifier.fillMaxSize().background(c.canvas).drawBehind {
            if (!c.dark) {
                drawRect(
                    Brush.radialGradient(
                        listOf(c.accent.copy(alpha = .12f), Color.Transparent),
                        Offset(size.width * .18f, size.height * .02f),
                        380.dp.toPx(),
                    )
                )
                drawRect(
                    Brush.radialGradient(
                        listOf(Color(0xff6b9ef5).copy(alpha = .08f), Color.Transparent),
                        Offset(size.width * .88f, size.height * .92f),
                        320.dp.toPx(),
                    )
                )
            }
        },
        horizontalAlignment = Alignment.CenterHorizontally,
        content = content,
    )
}

@Composable
private fun Privacy(directory: DeviceDirectory, onClose: () -> Unit) {
    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        AmbientPage {
            PageHeader(tr("数据与隐私"), onClose)
            Column(
                Modifier.widthIn(max = 520.dp).verticalScroll(rememberScrollState()).padding(22.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Text(
                    tr("Naro 会保存你的登录方式和平台提供的用户标识，用于识别你。连接电脑后，还会保存这台电脑与你的关联。"),
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    tr("中继服务器：{url}").replace("{url}", directory.relay),
                    color = NaroTheme.colors.muted,
                    fontSize = 13.sp,
                )
                listOf(
                        "• 云端保存：内部用户 ID、第三方登录方式与稳定用户标识（默认不保存邮箱、姓名或头像）、名下电脑归属与可撤销接入凭证哈希、活跃登录会话哈希。",
                        "• 会话内容转发：任务提示词、回复、附件与文件预览通过 WSS 内存转发，不写入中继存储，但中继服务器在转发过程中可读取明文流量。",
                        "• 代理访问日志：官方与自托管反向代理按各自配置保留访问日志；应用与代理不记录密码、令牌、Cookie、授权码、邀请秘密、任务正文或附件内容。",
                        "• 账号删除：在「设置 → 登录与隐私」可随时删除 Naro 账号及云端数据并切断远程连接；本机项目文件与 CLI 历史不受影响。",
                    )
                    .forEach { item ->
                        val text =
                            if (item.startsWith("• 代理访问日志"))
                                tr(
                                    item,
                                    "• Proxy access logs are retained according to the official or self-hosted proxy configuration. Neither the app nor the proxy logs passwords, tokens, cookies, authorization codes, invitation secrets, prompts, or attachment contents.",
                                    "• プロキシのアクセスログは、公式またはセルフホスト環境の設定に従って保持されます。アプリとプロキシは、パスワード、トークン、Cookie、認証コード、招待シークレット、タスク本文、添付内容を記録しません。",
                                )
                            else tr(item)
                        Text(
                            text,
                            fontSize = 14.sp,
                            lineHeight = 20.sp,
                            color = NaroTheme.colors.muted,
                        )
                    }
            }
        }
    }
}

@Composable
private fun LoginSection(directory: DeviceDirectory) {
    val c = NaroTheme.colors
    var privacy by rememberSaveable { mutableStateOf(false) }
    var reload by remember { mutableIntStateOf(0) }
    LaunchedEffect(directory.relay, reload) {
        if (directory.relay != "https://relay.naro.chat") delay(300)
        directory.loadProviders()
    }
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        PairField(directory.relay, directory::editRelay, tr("中继服务器地址"), "pairing.relay")
        when {
            directory.providerError -> {
                Text(tr("无法获取支持的登录方式，请检查中继地址与网络。"), color = c.danger, fontSize = 13.sp)
                TextButton(onClick = { reload++ }) { Text(tr("重试")) }
            }
            directory.providers == null ->
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    CircularProgressIndicator(Modifier.size(17.dp), strokeWidth = 2.dp)
                    Text(tr("正在加载支持的登录方式…"), fontSize = 13.sp, color = c.muted)
                }
            directory.providers!!.isEmpty() ->
                Text(tr("当前中继服务器未配置任何登录方式。"), fontSize = 13.sp, color = c.muted)
            else ->
                providerNames
                    .filterKeys { it in directory.providers.orEmpty() }
                    .forEach { (id, name) ->
                        PairButton(
                            tr("使用 ${name} 继续", "Continue with $name", "$name で続行"),
                            { directory.authorize(id) },
                            enabled = !directory.authBusy,
                        )
                    }
        }
        if (directory.awaitingBrowser)
            TextButton(onClick = directory::cancelAuth) { Text(tr("取消")) }
        Text(
            tr("数据与隐私"),
            Modifier.clickable { privacy = true }.padding(vertical = 5.dp),
            color = c.muted,
            fontSize = 13.sp,
        )
    }
    if (privacy) Privacy(directory) { privacy = false }
}

@Composable
private fun DeviceRows(directory: DeviceDirectory, onSelected: () -> Unit) {
    val c = NaroTheme.colors
    Column {
        if (directory.loggedIn) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (directory.refreshing)
                    CircularProgressIndicator(Modifier.size(15.dp), strokeWidth = 2.dp)
                TextButton(
                    onClick = directory::refresh,
                    enabled = !directory.connecting && !directory.refreshing,
                ) {
                    Text(tr("刷新"))
                }
            }
            if (directory.cloudError)
                Text(
                    tr(
                        "无法刷新设备列表，请检查网络后重试。",
                        "Could not refresh the device list. Check your connection and try again.",
                        "デバイス一覧を更新できませんでした。ネットワークを確認して再試行してください。",
                    ),
                    color = c.danger,
                    fontSize = 13.sp,
                )
        }
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.paper)) {
            directory.devices.forEachIndexed { index, device ->
                val selected = directory.client?.address == device.address
                Row(
                    Modifier.fillMaxWidth()
                        .clickable(enabled = !directory.connecting) {
                            directory.connect(device.address, onSelected)
                        }
                        .padding(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Canvas(Modifier.size(22.dp)) {
                        val color = if (device.online) c.accent else c.muted
                        val w = size.width
                        val h = size.height
                        drawRoundRect(
                            color,
                            Offset(w * .08f, h * .12f),
                            androidx.compose.ui.geometry.Size(w * .84f, h * .61f),
                            androidx.compose.ui.geometry.CornerRadius(2.dp.toPx()),
                            style = androidx.compose.ui.graphics.drawscope.Stroke(1.5.dp.toPx()),
                        )
                        drawLine(
                            color,
                            Offset(w * .5f, h * .75f),
                            Offset(w * .5f, h * .91f),
                            1.5.dp.toPx(),
                        )
                        drawLine(
                            color,
                            Offset(w * .27f, h * .91f),
                            Offset(w * .73f, h * .91f),
                            1.5.dp.toPx(),
                        )
                    }
                    Column(Modifier.weight(1f)) {
                        Text(device.name, fontSize = 16.sp, fontWeight = FontWeight.Medium)
                        Text(
                            if (device.online) tr("在线") else tr("离线"),
                            color = if (device.online) c.online else c.muted,
                            fontSize = 12.sp,
                        )
                    }
                    Text(if (selected) "✓" else "›", color = if (selected) c.accent else c.muted)
                }
                if (index < directory.devices.lastIndex)
                    HorizontalDivider(Modifier.padding(start = 44.dp), color = c.line)
            }
            if (
                directory.loggedIn &&
                    directory.devices.isEmpty() &&
                    !directory.cloudError &&
                    !directory.refreshing
            ) {
                Text(
                    tr(
                        "暂无已绑定电脑。请在目标电脑打开 Naro 并登录同一账号。",
                        "No linked computers yet. Open Naro on your computer and sign in with the same account.",
                        "紐付けられた PC がありません。接続先 PC で Naro を開き、同じアカウントでログインしてください。",
                    ),
                    Modifier.padding(16.dp),
                    color = c.muted,
                    fontSize = 14.sp,
                )
            }
        }
    }
}

@Composable
private fun PairActions(directory: DeviceDirectory, showDevices: Boolean = true, onSelected: () -> Unit) {
    val c = NaroTheme.colors
    var manual by rememberSaveable { mutableStateOf(false) }
    var scanner by rememberSaveable { mutableStateOf(false) }
    var address by remember { mutableStateOf("") }
    val pending = directory.verificationCode
    if (pending != null) {
        Column(
            Modifier.fillMaxWidth()
                .clip(RoundedCornerShape(20.dp))
                .background(c.paper)
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(tr("等待目标电脑确认…"), fontWeight = FontWeight.SemiBold)
            Text(
                pending,
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold,
                fontSize = 28.sp,
                color = c.accent,
            )
            Text(tr("请在目标电脑核对上方验证码并点击「允许」。"), fontSize = 13.sp, color = c.muted)
            TextButton(onClick = directory::cancelPairing) { Text(tr("取消")) }
        }
    } else {
        if (showDevices) DeviceRows(directory, onSelected)
        Row(verticalAlignment = Alignment.CenterVertically) {
            TextButton(
                enabled = !directory.connecting,
                onClick = { scanner = true },
                modifier = Modifier.testTag("pairing.scan"),
            ) {
                Text(tr("扫码连接"))
            }
            TextButton(
                enabled = !directory.connecting,
                onClick = { manual = !manual },
                modifier = Modifier.testTag("pairing.manual"),
            ) {
                Text(tr("手动连接", "Connect manually", "手動で接続"))
            }
        }
        if (manual) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                PairField(
                    address,
                    { address = it },
                    tr("完整邀请链接或本机地址", "Full invitation link or local address", "招待リンクまたはローカルアドレス"),
                    "pairing.address",
                )
                PairButton(
                    tr("申请配对连接"),
                    { directory.connect(address, onSelected) },
                    Modifier.testTag("pairing.connect"),
                    address.isNotBlank() && !directory.connecting,
                )
            }
        }
        if (directory.connecting)
            CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
    }
    if (directory.issue.isNotEmpty())
        Text(pairingMessage(directory.issue), color = c.danger, fontSize = 13.sp)
    if (scanner)
        PairScanner(
            onClose = { scanner = false },
            onRead = {
                scanner = false
                directory.connect(it, onSelected)
            },
        )
}

@Composable
fun PairingHome(directory: DeviceDirectory, onSettings: () -> Unit) {
    LaunchedEffect(directory.loggedIn) { directory.refresh() }
    AmbientPage {
        PageHeader("Naro") {
            if (directory.loggedIn) {
                val settings = tr("设置")
                TextButton(onClick = onSettings) {
                    Text(
                        "⚙",
                        Modifier.semantics { contentDescription = settings },
                        fontSize = 21.sp,
                    )
                }
            } else NaroLanguageSwitch()
        }
        Column(
            Modifier.widthIn(max = 508.dp)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 24.dp, vertical = 22.dp),
            verticalArrangement = Arrangement.spacedBy(24.dp),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                val shape = RoundedCornerShape(18.dp)
                Image(
                    painterResource(R.drawable.naro_brand),
                    null,
                    Modifier.size(64.dp)
                        .shadow(8.dp, shape, spotColor = NaroTheme.colors.accent.copy(alpha = .24f))
                        .clip(shape),
                )
                Text(
                    tr("连接你的电脑", "Connect your computer", "コンピュータに接続"),
                    Modifier.semantics { heading() },
                    fontSize = 34.sp,
                    lineHeight = 40.sp,
                    fontWeight = FontWeight.Bold,
                )
                Text(
                    if (directory.loggedIn)
                        tr(
                            "点击下方电脑即可连接；首次连接会在目标电脑弹出授权确认。",
                            "Tap a computer below to connect. First-time access prompts for confirmation on that computer.",
                            "下のコンピューターをタップして接続します。初回は接続先 PC で承認ダイアログが表示されます。",
                        )
                    else
                        tr(
                            "登录你的 Naro 账号以访问名下远程电脑；首次控制新电脑时，需要在目标电脑本机点击确认。",
                            "Sign in to your Naro account to reach your computers. First-time control requires local confirmation on the target computer.",
                            "Naro アカウントにログインして自分の PC に接続します。初回接続時は対象 PC での承認が必要です。",
                        ),
                    fontSize = 17.sp,
                    lineHeight = 23.sp,
                    color = NaroTheme.colors.muted,
                )
            }
            if (directory.loggedIn) PairActions(directory) {}
            else {
                LoginSection(directory)
                if (directory.devices.isNotEmpty()) DeviceRows(directory) {}
                if (directory.issue.isNotEmpty())
                    Text(
                        pairingMessage(directory.issue),
                        color = NaroTheme.colors.danger,
                        fontSize = 13.sp,
                    )
            }
        }
    }
}

@Composable
fun DeviceList(directory: DeviceDirectory, onClose: () -> Unit, adding: Boolean = false) {
    var confirm by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(directory.loggedIn) { directory.refresh() }
    AmbientPage {
        PageHeader(if (adding) tr("添加设备", "Add device", "デバイスを追加") else tr("设备列表"), onClose)
        Column(
            Modifier.widthIn(max = 564.dp)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(22.dp),
            verticalArrangement = Arrangement.spacedBy(24.dp),
        ) {
            if (!directory.loggedIn) LoginSection(directory)
            PairActions(directory, showDevices = !adding, onSelected = onClose)
            if (directory.client != null)
                PairButton(
                    if (adding) tr("解除当前设备配对", "Unpair current device", "現在のデバイスのペアリングを解除")
                    else tr("解除配对", "Unpair", "ペアリングを解除"),
                    { confirm = true },
                    enabled = !directory.connecting,
                    destructive = true,
                )
        }
    }
    if (confirm)
        AlertDialog(
            onDismissRequest = { confirm = false },
            title = { Text(tr("解除配对", "Unpair", "ペアリングを解除")) },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirm = false
                        directory.disconnect(onClose)
                    }
                ) {
                    Text(tr("解除配对", "Unpair", "ペアリングを解除"), color = NaroTheme.colors.danger)
                }
            },
            dismissButton = { TextButton(onClick = { confirm = false }) { Text(tr("取消")) } },
        )
}

@Composable
private fun AccountRow(
    label: String,
    icon: String,
    enabled: Boolean,
    color: Color = NaroTheme.colors.ink,
    trailing: String? = null,
    onClick: () -> Unit,
) {
    Row(
        Modifier.fillMaxWidth()
            .heightIn(min = 44.dp)
            .clickable(enabled = enabled, onClick = onClick),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        AccountGlyph(icon, color)
        Text(
            label,
            Modifier.weight(1f),
            fontSize = 15.sp,
            fontWeight = FontWeight.Medium,
            color = color,
        )
        if (trailing != null) Text(trailing, fontSize = 18.sp, color = NaroTheme.colors.muted)
    }
}

@Composable
private fun AccountGlyph(icon: String, color: Color) {
    Canvas(Modifier.size(20.dp)) {
        val unit = size.width / 20f
        val stroke = androidx.compose.ui.graphics.drawscope.Stroke(1.3f * unit)
        fun line(x: Int, y: Int, toX: Int, toY: Int) =
            drawLine(
                color,
                Offset(x * unit, y * unit),
                Offset(toX * unit, toY * unit),
                stroke.width,
                androidx.compose.ui.graphics.StrokeCap.Round,
            )
        when (icon) {
            "trash" -> {
                line(3, 5, 17, 5)
                line(7, 3, 13, 3)
                line(5, 6, 6, 17)
                line(6, 17, 14, 17)
                line(14, 17, 15, 6)
                line(8, 8, 8, 14)
                line(12, 8, 12, 14)
            }
            "link" -> {
                drawArc(
                    color,
                    128f,
                    257f,
                    false,
                    Offset(2 * unit, 9 * unit),
                    androidx.compose.ui.geometry.Size(9 * unit, 8 * unit),
                    style = stroke,
                )
                drawArc(
                    color,
                    -52f,
                    257f,
                    false,
                    Offset(9 * unit, 2 * unit),
                    androidx.compose.ui.geometry.Size(9 * unit, 8 * unit),
                    style = stroke,
                )
                line(7, 13, 13, 7)
            }
            "close" -> {
                line(5, 5, 15, 15)
                line(15, 5, 5, 15)
            }
            "privacy" -> {
                line(4, 10, 4, 4)
                line(7, 10, 7, 3)
                line(10, 10, 10, 2)
                line(13, 11, 13, 4)
                line(4, 10, 3, 9)
                line(3, 9, 2, 11)
                line(2, 11, 6, 17)
                line(6, 17, 12, 17)
                line(12, 17, 17, 10)
                line(17, 10, 16, 8)
                line(16, 8, 13, 11)
            }
            "logout" -> {
                line(10, 3, 4, 3)
                line(4, 3, 4, 17)
                line(4, 17, 10, 17)
                line(9, 10, 18, 10)
                line(15, 7, 18, 10)
                line(15, 13, 18, 10)
            }
        }
    }
}

@Composable
fun AccountSettings(directory: DeviceDirectory) {
    val c = NaroTheme.colors
    var privacy by rememberSaveable { mutableStateOf(false) }
    var links by rememberSaveable { mutableStateOf(false) }
    var confirm by rememberSaveable { mutableStateOf(false) }
    var reload by remember { mutableIntStateOf(0) }
    val enabled = !directory.authBusy
    LaunchedEffect(directory.loggedIn, directory.linkedProviders) {
        links = false
        confirm = false
    }
    Column(Modifier.fillMaxWidth()) {
        if (directory.loggedIn) {
            LaunchedEffect(directory.relay, reload) {
                directory.refresh()
                directory.loadProviders()
            }
            Column(
                Modifier.padding(bottom = 10.dp),
                verticalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                Text(
                    tr("当前登录方式：{provider}")
                        .replace(
                            "{provider}",
                            providerNames[directory.loginProvider] ?: directory.loginProvider,
                        ),
                    color = c.ink,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                if (directory.linkedProviders.size > 1)
                    Text(
                        tr("已绑定：{providers}")
                            .replace(
                                "{providers}",
                                providerNames
                                    .filterKeys { it in directory.linkedProviders }
                                    .values
                                    .joinToString(", "),
                            ),
                        color = c.muted,
                        fontSize = 13.sp,
                    )
                Text(
                    tr("名下电脑：{count} 台").replace("{count}", directory.computerCount.toString()),
                    color = c.muted,
                    fontSize = 13.sp,
                )
            }
            val other = directory.providers.orEmpty().filter { it !in directory.linkedProviders }
            if (directory.supportsLinking && other.isNotEmpty()) {
                HorizontalDivider(color = c.line)
                AccountRow(tr("绑定其他账号"), "link", enabled, trailing = if (links) "⌃" else "⌄") {
                    links = !links
                }
                if (links)
                    other.forEach { id ->
                        Box(
                            Modifier.fillMaxWidth()
                                .heightIn(min = 44.dp)
                                .clickable(enabled = enabled) { directory.authorize(id, true) }
                                .padding(start = 30.dp),
                            contentAlignment = Alignment.CenterStart,
                        ) {
                            Text(
                                tr("绑定 {provider}")
                                    .replace("{provider}", providerNames[id].orEmpty()),
                                fontSize = 15.sp,
                                color = c.accent,
                            )
                        }
                    }
            } else if (directory.providerError)
                TextButton(onClick = { reload++ }) { Text(tr("重试")) }
            if (directory.awaitingBrowser)
                AccountRow(tr("取消"), "close", true, onClick = directory::cancelAuth)
            HorizontalDivider(color = c.line)
            AccountRow(tr("数据与隐私"), "privacy", enabled, trailing = "›") { privacy = true }
            HorizontalDivider(color = c.line)
            if (confirm) {
                Text(
                    tr(
                        "将立即删除云端内部用户 ID、第三方登录关联、名下电脑绑定与活跃会话，并立即切断所有远程接入。反代访问日志与备份将按对应中继部署的保留规则自然清除。本机项目文件与 CLI 历史不会被删除。"
                    ),
                    Modifier.padding(top = 10.dp),
                    fontSize = 13.sp,
                    color = c.muted,
                )
                AccountRow(tr("取消"), "close", enabled) { confirm = false }
                AccountRow(tr("确认永久删除"), "trash", enabled, c.danger) { directory.endAccount(true) }
            } else AccountRow(tr("删除 Naro 账号及云端数据"), "trash", enabled, c.danger) { confirm = true }
            Row(
                Modifier.padding(top = 8.dp)
                    .fillMaxWidth()
                    .heightIn(min = 44.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(c.dangerSurface)
                    .border(1.dp, c.danger, RoundedCornerShape(12.dp))
                    .clickable(enabled = enabled) { directory.endAccount(false) }
                    .padding(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                AccountGlyph("logout", c.danger)
                Text(
                    tr("退出登录"),
                    color = c.danger,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                )
            }
        } else {
            Text(
                tr("尚未登录 Naro 账号。"),
                Modifier.padding(bottom = 10.dp),
                fontSize = 13.sp,
                color = c.muted,
            )
            LoginSection(directory)
        }
        if (directory.issue.isNotEmpty())
            Text(
                pairingMessage(directory.issue),
                Modifier.padding(top = 10.dp),
                color = c.danger,
                fontSize = 13.sp,
            )
    }
    if (privacy) Privacy(directory) { privacy = false }
}

@Composable
internal fun pairingMessage(message: String): String =
    when (message) {
        "登录校验失败。" -> tr(message, "Sign-in verification failed.", "ログインの検証に失敗しました。")
        "登录未完成，请重试。" ->
            tr(message, "Sign-in was incomplete. Try again.", "ログインが完了していません。もう一度お試しください。")
        "无法启动第三方登录。" -> tr(message, "Could not open the sign-in provider.", "ログインサービスを開けませんでした。")
        "请先登录目标电脑所属中继的 Naro 账号。" ->
            tr(
                message,
                "Sign in to the Naro relay used by the target computer first.",
                "接続先のコンピューターと同じ Naro リレーにログインしてください。",
            )
        "请输入有效的中继 HTTPS 地址。" ->
            tr(message, "Enter a valid HTTPS relay address.", "有効な HTTPS リレーアドレスを入力してください。")
        "目标电脑返回的配对挑战无效。" ->
            tr(
                message,
                "The computer returned an invalid pairing challenge.",
                "接続先のペアリングチャレンジが無効です。",
            )
        "等待目标电脑确认超时，请重试。" ->
            tr(
                message,
                "Approval timed out. Request pairing again.",
                "承認がタイムアウトしました。ペアリングをやり直してください。",
            )
        "请粘贴目标电脑「添加设备」生成的完整邀请链接。" ->
            tr(
                message,
                "Paste the complete invitation from Add device on the target computer.",
                "接続先の「デバイスを追加」で生成した招待リンクをすべて貼り付けてください。",
            )
        "请输入电脑端显示的 8 位配对码。" ->
            tr(
                message,
                "Enter the 8-digit pairing code shown on the computer.",
                "コンピューターに表示された 8 桁のペアリングコードを入力してください。",
            )
        else -> tr(message)
    }
