package moe.mana.app

import android.Manifest
import android.content.Intent
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import moe.mana.app.ui.ManaController
import moe.mana.app.ui.ManaRootScreen
import moe.mana.app.ui.theme.ManaMoeTheme

class MainActivity : ComponentActivity() {
    private val controller by viewModels<ManaController>()

    private val requestNotifPermission = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { _ -> }

    private val scanPairing = registerForActivityResult(ScanContract()) { result ->
        result.contents?.let(controller::reviewPairing)
    }

    private val requestCamera = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) {
            scanPairing.launch(
                ScanOptions()
                    .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                    .setPrompt("请扫描电脑上的配对二维码")
                    .setBeepEnabled(false)
                    // Let CaptureActivity use its manifest orientation instead of locking the current rotation.
                    .setOrientationLocked(false)
            )
        } else {
            controller.showPairingMessage("扫码需要相机权限。请在系统设置中允许使用相机，或选择「粘贴配对链接」。")
        }
    }

    private fun handlePairingIntent(intent: Intent) {
        if (intent.action == Intent.ACTION_VIEW) {
            controller.reviewPairing(intent.dataString.orEmpty())
            intent.data = null
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handlePairingIntent(intent)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null) handlePairingIntent(intent)

        setContent {
            val state by controller.state.collectAsState()
            ManaMoeTheme(
                followSystem = state.config.followSystemTheme,
                forceDark = state.config.forceDarkTheme,
                glassEnabled = state.config.liquidGlassEnabled,
            ) {
                ManaRootScreen(
                    controller = controller,
                    onScanPairing = { requestCamera.launch(Manifest.permission.CAMERA) },
                    onRequestNotificationPermission = {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                            requestNotifPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
                        }
                    },
                )
            }
        }
    }

    override fun onStart() {
        super.onStart()
        controller.startForegroundLoops()
    }

    override fun onStop() {
        super.onStop()
        controller.stopForegroundLoops()
    }
}
