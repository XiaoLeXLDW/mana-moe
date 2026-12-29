package moe.mana.app.ui

import android.content.Intent
import android.net.Uri
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Bolt
import androidx.compose.material.icons.rounded.ConfirmationNumber
import androidx.compose.material.icons.rounded.DoneAll
import androidx.compose.material.icons.rounded.DragIndicator
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.VerticalAlignTop
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.zIndex
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import moe.mana.app.BuildConfig
import moe.mana.app.R
import moe.mana.app.data.RADAR_ONLY_SOURCE
import moe.mana.app.data.TimeFormatters
import moe.mana.app.data.isCleartextLan
import moe.mana.app.glass.ManaLiquidBottomBar
import moe.mana.app.glass.glassBackdrop
import moe.mana.app.glass.rememberGlassBackdrop
import moe.mana.app.model.DaemonSettings
import moe.mana.app.model.LocalAppConfig
import moe.mana.app.model.ManaEvent
import moe.mana.app.model.ManualCalibrationRequest
import moe.mana.app.model.NtfyMode
import moe.mana.app.model.QuotaSeverity
import moe.mana.app.model.QuotaWindow
import moe.mana.app.model.RadarIncidentItem
import moe.mana.app.model.RadarNewsItem
import moe.mana.app.model.RadarSnapshot
import moe.mana.app.model.RadarTrackItem
import moe.mana.app.model.isSafeHttpsUrl
import moe.mana.app.notify.ManaNotifier
import moe.mana.app.ui.theme.LocalCardBackdrop
import moe.mana.app.ui.theme.LocalManaPalette
import moe.mana.app.ui.theme.ManaAmbientBackdrop
import moe.mana.app.ui.theme.manaGlassCard
import kotlin.math.roundToInt

@Composable
fun ManaRootScreen(
    controller: ManaController,
    onScanPairing: () -> Unit,
    onRequestNotificationPermission: () -> Unit,
) {
    val state by controller.state.collectAsState()
    val p = LocalManaPalette.current
    var showCalibrateDialog by remember { mutableStateOf(false) }

    val skyBackdrop = rememberGlassBackdrop()
    val navBackdrop = rememberGlassBackdrop()
    val imeVisible = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    val glassActive = p.glassEnabled && Build.VERSION.SDK_INT >= 33

    CompositionLocalProvider(LocalCardBackdrop provides skyBackdrop) {
        Box(modifier = Modifier.fillMaxSize()) {
            // Layer 1 + 2: Ambient luminous backdrop + scrollable content captured into navBackdrop
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .glassBackdrop(navBackdrop, enabled = glassActive && !imeVisible)
            ) {
                ManaAmbientBackdrop(skyBackdrop = skyBackdrop, glassActive = glassActive)

                if (state.showNotificationCenter) {
                    BackHandler { controller.closeNotificationCenter() }
                    NotificationCenterScreen(
                        state = state,
                        onBack = controller::closeNotificationCenter,
                        onMarkAllRead = controller::markAllEventsRead,
                    )
                } else {
                    Column(modifier = Modifier.fillMaxSize()) {
                        ManaTopBar(
                            state = state,
                            onRefresh = { controller.refreshNow(silent = false) },
                            onOpenNotifications = controller::openNotificationCenter,
                        )
                        AnimatedVisibility(visible = !state.statusBanner.isNullOrBlank()) {
                            StatusBannerCard(
                                text = state.statusBanner.orEmpty(),
                                isError = false,
                                onDismiss = controller::dismissBanner,
                            )
                        }
                        AnimatedVisibility(visible = !state.errorMessage.isNullOrBlank()) {
                            StatusBannerCard(
                                text = state.errorMessage.orEmpty(),
                                isError = true,
                                onDismiss = null,
                            )
                        }

                        Box(modifier = Modifier.weight(1f)) {
                            when (state.selectedTab) {
                                ManaTab.QUOTAS -> QuotasTab(
                                    state = state,
                                    onFilter = controller::setProviderFilter,
                                    onMoveToTop = controller::moveQuotaToTop,
                                    onMoveQuota = controller::moveQuota,
                                    onResetOrder = controller::resetQuotaOrder,
                                )
                                ManaTab.CREDITS -> CreditsTab(state = state)
                                ManaTab.RADAR -> RadarTab(state = state)
                                ManaTab.SETTINGS -> SettingsTab(
                                    state = state,
                                    onEditDraft = controller::editDraft,
                                    onSaveDraft = controller::saveDraft,
                                    onPreference = controller::updatePreferences,
                                    onScanPairing = onScanPairing,
                                    onPastePairing = controller::pastePairing,
                                    onTestConn = controller::testConnection,
                                    onUpdateRemote = { change -> controller.updateRemoteSettings(state.config.pairingRevision, change) },
                                    onReloadRemote = controller::loadRemoteSettings,
                                    onTestPush = controller::triggerTestPush,
                                    onRefreshFcm = { controller.syncFcmToken(force = true) },
                                    onRequestNotifPerm = onRequestNotificationPermission,
                                )
                            }
                        }
                    }
                }
            }

            // Floating + button sits cleanly above the Liquid Glass bottom pill
            if (!state.showNotificationCenter && state.selectedTab == ManaTab.QUOTAS && !imeVisible) {
                FloatingActionButton(
                    onClick = { showCalibrateDialog = true },
                    containerColor = p.manaCyan,
                    contentColor = Color(0xFF04131A),
                    shape = RoundedCornerShape(18.dp),
                    modifier = Modifier
                        .align(Alignment.BottomEnd)
                        .navigationBarsPadding()
                        .padding(end = 18.dp, bottom = 92.dp),
                ) {
                    Icon(Icons.Rounded.Add, contentDescription = "校准 Gemini 蓝条")
                }
            }

            // Layer 3: Floating Apple Liquid Glass bottom bar refracting live scrolling content underneath
            if (!state.showNotificationCenter && !imeVisible) {
                Box(
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .navigationBarsPadding()
                        .padding(bottom = 14.dp, start = 16.dp, end = 16.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    ManaLiquidBottomBar(
                        backdrop = navBackdrop,
                        selected = state.selectedTab.ordinal,
                        onSelect = { idx ->
                            ManaTab.entries.getOrNull(idx)?.let(controller::selectTab)
                        },
                        labels = ManaTab.entries.map { it.titleZh },
                        glassEnabled = glassActive,
                        dark = p.isDark,
                        accent = p.manaCyan,
                        surface = p.cardElevated,
                        onSurface = p.textSecondary,
                    )
                }
            }
        }
    }

    if (showCalibrateDialog) {
        ManualCalibrationDialog(
            nowEpoch = state.nowEpochSeconds,
            onDismiss = { showCalibrateDialog = false },
            onSubmit = { req ->
                showCalibrateDialog = false
                controller.submitManualCalibration(req)
            },
        )
    }
    state.pairingDialog?.let { PairingPrompt(it, controller, state.nowEpochSeconds) }
}

@Composable
private fun PairingPrompt(dialog: PairingDialog, controller: ManaController, nowEpochSeconds: Long) {
    val p = LocalManaPalette.current
    var link by remember(dialog) { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = controller::dismissPairing,
        containerColor = p.cardElevated,
        title = {
            Text(
                when (dialog) {
                    PairingDialog.Paste -> "粘贴配对链接"
                    PairingDialog.ConfirmLan -> "重新信任当前局域网？"
                    is PairingDialog.Review -> "确认配对"
                    is PairingDialog.Message -> "电脑配对"
                },
                color = p.textPrimary,
            )
        },
        text = {
            when (dialog) {
                PairingDialog.Paste -> OutlinedTextField(
                    value = link,
                    onValueChange = { link = it },
                    label = { Text("配对链接") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    modifier = Modifier.fillMaxWidth(),
                )
                is PairingDialog.Review -> {
                    val pairing = dialog.pairing
                    Column(
                        modifier = Modifier.verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text("电脑名称：${pairing.name.ifBlank { "未命名" }}")
                        Text("局域网地址：${pairing.lan}")
                        Text("远程地址：${pairing.remote.ifBlank { "未设置" }}")
                        if (pairing.isOneTimeCode) {
                            Text("一次性配对码（扫码后向电脑兑换访问令牌，单次有效）")
                            if (!dialog.exchanging) {
                                Text(
                                    when {
                                        pairing.expiresAt == 0L -> "请尽快兑换，有效期以电脑端为准。"
                                        dialog.isExpired(nowEpochSeconds) -> "配对码已过期，请在电脑端刷新二维码后重试。"
                                        pairing.expiresAt <= nowEpochSeconds -> "配对码可能已过期，以电脑端校验为准。"
                                        else -> "距配对码过期还有 ${TimeFormatters.formatCountdown(pairing.expiresAt, nowEpochSeconds)}"
                                    },
                                    color = p.warnAmber,
                                )
                            }
                            Text("兑换成功后才会替换当前地址和令牌，并立即同步。请仅配对你信任的电脑。", color = p.warnAmber)
                        } else {
                            val prefix = if (pairing.token.length > 4) pairing.token.take(4) else ""
                            Text("伴侣令牌：$prefix••••")
                            Text("确认后将替换当前地址和令牌，并立即同步。请仅配对你信任的电脑。", color = p.warnAmber)
                        }
                        if (pairing.lan.isCleartextLan()) {
                            if (pairing.isOneTimeCode) {
                                Text("本次兑换将通过局域网 HTTP 明文发送配对码并接收令牌。", color = p.warnAmber)
                            }
                            Text(
                                if (pairing.remote.isBlank()) "确认即信任当前 Wi-Fi 或以太网。HTTP 将明文发送令牌，切换网络或进程重启后需重新确认。"
                                else "配对后默认只走 HTTPS 中继，可在设置中单独授权当前局域网。",
                                color = p.warnAmber,
                            )
                        }
                    }
                }
                PairingDialog.ConfirmLan -> Text(
                    "上次授权已失效。确认后，手机可在当前 Wi-Fi 或以太网上通过 HTTP 明文发送令牌。若只想用 HTTPS，请取消并关闭局域网 HTTP 开关。",
                    color = p.warnAmber,
                )
                is PairingDialog.Message -> Text(dialog.text)
            }
        },
        confirmButton = {
            when (dialog) {
                PairingDialog.Paste -> Button(
                    enabled = link.isNotBlank(),
                    onClick = { controller.reviewPairing(link) },
                ) { Text("下一步") }
                is PairingDialog.Review -> Button(
                    enabled = !dialog.exchanging && !dialog.isExpired(nowEpochSeconds),
                    onClick = { controller.confirmPairing(dialog) },
                ) {
                    Text(if (dialog.exchanging) "正在兑换…" else "确认配对")
                }
                PairingDialog.ConfirmLan -> Button(onClick = controller::confirmLan) { Text("信任并保存") }
                is PairingDialog.Message -> TextButton(onClick = controller::dismissPairing) { Text("知道了") }
            }
        },
        dismissButton = {
            if (dialog !is PairingDialog.Message && !(dialog is PairingDialog.Review && dialog.exchanging)) {
                TextButton(onClick = controller::dismissPairing) { Text("取消") }
            }
        },
    )
}

@Composable
private fun ManaTopBar(
    state: ManaUiState,
    onRefresh: () -> Unit,
    onOpenNotifications: () -> Unit,
) {
    val p = LocalManaPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .padding(horizontal = 18.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Image(
            painter = painterResource(id = R.drawable.brand_app_icon),
            contentDescription = "Mana Moe",
            modifier = Modifier
                .size(40.dp)
                .clip(RoundedCornerShape(12.dp)),
        )
        Spacer(Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = "Mana Moe",
                    color = p.textPrimary,
                    fontSize = 19.sp,
                    fontWeight = FontWeight.Bold,
                )
                Spacer(Modifier.width(8.dp))
                val badgeColor = when {
                    state.snapshot.isDemo -> p.geminiGold
                    state.errorMessage != null || state.snapshot.isOffline -> p.warnAmber
                    else -> p.codexGreen
                }
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .background(badgeColor.copy(alpha = 0.16f))
                        .padding(horizontal = 8.dp, vertical = 2.dp)
                ) {
                    Text(
                        text = state.syncSourceLabel,
                        color = badgeColor,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }
            val subText = buildString {
                if (state.snapshot.isDemo) {
                    append("示例预览 · 前往「设置」绑定 PC 伴侣")
                } else {
                    append("更新 ")
                    append(TimeFormatters.formatRelativeAge(state.lastSyncAt, state.nowEpochSeconds))
                    state.calibrationStatus?.let { append(" · $it") }
                    if (state.fcmRegistration?.ready == true) {
                        append(" · FCM 就绪")
                    } else {
                        append(" · ntfy ")
                        append(state.snapshot.daemon.ntfyMode.labelZh)
                    }
                }
            }
            Text(
                text = subText,
                color = p.textSecondary,
                fontSize = 12.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        IconButton(onClick = onOpenNotifications) {
            Box(contentAlignment = Alignment.Center) {
                val unread = state.unreadEventCount
                Icon(
                    imageVector = if (unread > 0) Icons.Rounded.NotificationsActive else Icons.Rounded.Notifications,
                    contentDescription = "推送记录",
                    tint = if (unread > 0) p.geminiGold else p.textSecondary,
                )
                if (unread > 0) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .clip(CircleShape)
                            .background(p.critRed)
                            .padding(horizontal = 4.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = if (unread > 9) "9+" else "$unread",
                            color = Color.White,
                            fontSize = 9.sp,
                            fontWeight = FontWeight.Bold,
                            lineHeight = 11.sp,
                        )
                    }
                }
            }
        }
        IconButton(onClick = onRefresh) {
            if (state.isRefreshing) {
                CircularProgressIndicator(
                    modifier = Modifier.size(20.dp),
                    strokeWidth = 2.dp,
                    color = p.manaCyan,
                )
            } else {
                Icon(Icons.Rounded.Refresh, contentDescription = "立即刷新", tint = p.manaCyan)
            }
        }
    }
}

@Composable
private fun StatusBannerCard(text: String, isError: Boolean, onDismiss: (() -> Unit)?) {
    val p = LocalManaPalette.current
    val accent = if (isError) p.critRed else p.manaCyan
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(accent.copy(alpha = 0.14f))
            .padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = text,
            color = p.textPrimary,
            fontSize = 12.sp,
            modifier = Modifier.weight(1f),
        )
        if (onDismiss != null) {
            TextButton(onClick = onDismiss, contentPadding = PaddingValues(horizontal = 6.dp)) {
                Text("知道了", color = accent, fontSize = 12.sp)
            }
        }
    }
}

@Composable
private fun QuotasTab(
    state: ManaUiState,
    onFilter: (String) -> Unit,
    onMoveToTop: (String, List<String>) -> Unit,
    onMoveQuota: (String, String, List<String>) -> Unit,
    onResetOrder: () -> Unit,
) {
    val p = LocalManaPalette.current
    val haptics = LocalHapticFeedback.current
    val listState = rememberLazyListState()

    val orderMap = remember(state.quotaOrder) {
        state.quotaOrder.withIndex().associate { it.value to it.index }
    }
    val filtered = state.snapshot.quotas.filter { q ->
        when (state.providerFilter) {
            "codex" -> q.provider.equals("codex", ignoreCase = true)
            "antigravity" -> q.provider.equals("antigravity", ignoreCase = true)
            else -> true
        }
    }.sortedWith(
        compareBy<QuotaWindow> { orderMap[it.id] ?: Int.MAX_VALUE }
            .thenBy { it.provider }
            .thenBy { it.durationMinutes }
            .thenBy { it.id }
    )

    val latestFiltered by rememberUpdatedState(filtered)
    val latestOnMove by rememberUpdatedState(onMoveQuota)
    var draggingId by remember { mutableStateOf<String?>(null) }
    var dragOffsetY by remember { mutableFloatStateOf(0f) }

    LazyColumn(
        state = listState,
        modifier = Modifier
            .fillMaxSize()
            .pointerInput(Unit) {
                var lastSwapMs = 0L
                detectDragGesturesAfterLongPress(
                    onDragStart = { offset ->
                        val adjustedY = offset.y.toInt() - listState.layoutInfo.beforeContentPadding
                        val hit = listState.layoutInfo.visibleItemsInfo.firstOrNull { item ->
                            val key = item.key as? String ?: return@firstOrNull false
                            latestFiltered.any { it.id == key } &&
                                adjustedY in item.offset..(item.offset + item.size)
                        }
                        if (hit != null) {
                            draggingId = hit.key as String
                            dragOffsetY = 0f
                            lastSwapMs = 0L
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        }
                    },
                    onDrag = { change, dragAmount ->
                        val activeId = draggingId ?: return@detectDragGesturesAfterLongPress
                        change.consume()
                        dragOffsetY += dragAmount.y
                        val nowMs = System.currentTimeMillis()
                        if (nowMs - lastSwapMs < 90L) return@detectDragGesturesAfterLongPress
                        val visibleQuotas = listState.layoutInfo.visibleItemsInfo.filter { item ->
                            val key = item.key as? String ?: return@filter false
                            latestFiltered.any { it.id == key }
                        }
                        val draggedInfo = visibleQuotas.firstOrNull { it.key == activeId }
                            ?: return@detectDragGesturesAfterLongPress
                        val draggedCenter = draggedInfo.offset + dragOffsetY + draggedInfo.size / 2f
                        val targetInfo = visibleQuotas.firstOrNull { item ->
                            item.key != activeId &&
                                draggedCenter in item.offset.toFloat()..(item.offset + item.size).toFloat()
                        }
                        if (targetInfo != null) {
                            val targetId = targetInfo.key as String
                            val delta = (targetInfo.offset - draggedInfo.offset).toFloat()
                            latestOnMove(activeId, targetId, latestFiltered.map { it.id })
                            dragOffsetY -= delta
                            lastSwapMs = nowMs
                            haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        }
                    },
                    onDragEnd = {
                        draggingId = null
                        dragOffsetY = 0f
                    },
                    onDragCancel = {
                        draggingId = null
                        dragOffsetY = 0f
                    },
                )
            },
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 6.dp, bottom = 168.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item(key = 0) {
            SummaryHeroCard(state = state)
        }
        item(key = 1) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf("all" to "全部蓝条", "codex" to "Codex", "antigravity" to "Gemini / AGY").forEach { (key, label) ->
                        FilterChip(
                            selected = state.providerFilter == key,
                            onClick = { onFilter(key) },
                            label = { Text(label, fontSize = 12.sp) },
                        )
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "长按卡片拖动排序 · 右侧箭头可一键移到最上",
                        color = p.textSecondary.copy(alpha = 0.78f),
                        fontSize = 11.sp,
                    )
                    if (state.quotaOrder.isNotEmpty()) {
                        Text(
                            text = "恢复默认",
                            color = p.manaCyan,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier
                                .clip(RoundedCornerShape(6.dp))
                                .clickable(onClick = onResetOrder)
                                .padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                }
            }
        }
        if (filtered.isEmpty()) {
            item(key = 2) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .manaGlassCard()
                        .padding(24.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "当前筛选下暂无蓝条数据，可点右下角 + 手动校准 Gemini 额度",
                        color = p.textSecondary,
                        fontSize = 13.sp,
                    )
                }
            }
        } else {
            val visibleIds = filtered.map { it.id }
            items(filtered, key = { it.id }) { quota ->
                val isFirst = visibleIds.firstOrNull() == quota.id
                val isDragging = draggingId == quota.id
                QuotaCard(
                    modifier = Modifier
                        .then(if (isDragging) Modifier else Modifier.animateItem())
                        .zIndex(if (isDragging) 10f else 0f)
                        .graphicsLayer {
                            translationY = if (isDragging) dragOffsetY else 0f
                            scaleX = if (isDragging) 1.03f else 1f
                            scaleY = if (isDragging) 1.03f else 1f
                            alpha = if (isDragging) 0.94f else 1f
                        },
                    quota = quota,
                    nowEpoch = state.nowEpochSeconds,
                    isFirst = isFirst,
                    isDragging = isDragging,
                    onMoveToTop = {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        onMoveToTop(quota.id, visibleIds)
                    },
                )
            }
        }
    }
}

internal fun lowestDisplayQuota(quotas: List<QuotaWindow>): QuotaWindow? =
    quotas.filterNot { it.stale }.minByOrNull { it.remainingPercent } ?: quotas.minByOrNull { it.remainingPercent }

@Composable
private fun SummaryHeroCard(state: ManaUiState) {
    val p = LocalManaPalette.current
    val quotas = state.snapshot.quotas
    val minQuota = lowestDisplayQuota(quotas)
    val codexBal = state.snapshot.credits.codexCredits
    val creditCount = state.snapshot.credits.codexResetCredits.availableCount
    val agCredits = state.snapshot.credits.antigravityAiCredits.remainingAmount

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .manaGlassCard(radiusDp = 24, elevated = true)
            .padding(16.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column {
                Text("当前最低蓝条", color = p.textSecondary, fontSize = 12.sp)
                Text(
                    text = minQuota?.let { "${it.remainingPercent.roundToInt()}%" } ?: "--%",
                    color = when (minQuota?.severity) {
                        QuotaSeverity.CRITICAL -> p.critRed
                        QuotaSeverity.WARNING -> p.warnAmber
                        else -> p.manaCyan
                    },
                    fontSize = 34.sp,
                    fontWeight = FontWeight.ExtraBold,
                )
                Text(
                    text = minQuota?.label ?: "等待采集",
                    color = p.textPrimary,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                )
            }
            Column(horizontalAlignment = Alignment.End) {
                MetricPill(
                    "Codex 点数",
                    codexBal.formatShortZh(),
                    p.codexGreen,
                )
                Spacer(Modifier.height(6.dp))
                MetricPill("重置券", "$creditCount 张", p.geminiGold)
                Spacer(Modifier.height(6.dp))
                if (agCredits != null) {
                    MetricPill(
                        "AI Credits",
                        "${agCredits.roundToInt()}",
                        p.manaCyan,
                    )
                } else {
                    MetricPill(
                        "活跃池",
                        "${quotas.size} 个",
                        p.manaCyan,
                    )
                }
            }
        }
    }
}

@Composable
private fun MetricPill(label: String, value: String, accent: Color) {
    val p = LocalManaPalette.current
    Row(
        modifier = Modifier
            .clip(RoundedCornerShape(12.dp))
            .background(accent.copy(alpha = 0.14f))
            .padding(horizontal = 10.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, color = p.textSecondary, fontSize = 11.sp)
        Spacer(Modifier.width(6.dp))
        Text(value, color = accent, fontSize = 12.sp, fontWeight = FontWeight.Bold)
    }
}

@Composable
private fun QuotaCard(
    quota: QuotaWindow,
    nowEpoch: Long,
    isFirst: Boolean,
    isDragging: Boolean = false,
    onMoveToTop: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val p = LocalManaPalette.current
    val accent = when (quota.severity) {
        QuotaSeverity.CRITICAL -> p.critRed
        QuotaSeverity.WARNING -> p.warnAmber
        QuotaSeverity.HEALTHY -> if (quota.provider == "codex") p.codexGreen else p.manaCyan
    }
    val progress = (quota.remainingPercent / 100.0).toFloat().coerceIn(0f, 1f)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .manaGlassCard(radiusDp = 24, elevated = isFirst || isDragging)
            .padding(16.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = Icons.Rounded.DragIndicator,
                contentDescription = "长按拖动排序",
                tint = if (isDragging) p.manaCyan else p.textSecondary.copy(alpha = 0.45f),
                modifier = Modifier.size(18.dp),
            )
            Spacer(Modifier.width(4.dp))
            Box(
                modifier = Modifier
                    .size(10.dp)
                    .clip(CircleShape)
                    .background(accent)
            )
            Spacer(Modifier.width(8.dp))
            Column(modifier = Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = quota.label,
                        color = p.textPrimary,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (isFirst) {
                        Spacer(Modifier.width(6.dp))
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(8.dp))
                                .background(p.geminiGold.copy(alpha = 0.20f))
                                .padding(horizontal = 6.dp, vertical = 1.dp)
                        ) {
                            Text("首位", color = p.geminiGold, fontSize = 10.sp, fontWeight = FontWeight.Bold)
                        }
                    }
                }
                Text(
                    text = "${quota.group} · ${quota.sourceDisplayZh()}" + if (quota.stale) " · 偏旧" else "",
                    color = p.textSecondary,
                    fontSize = 11.sp,
                )
            }
            Text(
                text = "${quota.remainingPercent.roundToInt()}%",
                color = accent,
                fontSize = 22.sp,
                fontWeight = FontWeight.ExtraBold,
            )
            if (!isFirst) {
                IconButton(onClick = onMoveToTop, modifier = Modifier.size(34.dp)) {
                    Icon(
                        imageVector = Icons.Rounded.VerticalAlignTop,
                        contentDescription = "移到最上",
                        tint = p.textSecondary.copy(alpha = 0.78f),
                        modifier = Modifier.size(19.dp),
                    )
                }
            }
        }

        Spacer(Modifier.height(10.dp))
        LinearProgressIndicator(
            progress = { progress },
            modifier = Modifier
                .fillMaxWidth()
                .height(8.dp)
                .clip(RoundedCornerShape(999.dp)),
            color = accent,
            trackColor = p.chipBg,
            strokeCap = StrokeCap.Round,
        )
        Spacer(Modifier.height(10.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "倒计时 ${TimeFormatters.formatCountdown(quota.resetsAt, nowEpoch)}",
                color = p.textPrimary,
                fontSize = 12.sp,
                fontWeight = FontWeight.Medium,
            )
            Text(
                text = "重置 ${TimeFormatters.formatAbsoluteTime(quota.resetsAt)}",
                color = p.textSecondary,
                fontSize = 11.sp,
            )
        }
    }
}

@Composable
private fun CreditsTab(state: ManaUiState) {
    val p = LocalManaPalette.current
    val codexBal = state.snapshot.credits.codexCredits
    val codexCredits = state.snapshot.credits.codexResetCredits
    val agCredits = state.snapshot.credits.antigravityAiCredits

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 120.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .manaGlassCard(radiusDp = 24, elevated = true)
                    .padding(18.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(Icons.Rounded.Bolt, contentDescription = null, tint = p.codexGreen)
                        Spacer(Modifier.width(8.dp))
                        Text("Codex 点数余额", color = p.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Bold)
                    }
                    if (!codexBal.planType.isNullOrBlank()) {
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(999.dp))
                                .background(p.codexGreen.copy(alpha = 0.16f))
                                .padding(horizontal = 9.dp, vertical = 2.dp)
                        ) {
                            Text(
                                text = codexBal.planType.uppercase(),
                                color = p.codexGreen,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                            )
                        }
                    }
                }
                Spacer(Modifier.height(12.dp))
                Text(
                    text = codexBal.formatExactZh(),
                    color = p.codexGreen,
                    fontSize = 34.sp,
                    fontWeight = FontWeight.ExtraBold,
                )
                Spacer(Modifier.height(6.dp))
                Text(
                    text = "状态：${
                        when {
                            codexBal.unlimited -> "无限点数"
                            codexBal.hasCredits -> "可用"
                            codexBal.status == "ok" -> "暂无余额"
                            else -> "等待同步"
                        }
                    }  ·  更新 ${TimeFormatters.formatRelativeAge(codexBal.observedAt, state.nowEpochSeconds)}",
                    color = p.textSecondary,
                    fontSize = 12.sp,
                )
            }
        }

        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .manaGlassCard(radiusDp = 24, elevated = true)
                    .padding(18.dp)
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Rounded.ConfirmationNumber, contentDescription = null, tint = p.geminiGold)
                    Spacer(Modifier.width(8.dp))
                    Text("Codex 重置券（回蓝药）", color = p.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Bold)
                }
                Spacer(Modifier.height(12.dp))
                Row(verticalAlignment = Alignment.Bottom) {
                    Text(
                        text = "${codexCredits.availableCount}",
                        color = p.geminiGold,
                        fontSize = 38.sp,
                        fontWeight = FontWeight.ExtraBold,
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(
                        text = "张可用  ·  状态 ${codexCredits.status}",
                        color = p.textSecondary,
                        fontSize = 13.sp,
                        modifier = Modifier.padding(bottom = 6.dp),
                    )
                }
                Text(
                    text = "到期提醒档位：72 小时 / 24 小时 / 6 小时 / 1 小时（发现新券自动推送）",
                    color = p.textSecondary,
                    fontSize = 12.sp,
                )
            }
        }

        if (codexCredits.items.isEmpty()) {
            item {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .manaGlassCard()
                        .padding(18.dp),
                ) {
                    Text(
                        text = "当前账号暂无待使用的 Codex 重置券明细；一旦发卡到账将自动触发提醒并在此显示逐张倒计时。",
                        color = p.textSecondary,
                        fontSize = 13.sp,
                    )
                }
            }
        } else {
            items(codexCredits.items, key = { it.id }) { item ->
                val urgency = TimeFormatters.creditUrgencyBadge(item.expiresAt, state.nowEpochSeconds)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .manaGlassCard()
                        .padding(16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(item.label, color = p.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                        Spacer(Modifier.height(4.dp))
                        Text(
                            text = "剩余 ${TimeFormatters.formatCountdown(item.expiresAt, state.nowEpochSeconds)}",
                            color = p.manaCyan,
                            fontSize = 13.sp,
                            fontWeight = FontWeight.Medium,
                        )
                        Text(
                            text = "到期 ${TimeFormatters.formatAbsoluteTime(item.expiresAt)}",
                            color = p.textSecondary,
                            fontSize = 11.sp,
                        )
                    }
                    if (urgency != null) {
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(10.dp))
                                .background(p.geminiGold.copy(alpha = 0.18f))
                                .padding(horizontal = 10.dp, vertical = 4.dp)
                        ) {
                            Text(urgency, color = p.geminiGold, fontSize = 11.sp, fontWeight = FontWeight.Bold)
                        }
                    }
                }
            }
        }

        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .manaGlassCard(radiusDp = 24, elevated = true)
                    .padding(18.dp)
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Rounded.AutoAwesome, contentDescription = null, tint = p.manaCyan)
                    Spacer(Modifier.width(8.dp))
                    Text("Antigravity / Gemini AI Credits", color = p.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Bold)
                }
                Spacer(Modifier.height(12.dp))
                Text(
                    text = agCredits.remainingAmount?.let { "${it.roundToInt()} Credits" } ?: "待同步",
                    color = p.manaCyan,
                    fontSize = 30.sp,
                    fontWeight = FontWeight.ExtraBold,
                )
                Spacer(Modifier.height(6.dp))
                Text(
                    text = "订阅方案：${agCredits.planTier ?: "未上报"}   ·   超额自动扣点：${
                        when (agCredits.useG1Credits) {
                            true -> "已开启"
                            false -> "已关闭（耗尽即停）"
                            null -> "未知"
                        }
                    }",
                    color = p.textSecondary,
                    fontSize = 12.sp,
                )
                Text(
                    text = "最近更新：${TimeFormatters.formatRelativeAge(agCredits.observedAt, state.nowEpochSeconds)}",
                    color = p.textSecondary,
                    fontSize = 11.sp,
                )
            }
        }
    }
}

internal class RadarFeed(radar: RadarSnapshot, private val provider: String, onlyHigh: Boolean) {
    private fun matches(value: String) = provider == "all" || value == provider || value == "both"

    private val allIncidents = radar.incidents.filter { matches(it.provider) }
        .sortedWith(compareByDescending<RadarIncidentItem> { it.active }.thenByDescending { it.startedAtEpoch })
    private val incidentIds = allIncidents.mapNotNull { it.id.ifBlank { null } }.toSet()
    private val active = allIncidents.filter { it.active && it.verification == "official" }
    val incidents = if (onlyHigh) active else allIncidents
    val recentIncidents = incidents.take(incidents.count { it.active } + 3)
    // Tracks summarize the ledger, including previews. Only count and display individual alerts in high mode.
    val tracks = if (onlyHigh) emptyList() else radar.tracks.filter { matches(it.provider) }
    val ledger = radar.resetLedger.filter { matches(it.provider) && (!onlyHigh || it.isHighImportance) }
    private val news = radar.news.filter { matches(it.provider) && it.id !in incidentIds }
    val highNews = news.filter { it.isHighImportance }
    val highCount = active.size + ledger.count { it.isHighImportance } + highNews.size
    val normalNews = if (onlyHigh) emptyList() else news.filterNot { it.isHighImportance }
    val speed = if (onlyHigh) emptyList() else radar.speed.filter { matches(it.provider) }
        .groupBy { it.source.ifBlank { it.sourceName } to it.window }.values.flatMap { it.take(6) }
    val ratings = if (onlyHigh) emptyList() else radar.ratings.filter { matches(it.provider) }
        .groupBy { it.source.ifBlank { it.sourceName } }.values.flatMap { it.take(6) }
    val isEmpty = incidents.isEmpty() && tracks.isEmpty() && ledger.isEmpty() && highNews.isEmpty() &&
        normalNews.isEmpty() && speed.isEmpty() && ratings.isEmpty()
}

@Composable
private fun RadarTab(state: ManaUiState) {
    val p = LocalManaPalette.current
    val radar = state.snapshot.radar
    if (radar.status == "disabled") {
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)
                .manaGlassCard().padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text("重置雷达未开启", color = p.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Bold)
            Text(
                "在电脑端的「通知规则 → 重置雷达」开启后，这里会同步 Codex 和 Gemini 的重置动态与官方服务状态。",
                color = p.textSecondary, fontSize = 13.sp,
            )
        }
        return
    }

    var provider by rememberSaveable { mutableStateOf("all") }
    var onlyHigh by rememberSaveable { mutableStateOf(false) }
    var showHistory by rememberSaveable(provider, onlyHigh) { mutableStateOf(false) }
    val feed = remember(radar, provider, onlyHigh) { RadarFeed(radar, provider, onlyHigh) }
    val names = remember(radar.sources) { radar.sources.associate { it.name to it.displayName } }
    val cached = state.snapshot.isOffline && state.syncSourceLabel != RADAR_ONLY_SOURCE

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 124.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        item {
            Column {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf("all", "codex", "antigravity").forEach { key ->
                        RadarFilter(if (key == "all") "全部" else radarProviderLabel(key), provider == key) { provider = key }
                    }
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    RadarFilter("全部情报", !onlyHigh) { onlyHigh = false }
                    RadarFilter("仅看重要 (${feed.highCount})", onlyHigh) { onlyHigh = true }
                }
            }
        }
        item { RadarHealthCard(radar, state.nowEpochSeconds, cached) }

        if (feed.incidents.isNotEmpty()) {
            item { RadarSection("官方服务事故") }
            items(if (showHistory) feed.incidents else feed.recentIncidents) { incident -> RadarIncidentCard(incident, names) }
            val older = feed.incidents.size - feed.recentIncidents.size
            if (older > 0) item {
                TextButton(onClick = { showHistory = !showHistory }) {
                    Text(if (showHistory) "收起历史事故" else "另有 $older 条历史事故 · 展开", color = p.textPrimary)
                }
            }
        }
        if (feed.tracks.isNotEmpty()) {
            item { RadarSection("实时重置动态") }
            items(feed.tracks) { track -> RadarTrackCard(track, names) }
        }
        if (feed.ledger.isNotEmpty()) {
            item { RadarSection("重置台账") }
            items(if (onlyHigh) feed.ledger else feed.ledger.take(10)) { entry ->
                RadarEntryCard(
                    provider = entry.provider, title = entry.title, detail = entry.detail,
                    time = entry.publishedAt.ifBlank { entry.date },
                    url = entry.url.takeIf(::isSafeHttpsUrl) ?: entry.evidenceUrls.firstOrNull().orEmpty(),
                    sources = reportingSources(names, entry.reportedBy, entry.source, entry.sourceName),
                    elevated = entry.isHighImportance,
                ) {
                    RadarKindBadge(entry.kind, entry.phase)
                    VerificationBadge(entry.verification, entry.independentEvidenceCount, entry.primaryVerified)
                }
            }
        }
        if (feed.highNews.isNotEmpty()) {
            item { RadarSection("重要情报") }
            items(if (onlyHigh) feed.highNews else feed.highNews.take(10)) { news -> RadarNewsCard(news, names) }
        }
        if (feed.speed.isNotEmpty() || feed.ratings.isNotEmpty()) {
            item { RadarMetricsCard(feed, names) }
        }
        if (feed.normalNews.isNotEmpty()) {
            item { RadarSection("日常资讯 · 静默收录 (${feed.normalNews.size})") }
            items(feed.normalNews.take(20)) { news -> RadarNewsCard(news, names) }
        }
        if (feed.isEmpty) {
            item {
                Text(
                    when {
                        radar.status == "unavailable" -> "等待电脑端首次采集雷达数据"
                        onlyHigh -> "当前筛选下暂无重要情报"
                        else -> "当前筛选下暂无雷达情报"
                    },
                    modifier = Modifier.fillMaxWidth().manaGlassCard().padding(18.dp),
                    color = p.textSecondary, fontSize = 13.sp,
                )
            }
        }
    }
}

@Composable
private fun RadarFilter(label: String, selected: Boolean, onClick: () -> Unit) {
    val p = LocalManaPalette.current
    FilterChip(
        selected = selected,
        onClick = onClick,
        shape = RoundedCornerShape(16.dp),
        colors = FilterChipDefaults.filterChipColors(
            labelColor = p.textSecondary,
            selectedContainerColor = p.manaCyan.copy(alpha = 0.18f),
            selectedLabelColor = p.textPrimary,
        ),
        label = { Text(label, fontSize = 12.sp) },
    )
}

@Composable
private fun RadarSection(title: String) {
    Text(title, color = LocalManaPalette.current.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Bold)
}

@Composable
private fun RadarBadge(text: String, tint: Color) {
    val p = LocalManaPalette.current
    Text(
        text, color = if (p.isDark) tint else lerp(tint, p.textPrimary, 0.42f),
        fontSize = 11.sp, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.background(tint.copy(alpha = 0.14f), RoundedCornerShape(10.dp))
            .padding(horizontal = 8.dp, vertical = 3.dp),
    )
}

private fun radarProviderLabel(provider: String) = when (provider) {
    "codex" -> "Codex"
    "antigravity" -> "Gemini · AGY"
    "both" -> "Codex / Gemini"
    "general" -> "综合"
    else -> provider
}

@Composable
private fun RadarHealthCard(radar: RadarSnapshot, now: Long, cached: Boolean) {
    val p = LocalManaPalette.current
    var expanded by rememberSaveable { mutableStateOf(false) }
    val healthy = radar.sources.count { it.status == "ok" && !it.stale }
    val pending = radar.sources.count { it.status == "unavailable" && !it.stale }
    val warnings = radar.sources.size - healthy - pending
    val statusLabel = when {
        radar.status == "unavailable" -> "等待首次同步"
        cached -> "离线缓存"
        radar.status == "partial_failure" && healthy == 0 -> "来源异常"
        radar.status == "partial_failure" || warnings > 0 -> "部分来源异常"
        radar.status == "ok" -> "同步正常"
        else -> "状态未知"
    }
    Column(
        modifier = Modifier.fillMaxWidth().manaGlassCard(elevated = true).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                "重置雷达 · $statusLabel", color = p.textPrimary, fontSize = 16.sp,
                fontWeight = FontWeight.Bold, modifier = Modifier.weight(1f),
            )
            Text(TimeFormatters.formatRelativeAge(radar.updatedAt, now), color = p.textSecondary, fontSize = 12.sp)
        }
        if (radar.sources.isNotEmpty()) {
            val action = if (expanded) "收起来源" else "展开来源"
            Row(
                modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(p.chipBg)
                    .clickable(onClickLabel = action) { expanded = !expanded }
                    .padding(horizontal = 10.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                val tint = when {
                    warnings > 0 -> p.warnAmber
                    pending > 0 || cached -> p.textSecondary
                    else -> p.codexGreen
                }
                Text("●", color = tint, fontSize = 11.sp)
                Text(
                    buildString {
                        if (cached) append("上次 ")
                        append("$healthy/${radar.sources.size} 来源正常")
                        if (warnings > 0) append(" · $warnings 个异常")
                        if (pending > 0) append(" · $pending 个待采集")
                    },
                    color = p.textPrimary, fontSize = 12.sp, modifier = Modifier.weight(1f),
                )
                Text(action, fontSize = 12.sp, color = p.textSecondary)
            }
            if (expanded) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    radar.sources.forEach { source ->
                        val tier = if (source.tier == "official") "官方" else "社区"
                        val (status, tint) = when {
                            source.stale -> "异常 · 已过期" to p.warnAmber
                            source.status == "ok" -> "OK" to p.codexGreen
                            source.status == "unavailable" -> "待采集" to p.textSecondary
                            else -> "异常" to p.warnAmber
                        }
                        RadarBadge("${source.displayName} · $tier · $status", tint)
                    }
                }
            }
        }
        if (radar.serviceStatus.isNotEmpty()) {
            Text(if (cached) "上次官方服务状态" else "官方服务状态", color = p.textSecondary, fontSize = 12.sp)
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                radar.serviceStatus.forEach { service ->
                    val (label, tint) = when (service.status) {
                        "operational" -> "正常" to p.codexGreen
                        "degraded" -> "部分异常" to p.warnAmber
                        "outage" -> "服务中断" to p.critRed
                        else -> "未知" to p.textSecondary
                    }
                    val count = if (service.activeIncidents > 0) " (${service.activeIncidents})" else ""
                    RadarBadge("${radarProviderLabel(service.provider)} · $label$count", tint)
                }
            }
            if (expanded) {
                radar.serviceStatus.forEach { service ->
                    val label = service.label.ifBlank { radarProviderLabel(service.provider) }
                    val scope = service.scope.takeIf { it.isNotBlank() }?.let { " · $it" }.orEmpty()
                    Text(label + scope, color = p.textSecondary, fontSize = 12.sp)
                }
            }
        }
    }
}

internal fun radarVerificationLabel(verification: String, evidence: Int, primaryVerified: Boolean): String {
    val label = when (verification) {
        "official" -> "官方确认"
        "corroborated" -> if (evidence >= 2) "多源核验 · $evidence 份证据" else "多源核验"
        "curated" -> "站方确认"
        "community" -> "社区消息"
        "conflicted" -> "证据冲突"
        else -> "待核验"
    }
    return if (primaryVerified) "$label · 原帖已验" else label
}

@Composable
private fun VerificationBadge(verification: String, evidence: Int = 0, primaryVerified: Boolean = false) {
    val p = LocalManaPalette.current
    val tint = when (verification) {
        "official" -> p.codexGreen
        "corroborated" -> p.manaCyan
        "curated" -> p.geminiGold
        "community" -> p.textSecondary
        "conflicted" -> p.critRed
        else -> p.warnAmber
    }
    RadarBadge(radarVerificationLabel(verification, evidence, primaryVerified), tint)
}

private fun radarKindLabel(kind: String) = when (kind) {
    "direct_reset", "hard_reset" -> "直接重置"
    "banked_reset", "reset_card", "card" -> "重置卡"
    "scheduled", "preview", "forecast" -> "预告"
    "credit_grant" -> "赠金"
    "quota_policy" -> "规则变更"
    "incident" -> "服务事故"
    "release" -> "版本发布"
    "news" -> "资讯"
    else -> "重置台账"
}

internal fun radarPhaseLabel(phase: String) = when (phase) {
    "completed" -> "已完成"
    "confirmed" -> "已确认"
    "observed" -> "已观测"
    "in_progress" -> "进行中"
    "announced" -> "已公告"
    "scheduled", "preview" -> "预告"
    "retracted" -> "已撤回"
    "resolved" -> "已恢复"
    else -> null
}

@Composable
private fun RadarKindBadge(kind: String, phase: String) {
    val p = LocalManaPalette.current
    val label = radarKindLabel(kind)
    RadarBadge(label, if (kind == "news" || kind == "release") p.manaCyan else p.geminiGold)
    val state = radarPhaseLabel(phase)
    if (state != null && label != state && !(phase == "announced" && (kind == "news" || kind == "release"))) {
        RadarBadge(state, when (phase) {
            "retracted" -> p.critRed
            "scheduled", "preview" -> p.warnAmber
            else -> p.manaCyan
        })
    }
}

internal fun reportingSources(
    names: Map<String, String>,
    reportedBy: List<String>,
    source: String = "",
    sourceName: String = "",
): String {
    if (reportedBy.isEmpty()) return sourceName.ifBlank { names[source] ?: source }
    return reportedBy.map { id ->
        if (id == source && sourceName.isNotBlank()) sourceName else names[id] ?: id
    }.distinct().joinToString(" · ")
}

@Composable
private fun RadarEntryCard(
    provider: String,
    title: String,
    detail: String,
    time: String,
    url: String,
    sources: String,
    elevated: Boolean,
    tint: Color = Color.Transparent,
    linkLabel: String = "查看原文",
    badges: @Composable () -> Unit,
) {
    val p = LocalManaPalette.current
    val context = LocalContext.current
    val link = remember(url) {
        url.takeIf(::isSafeHttpsUrl)?.let { Uri.parse(it).normalizeScheme() }
            ?.takeIf { it.scheme == "https" && !it.host.isNullOrBlank() && it.userInfo == null }
    }
    val openLink = if (link == null) Modifier else Modifier.clickable(onClickLabel = linkLabel) {
        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, link)) }
    }
    Column(
        modifier = Modifier.fillMaxWidth().manaGlassCard(radiusDp = 18, elevated = elevated)
            .clip(RoundedCornerShape(18.dp)).background(tint).then(openLink).padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            RadarBadge(radarProviderLabel(provider), when (provider) {
                "codex" -> p.codexGreen
                "antigravity" -> p.geminiGold
                else -> p.manaCyan
            })
            badges()
        }
        if (title.isNotBlank()) Text(title, color = p.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        if (detail.isNotBlank()) {
            Text(detail, color = p.textSecondary, fontSize = 13.sp, maxLines = 4, overflow = TextOverflow.Ellipsis)
        }
        if (sources.isNotBlank()) Text("来源：$sources", color = p.textSecondary, fontSize = 12.sp)
        if (time.isNotBlank() || link != null) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(time, color = p.textSecondary, fontSize = 11.sp, modifier = Modifier.weight(1f))
                if (link != null) Text("$linkLabel ↗", color = p.manaCyan, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            }
        }
    }
}

@Composable
private fun RadarIncidentCard(incident: RadarIncidentItem, names: Map<String, String>) {
    val p = LocalManaPalette.current
    val accent = if (incident.active) p.critRed else p.warnAmber
    val impact = when (incident.impact) {
        "critical", "SERVICE_OUTAGE" -> "影响严重"
        "major", "high", "SERVICE_DISRUPTION" -> "较大影响"
        "minor", "low" -> "轻微影响"
        "none" -> "无影响"
        else -> incident.impact.ifBlank { "影响待确认" }
    }
    val status = when {
        incident.active -> "处理中"
        incident.status == "resolved" || incident.resolvedAt != null -> "已恢复"
        else -> "状态未知"
    }
    val time = buildList {
        val start = incident.startedAt.ifBlank { incident.startedAtEpoch?.let(TimeFormatters::formatAbsoluteTime).orEmpty() }
        if (start.isNotBlank()) add("$start 开始")
        if (!incident.resolvedAt.isNullOrBlank()) add("${incident.resolvedAt} 恢复")
        else {
            val update = incident.updatedAt.ifBlank { incident.updatedAtEpoch?.let(TimeFormatters::formatAbsoluteTime).orEmpty() }
            if (update.isNotBlank()) add("$update 更新")
        }
    }.joinToString(" · ")
    RadarEntryCard(
        provider = incident.provider, title = incident.title, detail = incident.summary, time = time,
        url = incident.url, sources = reportingSources(names, incident.reportedBy, incident.source, incident.sourceName),
        elevated = true, tint = accent.copy(alpha = 0.08f), linkLabel = "官方状态",
    ) {
        VerificationBadge(incident.verification)
        RadarBadge(status, accent)
        RadarBadge(impact, accent)
    }
}

@Composable
private fun RadarTrackCard(track: RadarTrackItem, names: Map<String, String>) {
    val p = LocalManaPalette.current
    val state = radarPhaseLabel(track.state) ?: "待更新"
    RadarEntryCard(
        provider = track.provider, title = track.headline, detail = track.detail, time = track.updatedAt,
        url = track.url, sources = reportingSources(names, track.reportedBy), elevated = true,
    ) {
        val kind = radarKindLabel(track.track)
        RadarBadge(if (kind == state) kind else "$kind · $state", p.manaCyan)
        VerificationBadge(track.verification, track.independentEvidenceCount)
    }
}

@Composable
private fun RadarNewsCard(news: RadarNewsItem, names: Map<String, String>) {
    RadarEntryCard(
        provider = news.provider, title = news.title, detail = news.summary, time = news.publishedAt,
        url = news.url.takeIf(::isSafeHttpsUrl) ?: news.evidenceUrls.firstOrNull().orEmpty(),
        sources = reportingSources(names, news.reportedBy, news.source, news.sourceName),
        elevated = news.isHighImportance,
    ) {
        RadarKindBadge(news.kind, news.phase)
        VerificationBadge(news.verification, news.independentEvidenceCount, news.primaryVerified)
    }
}

@Composable
private fun RadarMetricsCard(feed: RadarFeed, names: Map<String, String>) {
    val p = LocalManaPalette.current
    Column(
        modifier = Modifier.fillMaxWidth().manaGlassCard().padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (feed.speed.isNotEmpty()) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Rounded.Speed, contentDescription = null, tint = p.manaCyan, modifier = Modifier.size(18.dp))
                RadarSection("社区测速")
            }
            feed.speed.forEach { speed ->
                val source = speed.sourceName.ifBlank { names[speed.source] ?: speed.source.ifBlank { "Agent Speed" } }
                val metadata = buildList {
                    add(source)
                    add(speed.window)
                    if (speed.samples > 0) add("${speed.samples} 个样本")
                    if (speed.devices > 0) add("${speed.devices} 台设备")
                    if (speed.lowSample) add("样本较少")
                }
                RadarMetricRow(speed.model, "${speed.tokensPerSecond} tok/s", metadata.joinToString(" · "), p.manaCyan)
            }
        }
        if (feed.ratings.isNotEmpty()) {
            if (feed.speed.isNotEmpty()) HorizontalDivider(color = p.chipBg)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Rounded.Star, contentDescription = null, tint = p.geminiGold, modifier = Modifier.size(18.dp))
                RadarSection("模型评分")
            }
            feed.ratings.forEach { rating ->
                val source = rating.sourceName.ifBlank { names[rating.source] ?: rating.source.ifBlank { "社区评分" } }
                val scale = rating.scale.toString().removeSuffix(".0")
                val samples = if (rating.sampleCount > 0) " · ${rating.sampleCount} 个样本" else ""
                RadarMetricRow(rating.model, "${rating.score} / $scale", source + samples, p.geminiGold)
            }
        }
    }
}

@Composable
private fun RadarMetricRow(model: String, value: String, metadata: String, tint: Color) {
    val p = LocalManaPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        FlowRow(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(model, color = p.textPrimary, fontSize = 13.sp, modifier = Modifier.padding(end = 6.dp))
            Text(value, color = if (p.isDark) tint else p.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Bold)
        }
        Text(metadata, color = p.textSecondary, fontSize = 12.sp)
    }
}

@Composable
private fun NotificationCenterScreen(
    state: ManaUiState,
    onBack: () -> Unit,
    onMarkAllRead: () -> Unit,
) {
    val p = LocalManaPalette.current
    var filter by remember { mutableStateOf("all") } // all | quota | radar | high

    val filteredEvents = state.allEvents.filter { ev ->
        when (filter) {
            "quota" -> ev.provider == "codex" || ev.provider == "antigravity"
            "radar" -> ev.provider == "radar"
            "high" -> ev.priority >= 4
            else -> true
        }
    }

    Column(modifier = Modifier.fillMaxSize()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .statusBarsPadding()
                .padding(horizontal = 10.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = onBack) {
                Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "返回", tint = p.textPrimary)
            }
            Column(modifier = Modifier.weight(1f)) {
                Text("推送记录", color = p.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.Bold)
                Text(
                    text = "共 ${state.allEvents.size} 条 · 未读 ${state.unreadEventCount} 条",
                    color = p.textSecondary,
                    fontSize = 11.sp,
                )
            }
            if (state.unreadEventCount > 0) {
                TextButton(onClick = onMarkAllRead) {
                    Icon(Icons.Rounded.DoneAll, contentDescription = null, tint = p.manaCyan, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(4.dp))
                    Text("全部已读", color = p.manaCyan, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            listOf(
                "all" to "全部",
                "quota" to "蓝条额度",
                "radar" to "重要雷达",
                "high" to "高优",
            ).forEach { (key, label) ->
                FilterChip(
                    selected = filter == key,
                    onClick = { filter = key },
                    label = { Text(label, fontSize = 12.sp) },
                )
            }
        }

        LazyColumn(
            modifier = Modifier
                .fillMaxSize()
                .navigationBarsPadding(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (filteredEvents.isEmpty()) {
                item {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .manaGlassCard()
                            .padding(24.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text("当前筛选下暂无推送记录", color = p.textSecondary, fontSize = 13.sp)
                    }
                }
            } else {
                items(filteredEvents, key = { it.eventId }) { event ->
                    EventCard(
                        event = event,
                        nowEpoch = state.nowEpochSeconds,
                        isUnread = event.createdAt > state.lastReadEventAt,
                    )
                }
            }
        }
    }
}

@Composable
private fun EventCard(event: ManaEvent, nowEpoch: Long, isUnread: Boolean = false) {
    val p = LocalManaPalette.current
    val accent = when {
        event.priority >= 5 -> p.critRed
        event.priority == 4 -> p.warnAmber
        event.provider == "antigravity" -> p.manaCyan
        else -> p.codexGreen
    }
    val priorityLabel = when {
        event.priority >= 5 -> "紧急"
        event.priority == 4 -> "重要"
        else -> "常规"
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .manaGlassCard(radiusDp = 18, elevated = isUnread || event.priority >= 4)
            .padding(14.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.weight(1f)) {
                Icon(Icons.Rounded.NotificationsActive, contentDescription = null, tint = accent, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text(
                    text = event.title,
                    color = p.textPrimary,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.width(6.dp))
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .background(accent.copy(alpha = 0.18f))
                        .padding(horizontal = 6.dp, vertical = 1.dp)
                ) {
                    Text(priorityLabel, color = accent, fontSize = 10.sp, fontWeight = FontWeight.Bold)
                }
                if (isUnread) {
                    Spacer(Modifier.width(5.dp))
                    Box(
                        modifier = Modifier
                            .size(7.dp)
                            .clip(CircleShape)
                            .background(p.critRed)
                    )
                }
            }
            Spacer(Modifier.width(8.dp))
            Text(
                text = TimeFormatters.formatRelativeAge(event.createdAt, nowEpoch),
                color = p.textSecondary,
                fontSize = 11.sp,
            )
        }
        Spacer(Modifier.height(6.dp))
        Text(event.message, color = p.textSecondary, fontSize = 13.sp)
        Spacer(Modifier.height(4.dp))
        Text(
            text = "${event.provider.uppercase()} · ${if (event.deliveredNtfy) "已走 ntfy" else "伴侣直推"}",
            color = accent.copy(alpha = 0.85f),
            fontSize = 10.sp,
        )
    }
}

@Composable
private fun SettingsTab(
    state: ManaUiState,
    onEditDraft: (ConnectionDraft) -> Unit,
    onSaveDraft: () -> Unit,
    onPreference: ((LocalAppConfig) -> LocalAppConfig) -> Unit,
    onScanPairing: () -> Unit,
    onPastePairing: () -> Unit,
    onTestConn: () -> Unit,
    onUpdateRemote: ((DaemonSettings) -> DaemonSettings) -> Unit,
    onReloadRemote: () -> Unit,
    onTestPush: (String) -> Unit,
    onRefreshFcm: () -> Unit,
    onRequestNotifPerm: () -> Unit,
) {
    val p = LocalManaPalette.current
    val context = LocalContext.current

    val draft = state.draft
    val config = state.config
    val remote = state.remoteSettings

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 120.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        // 1. Companion Server Connection
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .manaGlassCard(radiusDp = 22)
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text("PC 伴侣同步服务", color = p.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = onScanPairing,
                        colors = ButtonDefaults.buttonColors(containerColor = p.manaCyan, contentColor = Color(0xFF04131A)),
                    ) { Text("扫码配对", fontWeight = FontWeight.Bold) }
                    OutlinedButton(onClick = onPastePairing) { Text("粘贴配对链接") }
                }
                OutlinedTextField(
                    value = draft.lanBaseUrl,
                    onValueChange = { onEditDraft(draft.copy(lanBaseUrl = it, allowCleartextLan = false)) },
                    label = { Text("局域网地址（如 http://192.168.x.x:18745）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = draft.primaryBaseUrl,
                    onValueChange = { onEditDraft(draft.copy(primaryBaseUrl = it)) },
                    label = { Text("远程地址（非回环须使用 HTTPS）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = draft.bearerToken,
                    onValueChange = { onEditDraft(draft.copy(bearerToken = it)) },
                    label = { Text("伴侣 Bearer Token") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    modifier = Modifier.fillMaxWidth(),
                )
                if (draft.lanBaseUrl.trim().isCleartextLan()) {
                    RuleToggleRow(
                        title = "信任当前局域网并允许 HTTP",
                        subtitle = "保存时授权本次 Wi-Fi 或以太网，HTTP 会明文发送令牌。优先使用 HTTPS 中继，切换网络或进程重启后请重新保存。",
                        checked = draft.allowCleartextLan,
                        onToggle = { onEditDraft(draft.copy(allowCleartextLan = it)) },
                    )
                }
                if (draft != ConnectionDraft(config)) {
                    Text("连接草稿尚未保存，后台同步仍使用原配置。", color = p.warnAmber, fontSize = 12.sp)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = onSaveDraft,
                        colors = ButtonDefaults.buttonColors(containerColor = p.manaCyan, contentColor = Color(0xFF04131A)),
                    ) {
                        Text("保存配置", fontWeight = FontWeight.Bold)
                    }
                    OutlinedButton(onClick = onTestConn) {
                        Text("连通自检")
                    }
                }
            }
        }

        // 2. Google FCM Background-Free Push
        if (BuildConfig.FCM_CONFIGURED) item {
            val fcmOk = state.fcmRegistration?.ready == true
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .manaGlassCard(radiusDp = 22, elevated = true)
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Google FCM 免后台推送", color = p.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(999.dp))
                            .background((if (fcmOk) p.codexGreen else p.warnAmber).copy(alpha = 0.16f))
                            .padding(horizontal = 8.dp, vertical = 2.dp)
                    ) {
                        Text(
                            text = if (fcmOk) "已就绪" else if (state.fcmRegistration?.enabled == false) "未启用" else "待绑定",
                            color = if (fcmOk) p.codexGreen else p.warnAmber,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.Bold,
                        )
                    }
                }
                Text(
                    text = state.fcmRegistration?.message ?: state.fcmStatusText,
                    color = if (fcmOk) p.manaCyan else p.textSecondary,
                    fontSize = 12.sp,
                )
                Text(
                    text = "需配置自己的 Firebase 项目和云中继，才能通过 FCM 推送通知并刷新小组件。",
                    color = p.textSecondary,
                    fontSize = 11.sp,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = { onTestPush("fcm") },
                        colors = ButtonDefaults.buttonColors(containerColor = p.manaCyan, contentColor = Color(0xFF04131A)),
                    ) {
                        Text("测试 FCM 推送", fontWeight = FontWeight.Bold)
                    }
                    OutlinedButton(onClick = onRefreshFcm) {
                        Text("重新注册 Token")
                    }
                }
            }
        }

        // 3. Dual-channel ntfy Switch (PC daemon + Phone direct fallback)
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .manaGlassCard(radiusDp = 22, elevated = true)
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("ntfy 备用推送通道开关", color = p.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                    TextButton(onClick = onReloadRemote) { Text("读取PC状态", fontSize = 12.sp) }
                }
                Text(
                    text = "防止自建服务器或穿透偶发推不了时漏报，PC 端和手机端均可独立开关。",
                    color = p.textSecondary,
                    fontSize = 12.sp,
                )

                Text("PC 伴侣 ntfy 发送策略：", color = p.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    NtfyMode.entries.forEach { mode ->
                        FilterChip(
                            selected = remote?.ntfyMode == mode,
                            enabled = remote != null,
                            onClick = { onUpdateRemote { it.copy(ntfyMode = mode) } },
                            label = { Text(mode.labelZh, fontSize = 12.sp) },
                        )
                    }
                }
                Text(remote?.ntfyMode?.descZh ?: "读取 PC 状态后才能修改远程规则", color = p.manaCyan, fontSize = 11.sp)

                HorizontalDivider(color = p.chipBg)

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("手机端直连 ntfy 兜底订阅", color = p.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                        Text("PC 服务不可达时直接从 ntfy 拉取推送记录", color = p.textSecondary, fontSize = 11.sp)
                    }
                    Switch(
                        checked = config.ntfyFallbackPollEnabled,
                        onCheckedChange = { value -> onPreference { it.copy(ntfyFallbackPollEnabled = value) } },
                    )
                }

                if (config.ntfyFallbackPollEnabled || draft.ntfyTopicUrl.isNotBlank() || draft.ntfyToken.isNotBlank()) {
                    OutlinedTextField(
                        value = draft.ntfyTopicUrl,
                        onValueChange = { onEditDraft(draft.copy(ntfyTopicUrl = it)) },
                        label = { Text("ntfy Topic URL（如 https://ntfy.sh/你的主题）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = draft.ntfyToken,
                        onValueChange = { onEditDraft(draft.copy(ntfyToken = it)) },
                        label = { Text("ntfy Token（可选，私有主题填写）") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }

                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { onTestPush("both") }) {
                        Text("发测试推送")
                    }
                    if (!ManaNotifier.hasNotificationPermission(context)) {
                        Button(onClick = onRequestNotifPerm) {
                            Text("授权手机通知")
                        }
                    }
                }
            }
        }

        // 3. Remote Notification Rules
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .manaGlassCard(radiusDp = 22)
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("提醒规则与本地外观", color = p.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                if (remote != null) Text(
                    text = "下降步长：5h 窗口 >${remote.lowQuotaThresholdPercent.roundToInt()}% 每降 ${remote.shortWindowDropStepPercent.roundToInt()}% / 低额每降 ${remote.shortWindowLowDropStepPercent.roundToInt()}%；7天窗口 >${remote.lowQuotaThresholdPercent.roundToInt()}% 每降 ${remote.quotaDropStepPercent.roundToInt()}% / 低额每降 ${remote.lowQuotaDropStepPercent.roundToInt()}%",
                    color = p.manaCyan,
                    fontSize = 11.sp,
                )
                RuleToggleRow(
                    title = "手机本地通知提醒",
                    subtitle = "同步到新事件时走 Android 分级通知栏弹窗",
                    checked = config.localNotificationsEnabled,
                    onToggle = { value -> onPreference { it.copy(localNotificationsEnabled = value) } },
                )
                RuleToggleRow(
                    title = "额度重置通知（PC 伴侣）",
                    subtitle = "确认回蓝或新周期开始时推送",
                    checked = remote?.resetNotificationsEnabled == true,
                    enabled = remote != null,
                    onToggle = { value -> onUpdateRemote { it.copy(resetNotificationsEnabled = value) } },
                )
                RuleToggleRow(
                    title = "重置时间变更通知（PC 伴侣）",
                    subtitle = "变化超过 120 秒提醒，自动过滤满额闲置滚动估算",
                    checked = remote?.resetTimeNotificationsEnabled == true,
                    enabled = remote != null,
                    onToggle = { value -> onUpdateRemote { it.copy(resetTimeNotificationsEnabled = value) } },
                )
                RuleToggleRow(
                    title = "重置券发现与到期提醒",
                    subtitle = "72h / 24h / 6h / 1h 分档提醒",
                    checked = remote?.creditExpiryNotificationsEnabled == true,
                    enabled = remote != null,
                    onToggle = { value -> onUpdateRemote { it.copy(creditExpiryNotificationsEnabled = value) } },
                )
                RuleToggleRow(
                    title = "重置雷达重要情报推送",
                    subtitle = "提醒官方服务事故、经核验的重置与发卡补偿，以及重要社区消息。预告和普通资讯不提醒。",
                    checked = remote?.radarNotificationsEnabled == true,
                    enabled = remote != null,
                    onToggle = { value -> onUpdateRemote { it.copy(radarNotificationsEnabled = value) } },
                )
                RuleToggleRow(
                    title = "液态玻璃效果",
                    subtitle = "毛玻璃卡片与悬浮玻璃底栏（需 Android 13+）",
                    checked = config.liquidGlassEnabled,
                    onToggle = { value -> onPreference { it.copy(liquidGlassEnabled = value) } },
                )
                RuleToggleRow(
                    title = "跟随系统深浅色",
                    subtitle = "关闭后可手动切换深色或浅色界面",
                    checked = config.followSystemTheme,
                    onToggle = { value -> onPreference { it.copy(followSystemTheme = value) } },
                )
                if (!config.followSystemTheme) {
                    RuleToggleRow(
                        title = "深色主题",
                        subtitle = "手动固定为深色界面",
                        checked = config.forceDarkTheme,
                        onToggle = { value -> onPreference { it.copy(forceDarkTheme = value) } },
                    )
                }
            }
        }

        // 4. About Card
        item {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .manaGlassCard(radiusDp = 22)
                    .padding(16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Image(
                    painter = painterResource(id = R.drawable.brand_app_icon),
                    contentDescription = "Mana Moe",
                    modifier = Modifier
                        .size(56.dp)
                        .clip(RoundedCornerShape(16.dp)),
                )
                Spacer(Modifier.width(14.dp))
                Column {
                    Text("Mana Moe v${BuildConfig.VERSION_NAME}", color = p.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                    Text("Codex 与 Antigravity 额度监控", color = p.textSecondary, fontSize = 12.sp)
                    Text("支持 2×2 / 4×2 桌面小组件、ntfy 与可选 FCM 推送", color = p.manaCyan, fontSize = 11.sp)
                }
            }
        }
    }
}

@Composable
private fun RuleToggleRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    enabled: Boolean = true,
    onToggle: (Boolean) -> Unit,
) {
    val p = LocalManaPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 2.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(title, color = p.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            Text(subtitle, color = p.textSecondary, fontSize = 11.sp)
        }
        Switch(checked = checked, enabled = enabled, onCheckedChange = onToggle)
    }
}

@Composable
private fun ManualCalibrationDialog(
    nowEpoch: Long,
    onDismiss: () -> Unit,
    onSubmit: (ManualCalibrationRequest) -> Unit,
) {
    var bucketId by remember { mutableStateOf("gemini-5h") }
    var label by remember { mutableStateOf("Gemini 4 · 5 小时池") }
    var remaining by remember { mutableFloatStateOf(80f) }
    var resetInHours by remember { mutableStateOf("5") }
    var durationMins by remember { mutableIntStateOf(300) }
    var aiCreditsText by remember { mutableStateOf("") }
    val hours = resetInHours.toDoubleOrNull()?.takeIf { it.isFinite() && it >= 0 && it < (Long.MAX_VALUE - nowEpoch) / 3600.0 }
    val aiCredits = aiCreditsText.toDoubleOrNull()?.takeIf { it.isFinite() && it >= 0.0 }
    val invalidHours = resetInHours.isNotBlank() && hours == null
    val invalidCredits = aiCreditsText.isNotBlank() && aiCredits == null

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("快捷校准 Antigravity / Gemini 蓝条") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    FilterChip(
                        selected = durationMins == 300,
                        onClick = {
                            durationMins = 300
                            bucketId = "gemini-5h"
                            label = "Gemini 4 · 5 小时池"
                            resetInHours = "5"
                        },
                        label = { Text("5 小时池", fontSize = 12.sp) },
                    )
                    FilterChip(
                        selected = durationMins == 10080,
                        onClick = {
                            durationMins = 10080
                            bucketId = "gemini-weekly"
                            label = "Gemini 4 · 每周总池"
                            resetInHours = "168"
                        },
                        label = { Text("每周池", fontSize = 12.sp) },
                    )
                }
                OutlinedTextField(
                    value = label,
                    onValueChange = { label = it },
                    label = { Text("显示名称") },
                    singleLine = true,
                )
                Text("当前剩余：${remaining.roundToInt()}%", fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                Slider(value = remaining, onValueChange = { remaining = it }, valueRange = 0f..100f)
                OutlinedTextField(
                    value = resetInHours,
                    isError = invalidHours,
                    onValueChange = { resetInHours = it },
                    label = { Text("距重置还有多少小时（支持小数）") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                )
                OutlinedTextField(
                    value = aiCreditsText,
                    isError = invalidCredits,
                    onValueChange = { aiCreditsText = it },
                    label = { Text("AI Credits 余额（可选）") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                )
            }
        },
        confirmButton = {
            Button(
                enabled = !invalidHours && !invalidCredits && remaining.isFinite(),
                onClick = {
                    val resetsAt = if (hours != null && hours > 0) nowEpoch + (hours * 3600.0).toLong() else null
                    onSubmit(
                        ManualCalibrationRequest(
                            bucketId = bucketId.ifBlank { "gemini-custom" },
                            label = label.ifBlank { bucketId },
                            group = "Gemini",
                            durationMinutes = durationMins,
                            remainingPercent = remaining.toDouble(),
                            resetsAtEpochSeconds = resetsAt,
                            aiCreditsRemaining = aiCredits,
                        )
                    )
                }
            ) { Text("保存校准") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}
