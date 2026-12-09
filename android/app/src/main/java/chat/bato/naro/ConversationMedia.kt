package chat.bato.naro

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.security.MessageDigest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val chatImageMax = 12 * 1024 * 1024
internal const val chatImageUploadLimit = 1_000_000
private const val chatImageCompressionFailed = "图片无法压缩到 1 MB 以下。"

private fun decodeChatBitmap(bytes: ByteArray, limit: Int): Bitmap? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    var scale = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / scale > limit) scale *= 2
    return BitmapFactory.decodeByteArray(
        bytes,
        0,
        bytes.size,
        BitmapFactory.Options().apply { inSampleSize = scale },
    )
}

internal fun prepareChatImage(bytes: ByteArray): Pair<ByteArray, String> {
    val spec = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, spec)
    require(spec.outWidth > 0 && spec.outHeight > 0) { "请选择 PNG、JPEG、GIF 或 WebP 图片。" }
    val extension = when (spec.outMimeType) {
        "image/gif" -> "gif"
        "image/webp" -> "webp"
        "image/png" -> "png"
        "image/jpeg" -> "jpg"
        else -> null
    }
    if (extension != null && bytes.size < chatImageUploadLimit) return bytes to extension
    var bitmap = if (Build.VERSION.SDK_INT >= 28) {
        ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            val edge = maxOf(info.size.width, info.size.height)
            if (edge > 2304) {
                val scale = 2304.0 / edge
                decoder.setTargetSize(
                    (info.size.width * scale).toInt().coerceAtLeast(1),
                    (info.size.height * scale).toInt().coerceAtLeast(1),
                )
            }
        }
    } else decodeChatBitmap(bytes, 2304) ?: error("无法读取图片")
    try {
        val transparent = chatHasTransparency(bitmap)
        val format = if (transparent) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG
        val qualities = if (transparent) intArrayOf(100) else intArrayOf(87, 76, 65)
        val result = ByteArrayOutputStream()
        while (true) {
            for (quality in qualities) {
                result.reset()
                if (bitmap.compress(format, quality, result) && result.size() in 1 until chatImageUploadLimit) {
                    return result.toByteArray() to if (transparent) "png" else "jpg"
                }
            }
            check(bitmap.width > 1 || bitmap.height > 1) { chatImageCompressionFailed }
            val smaller = Bitmap.createScaledBitmap(
                bitmap, maxOf(1, bitmap.width * 3 / 4), maxOf(1, bitmap.height * 3 / 4), true,
            )
            bitmap.recycle()
            bitmap = smaller
        }
    } finally {
        bitmap.recycle()
    }
}

private fun chatHasTransparency(bitmap: Bitmap): Boolean {
    if (!bitmap.hasAlpha()) return false
    val pixels = IntArray(bitmap.width)
    for (row in 0 until bitmap.height) {
        bitmap.getPixels(pixels, 0, bitmap.width, 0, row, bitmap.width, 1)
        if (pixels.any { it ushr 24 != 255 }) return true
    }
    return false
}

internal suspend fun addChatImage(s: ChatState, uri: Uri) {
    try {
        val asset =
            withContext(Dispatchers.IO) {
                val resolver = s.context.contentResolver
                val name =
                    resolver
                        .query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                        ?.use { if (it.moveToFirst()) it.getString(0) else null } ?: "image"
                val bytes =
                    resolver.openInputStream(uri)?.use { stream ->
                        val result = ByteArrayOutputStream()
                        val chunk = ByteArray(65536)
                        while (true) {
                            val n = stream.read(chunk)
                            if (n < 0) break
                            require(result.size() + n <= 32 * 1024 * 1024) { "图片超过大小限制" }
                            result.write(chunk, 0, n)
                        }
                        result.toByteArray()
                    } ?: error("无法读取图片")
                val (data, extension) = prepareChatImage(bytes)
                ChatImage(name, data = data, fileExtension = extension)
            }
        require(s.images.size < 4) { "最多可以附加四张图片。" }
        s.images += asset
        s.notice = ""
    } catch (e: Exception) {
        s.notice = chatFailure(e)
    }
}

private suspend fun chatImageBytes(s: ChatState, image: ChatImage): ByteArray =
    withContext(Dispatchers.IO) {
        image.data?.let {
            return@withContext it
        }
        val path = image.url
        require(
            path.startsWith("/api/runs/") ||
                path.startsWith("/api/previews/") ||
                path.startsWith("/api/file-previews/")
        ) {
            "无法预览图片"
        }
        // Permission-gated workspace previews are revalidated with the host on every open.
        if (!path.startsWith("/api/runs/") && !path.startsWith("/api/previews/inline-"))
            return@withContext s.api.bytes(path)
        val digest =
            MessageDigest.getInstance("SHA-256")
                .digest("${s.scope}\n$path".toByteArray())
                .joinToString("") { "%02x".format(it) }
        val dir = File(s.context.cacheDir, "naro-device/${s.scope}/images")
        dir.mkdirs()
        val file = File(dir, digest)
        if (file.isFile) {
            file.setLastModified(System.currentTimeMillis())
            return@withContext file.readBytes()
        }
        val bytes = s.api.bytes(path)
        if (s.api.cacheScope == s.scope && bytes.size <= chatImageMax)
            runCatching {
                val temp = File.createTempFile("incoming-", ".tmp", dir)
                try {
                    temp.writeBytes(bytes)
                    temp.renameTo(file)
                } finally {
                    temp.delete()
                }
                var total = 0L
                dir.listFiles()
                    ?.filterNot { it.name.endsWith(".tmp") }
                    ?.sortedByDescending { it.lastModified() }
                    ?.forEach {
                        total += it.length()
                        if (total > 80L * 1024 * 1024) it.delete()
                    }
            }
        bytes
    }

@Composable
private fun ChatPicture(
    s: ChatState,
    image: ChatImage,
    large: Boolean,
    modifier: Modifier = Modifier,
) {
    val p = NaroTheme.colors
    val result by
        produceState<Result<Bitmap>?>(null, s.scope, image, large) {
            value =
                try {
                    val bytes = chatImageBytes(s, image)
                    Result.success(
                        withContext(Dispatchers.Default) {
                            decodeChatBitmap(bytes, if (large) 4096 else 384) ?: error("无法预览图片")
                        }
                    )
                } catch (e: Exception) {
                    chatFailure(e)
                    Result.failure(e)
                }
        }
    Box(modifier, contentAlignment = Alignment.Center) {
        val bmp = result?.getOrNull()
        when {
            bmp != null ->
                Image(
                    bmp.asImageBitmap(),
                    image.name,
                    Modifier.fillMaxSize(),
                    contentScale = if (large) ContentScale.Fit else ContentScale.Crop,
                )
            result == null ->
                CircularProgressIndicator(
                    Modifier.size(20.dp),
                    color = if (large) Color.White else p.accent,
                )
            else ->
                ChatLabel(
                    image.name.ifBlank { tr("无法预览图片") },
                    12,
                    color = if (large) Color.White else p.muted,
                    lines = 2,
                )
        }
    }
}

@Composable
internal fun ChatImageStrip(
    s: ChatState,
    images: List<ChatImage>,
    onImage: (ChatImage) -> Unit,
    remove: ((ChatImage) -> Unit)? = null,
) {
    val p = NaroTheme.colors
    Row(
        Modifier.horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        images.forEach { img ->
            Box {
                ChatPicture(
                    s,
                    img,
                    false,
                    Modifier.size(84.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .background(p.soft)
                        .clickable { onImage(img) },
                )
                if (remove != null)
                    ChatGlyph(
                        "close",
                        tr("移除"),
                        Modifier.align(Alignment.TopEnd)
                            .size(24.dp)
                            .background(p.paper, CircleShape),
                    ) {
                        remove(img)
                    }
            }
        }
    }
}

@Composable
internal fun ChatGallery(s: ChatState, images: List<ChatImage>, start: Int, dismiss: () -> Unit) {
    if (images.isEmpty()) return
    val pager = rememberPagerState(start.coerceIn(images.indices)) { images.size }
    var zoomPage by remember { mutableIntStateOf(-1) }
    Dialog(
        onDismissRequest = dismiss,
        properties =
            DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(Modifier.fillMaxSize().background(Color.Black)) {
            HorizontalPager(
                pager,
                userScrollEnabled = zoomPage != pager.currentPage,
                modifier = Modifier.fillMaxSize(),
            ) { page ->
                val img = images[page]
                var zoom by remember(img) { mutableFloatStateOf(1f) }
                var offset by remember(img) { mutableStateOf(Offset.Zero) }
                LaunchedEffect(pager.currentPage) {
                    if (page != pager.currentPage) {
                        zoom = 1f
                        offset = Offset.Zero
                    }
                }
                BoxWithConstraints(Modifier.fillMaxSize().clip(RoundedCornerShape(0.dp))) {
                    val width = constraints.maxWidth
                    val height = constraints.maxHeight
                    val transform = rememberTransformableState { scale, pan, _ ->
                        zoom = (zoom * scale).coerceIn(1f, 5f)
                        val bound = Offset(width * (zoom - 1f) / 2, height * (zoom - 1f) / 2)
                        offset =
                            Offset(
                                (offset.x + pan.x).coerceIn(-bound.x, bound.x),
                                (offset.y + pan.y).coerceIn(-bound.y, bound.y),
                            )
                        zoomPage = if (zoom > 1f) page else -1
                    }
                    ChatPicture(
                        s,
                        img,
                        true,
                        Modifier.fillMaxSize()
                            .pointerInput(img) {
                                detectTapGestures(
                                    onDoubleTap = {
                                        zoom = if (zoom > 1f) 1f else 2.5f
                                        offset = Offset.Zero
                                        zoomPage = if (zoom == 1f) -1 else page
                                    }
                                )
                            }
                            .transformable(transform, canPan = { zoom > 1f })
                            .graphicsLayer {
                                scaleX = zoom
                                scaleY = zoom
                                translationX = offset.x
                                translationY = offset.y
                            },
                    )
                }
            }
            Row(
                Modifier.align(Alignment.TopCenter)
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .padding(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ChatLabel(
                    "${pager.currentPage+1} / ${images.size}  ${images[pager.currentPage].name}",
                    14,
                    color = Color.White,
                    modifier = Modifier.weight(1f),
                    lines = 1,
                )
                ChatGlyph("close", tr("关闭"), color = Color.White, onClick = dismiss)
            }
        }
    }
}
