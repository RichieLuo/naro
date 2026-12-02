@file:Suppress("DEPRECATION")

package chat.bato.naro

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.SurfaceTexture
import android.hardware.Camera
import android.view.TextureView
import android.view.WindowManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.google.zxing.BinaryBitmap
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs

@Composable
internal fun PairScanner(onClose: () -> Unit, onRead: (String) -> Unit) {
    val context = LocalContext.current
    var permission by remember {
        mutableStateOf(
            context.checkSelfPermission(Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED
        )
    }
    val ask =
        rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
            permission = it
        }
    LaunchedEffect(Unit) { if (!permission) ask.launch(Manifest.permission.CAMERA) }
    var error by remember { mutableStateOf(false) }
    var invalid by remember { mutableStateOf(false) }
    val deliver by rememberUpdatedState(onRead)
    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(Modifier.fillMaxSize().background(NaroTheme.colors.canvas)) {
            Box(Modifier.fillMaxWidth().height(52.dp)) {
                TextButton(onClick = onClose, modifier = Modifier.align(Alignment.CenterStart)) {
                    Text(tr("关闭"))
                }
                Text(tr("扫码连接"), Modifier.align(Alignment.Center))
            }
            Box(
                Modifier.fillMaxSize().background(Color.Black),
                contentAlignment = Alignment.Center,
            ) {
                if (permission && !error) {
                    AndroidView(
                        factory = { ctx ->
                            PairCamera(
                                ctx,
                                { raw ->
                                    val link = PairingLink.parse(raw)
                                    if (
                                        link != null && (link.code != null || link.inviteId != null)
                                    ) {
                                        deliver(raw)
                                        true
                                    } else {
                                        invalid = true
                                        false
                                    }
                                },
                                { error = true },
                            )
                        },
                        modifier = Modifier.fillMaxSize(),
                    )
                    Box(
                        Modifier.size(236.dp)
                            .border(2.dp, Color.White.copy(alpha = .8f), RoundedCornerShape(18.dp))
                    )
                    Text(
                        if (invalid)
                            tr(
                                "请扫描 Naro 电脑端「设备连接 → 添加设备」里的配对二维码。",
                                "Scan the pairing QR code under Device connection → Add device on the computer.",
                                "接続先の「デバイス接続 → デバイスを追加」の QR コードをスキャンしてください。",
                            )
                        else
                            tr(
                                "将电脑「添加设备」里的二维码对准取景框。",
                                "Point the camera at the QR code shown in Add device on the computer.",
                                "コンピューターの「デバイスを追加」の QR コードを枠に合わせてください。",
                            ),
                        Modifier.align(Alignment.BottomCenter)
                            .padding(20.dp)
                            .background(Color.Black.copy(alpha = .72f), RoundedCornerShape(20.dp))
                            .padding(14.dp),
                        fontSize = 14.sp,
                        color = Color.White,
                    )
                } else
                    Text(
                        tr(
                            "请检查相机权限或手动连接。",
                            "Check camera access or connect manually.",
                            "カメラへのアクセスを確認するか、手動で接続してください。",
                        ),
                        Modifier.padding(20.dp),
                        color = Color.White,
                    )
            }
        }
    }
}

/**
 * Preview ownership follows window visibility, including background/foreground and a dismissed scan
 * dialog.
 */
private class PairCamera(
    context: Context,
    private val read: (String) -> Boolean,
    private val failed: () -> Unit,
) : TextureView(context), TextureView.SurfaceTextureListener {
    private var camera: Camera? = null
    private val worker = Executors.newSingleThreadExecutor()
    private val analyzing = AtomicBoolean(false)
    private var complete = false

    init {
        surfaceTextureListener = this
    }

    private fun startCamera() {
        val texture = surfaceTexture ?: return
        if (
            !isAttachedToWindow ||
                !isAvailable ||
                windowVisibility != VISIBLE ||
                camera != null ||
                complete
        )
            return
        try {
            val info = Camera.CameraInfo()
            val id =
                (0 until Camera.getNumberOfCameras()).firstOrNull {
                    Camera.getCameraInfo(it, info)
                    info.facing == Camera.CameraInfo.CAMERA_FACING_BACK
                } ?: 0
            Camera.getCameraInfo(id, info)
            val selected = Camera.open(id)
            camera = selected
            val params = selected.parameters
            val aspect = maxOf(width, height).toDouble() / minOf(width, height).coerceAtLeast(1)
            val candidates =
                params.supportedPreviewSizes
                    .filter { it.width in 640..1600 }
                    .ifEmpty { params.supportedPreviewSizes }
            val size =
                candidates.minBy {
                    abs(it.width.toDouble() / it.height - aspect) + abs(it.width - 1280) / 10000.0
                }
            params.setPreviewSize(size.width, size.height)
            if (
                Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE in
                    params.supportedFocusModes.orEmpty()
            )
                params.focusMode = Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE
            selected.parameters = params
            val rotation =
                (context.getSystemService(Context.WINDOW_SERVICE) as WindowManager)
                    .defaultDisplay
                    .rotation * 90
            val degrees =
                if (info.facing == Camera.CameraInfo.CAMERA_FACING_FRONT)
                    (360 - (info.orientation + rotation) % 360) % 360
                else (info.orientation - rotation + 360) % 360
            selected.setDisplayOrientation(degrees)
            val preview =
                if (degrees % 180 == 0) size.width.toFloat() / size.height
                else size.height.toFloat() / size.width
            val viewRatio = width.toFloat() / height.coerceAtLeast(1)
            val matrix = android.graphics.Matrix()
            matrix.setScale(
                maxOf(1f, preview / viewRatio),
                maxOf(1f, viewRatio / preview),
                width / 2f,
                height / 2f,
            )
            setTransform(matrix)
            selected.setPreviewTexture(texture)
            selected.setPreviewCallback { bytes, _ ->
                if (!complete && bytes != null && analyzing.compareAndSet(false, true)) {
                    // Decode luminance away from the UI thread. QR detection itself is orientation
                    // independent.
                    val frame = bytes.copyOf(size.width * size.height)
                    worker.execute {
                        val result =
                            runCatching {
                                    val source =
                                        PlanarYUVLuminanceSource(
                                            frame,
                                            size.width,
                                            size.height,
                                            0,
                                            0,
                                            size.width,
                                            size.height,
                                            false,
                                        )
                                    QRCodeReader()
                                        .decode(BinaryBitmap(HybridBinarizer(source)))
                                        .text
                                }
                                .getOrNull()
                        post {
                            if (camera === selected && !complete && result != null)
                                complete = read(result)
                            analyzing.set(false)
                        }
                    }
                }
            }
            selected.startPreview()
        } catch (_: Exception) {
            stopCamera()
            post { if (isAttachedToWindow) failed() }
        }
    }

    private fun stopCamera() {
        val old = camera ?: return
        camera = null
        old.setPreviewCallback(null)
        runCatching { old.stopPreview() }
        old.release()
    }

    override fun onWindowVisibilityChanged(visibility: Int) {
        super.onWindowVisibilityChanged(visibility)
        if (visibility == VISIBLE) post { startCamera() } else stopCamera()
    }

    override fun onDetachedFromWindow() {
        stopCamera()
        worker.shutdownNow()
        super.onDetachedFromWindow()
    }

    override fun onSurfaceTextureAvailable(surface: SurfaceTexture, width: Int, height: Int) =
        startCamera()

    override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean {
        stopCamera()
        return true
    }

    override fun onSurfaceTextureSizeChanged(surface: SurfaceTexture, width: Int, height: Int) {}

    override fun onSurfaceTextureUpdated(surface: SurfaceTexture) {}
}
