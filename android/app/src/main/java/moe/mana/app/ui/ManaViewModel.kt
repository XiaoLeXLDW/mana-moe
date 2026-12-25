package moe.mana.app.ui

import android.app.Application
import android.os.Build
import androidx.lifecycle.AndroidViewModel
import com.google.firebase.messaging.FirebaseMessaging
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import moe.mana.app.BuildConfig
import moe.mana.app.Pairing
import moe.mana.app.data.ConfigStore
import moe.mana.app.data.ManaApiClient
import moe.mana.app.model.DaemonSettings
import moe.mana.app.model.DemoSnapshotFactory
import moe.mana.app.model.LocalAppConfig
import moe.mana.app.model.ManaEvent
import moe.mana.app.model.ManaSnapshot
import moe.mana.app.model.ManualCalibrationRequest
import moe.mana.app.model.QuotaWindow
import moe.mana.app.notify.ManaNotifier
import moe.mana.app.sync.ManaSyncWorker
import moe.mana.app.widget.ManaWidgetUpdater

enum class ManaTab(val titleZh: String) {
    QUOTAS("蓝条"),
    CREDITS("点数/券"),
    RADAR("雷达"),
    SETTINGS("设置"),
}

sealed interface PairingDialog {
    data object Paste : PairingDialog
    data class Review(val pairing: Pairing) : PairingDialog
    data class Message(val text: String) : PairingDialog
}

data class ManaUiState(
    val selectedTab: ManaTab = ManaTab.QUOTAS,
    val pairingDialog: PairingDialog? = null,
    val pairingRevision: Int = 0,
    val nowEpochSeconds: Long = System.currentTimeMillis() / 1000L,
    val config: LocalAppConfig = LocalAppConfig(),
    val snapshot: ManaSnapshot = DemoSnapshotFactory.create(),
    val remoteSettings: DaemonSettings? = null,
    val quotaOrder: List<String> = emptyList(),
    val ntfyExtraEvents: List<ManaEvent> = emptyList(),
    val isRefreshing: Boolean = false,
    val syncSourceLabel: String = "示例预览",
    val lastSyncAt: Long = 0L,
    val statusBanner: String? = null,
    val errorMessage: String? = null,
    val providerFilter: String = "all",
    val showNotificationCenter: Boolean = false,
    val lastReadEventAt: Long = 0L,
    val fcmTokenReady: Boolean = false,
    val fcmRegisteredAt: Long = 0L,
    val fcmStatusText: String = "等待获取 FCM Token",
) {
    val allEvents: List<ManaEvent>
        get() = (snapshot.recentEvents + ntfyExtraEvents)
            .distinctBy { it.eventId }
            .sortedByDescending { it.createdAt }

    val unreadEventCount: Int
        get() = allEvents.count { it.createdAt > lastReadEventAt }
}

class ManaController(private val appContext: Application) : AndroidViewModel(appContext) {
    private val store = ConfigStore(appContext)
    private val api = ManaApiClient()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private val _state = MutableStateFlow(buildInitialState())
    val state: StateFlow<ManaUiState> = _state.asStateFlow()

    private var pollJob: Job? = null
    private var activeRefreshJob: Job? = null
    private val refreshMutex = Mutex()
    private var tickerJob: Job? = null

    private fun buildInitialState(): ManaUiState {
        val cfg = store.loadConfig()
        val cached = store.loadCachedSnapshot()
        val now = System.currentTimeMillis() / 1000L
        val savedFcm = if (BuildConfig.FCM_CONFIGURED) store.loadFcmToken() else ""
        val fcmRegAt = if (BuildConfig.FCM_CONFIGURED) store.loadFcmRegisteredAt() else 0L
        return ManaUiState(
            nowEpochSeconds = now,
            config = cfg,
            snapshot = cached ?: DemoSnapshotFactory.create(now),
            quotaOrder = store.loadQuotaOrder(),
            syncSourceLabel = if (cached != null) store.lastSyncSource() else "示例预览",
            lastSyncAt = store.lastSyncAt(),
            lastReadEventAt = store.loadLastReadEventAt(),
            fcmTokenReady = savedFcm.isNotBlank(),
            fcmRegisteredAt = fcmRegAt,
            fcmStatusText = when {
                fcmRegAt > 0L -> "已绑定 Google FCM · 免后台秒推"
                savedFcm.isNotBlank() -> "已获取 Token，等待上报到云中继"
                else -> "等待获取 FCM Token"
            },
        )
    }

    fun startForegroundLoops() {
        syncFcmToken(force = false)
        if (tickerJob == null) {
            tickerJob = scope.launch {
                while (isActive) {
                    delay(1_000L)
                    _state.update { it.copy(nowEpochSeconds = System.currentTimeMillis() / 1000L) }
                }
            }
        }
        if (pollJob == null) {
            pollJob = scope.launch {
                while (isActive) {
                    val cfg = _state.value.config
                    if (cfg.hasAnySyncTarget() && activeRefreshJob?.isActive != true) {
                        activeRefreshJob = launch { executeRefresh(silent = true, pairing = false) }
                        activeRefreshJob?.join()
                    }
                    delay(cfg.foregroundPollSeconds.coerceIn(2, 60) * 1_000L)
                }
            }
        }
    }

    fun stopForegroundLoops() {
        pollJob?.cancel()
        pollJob = null
        tickerJob?.cancel()
        tickerJob = null
    }

    override fun onCleared() {
        stopForegroundLoops()
        scope.cancel()
    }

    fun selectTab(tab: ManaTab) {
        _state.update { it.copy(selectedTab = tab) }
        if (tab == ManaTab.SETTINGS && _state.value.config.hasCompanionServer() && _state.value.remoteSettings == null) {
            loadRemoteSettings()
        }
    }

    fun setProviderFilter(filter: String) {
        _state.update { it.copy(providerFilter = filter) }
    }

    fun openNotificationCenter() {
        _state.update { it.copy(showNotificationCenter = true) }
    }

    fun closeNotificationCenter() {
        markAllEventsRead()
        _state.update { it.copy(showNotificationCenter = false) }
    }

    fun markAllEventsRead() {
        val current = _state.value
        val latestEventTs = current.allEvents.maxOfOrNull { it.createdAt } ?: 0L
        val stamp = maxOf(current.lastReadEventAt, latestEventTs, System.currentTimeMillis() / 1000L)
        store.saveLastReadEventAt(stamp)
        _state.update { it.copy(lastReadEventAt = stamp) }
    }

    fun dismissBanner() {
        _state.update { it.copy(statusBanner = null) }
    }

    fun moveQuotaToTop(quotaId: String, visibleOrderedIds: List<String>) {
        val currentState = _state.value
        val baseOrder = if (currentState.quotaOrder.isNotEmpty()) {
            currentState.quotaOrder.toMutableList()
        } else {
            visibleOrderedIds.toMutableList()
        }
        visibleOrderedIds.forEach { id -> if (id !in baseOrder) baseOrder.add(id) }
        currentState.snapshot.quotas.forEach { q -> if (q.id !in baseOrder) baseOrder.add(q.id) }

        baseOrder.remove(quotaId)
        baseOrder.add(0, quotaId)

        store.saveQuotaOrder(baseOrder)
        _state.update { it.copy(quotaOrder = baseOrder) }
        ManaWidgetUpdater.updateAll(appContext)
    }

    fun resetQuotaOrder() {
        store.saveQuotaOrder(emptyList())
        _state.update { it.copy(quotaOrder = emptyList(), statusBanner = "已恢复默认蓝条排序") }
        ManaWidgetUpdater.updateAll(appContext)
    }

    fun moveQuota(fromId: String, toId: String, visibleOrderedIds: List<String>) {
        if (fromId == toId) return
        val currentState = _state.value
        val baseOrder = if (currentState.quotaOrder.isNotEmpty()) {
            currentState.quotaOrder.toMutableList()
        } else {
            visibleOrderedIds.toMutableList()
        }
        // Ensure all current visible + snapshot IDs exist in baseOrder cleanly
        visibleOrderedIds.forEach { id -> if (id !in baseOrder) baseOrder.add(id) }
        currentState.snapshot.quotas.forEach { q -> if (q.id !in baseOrder) baseOrder.add(q.id) }

        val fromIdx = baseOrder.indexOf(fromId)
        val toIdx = baseOrder.indexOf(toId)
        if (fromIdx < 0 || toIdx < 0 || fromIdx == toIdx) return
        val moved = baseOrder.removeAt(fromIdx)
        baseOrder.add(toIdx, moved)

        store.saveQuotaOrder(baseOrder)
        _state.update { it.copy(quotaOrder = baseOrder) }
        ManaWidgetUpdater.updateAll(appContext)
    }

    fun pastePairing() {
        _state.update { it.copy(pairingDialog = PairingDialog.Paste) }
    }

    fun dismissPairing() {
        _state.update { it.copy(pairingDialog = null) }
    }

    fun showPairingMessage(message: String) {
        _state.update { it.copy(pairingDialog = PairingDialog.Message(message)) }
    }

    fun reviewPairing(raw: String) {
        val dialog = try {
            PairingDialog.Review(Pairing.parse(raw))
        } catch (e: IllegalArgumentException) {
            PairingDialog.Message(e.message ?: "配对链接无效")
        }
        _state.update { it.copy(pairingDialog = dialog) }
    }

    fun confirmPairing(review: PairingDialog.Review) {
        val current = _state.value
        if (current.pairingDialog !== review) return
        val pairing = review.pairing
        val config = current.config.copy(
            lanBaseUrl = pairing.lan,
            primaryBaseUrl = pairing.remote,
            bearerToken = pairing.token,
        )
        _state.update {
            it.copy(
                selectedTab = ManaTab.SETTINGS,
                showNotificationCenter = false,
                pairingDialog = null,
                pairingRevision = it.pairingRevision + 1,
                remoteSettings = null,
            )
        }
        saveLocalConfig(config, pairing = true)
    }

    fun refreshNow(silent: Boolean = false, pairing: Boolean = false) {
        val cfg = _state.value.config
        if (!cfg.hasAnySyncTarget()) {
            if (!silent) {
                _state.update { it.copy(statusBanner = "尚未配置 PC 伴侣地址或 ntfy，当前为示例预览") }
            }
            return
        }
        if (silent && activeRefreshJob?.isActive == true) return
        if (!silent) activeRefreshJob?.cancel()
        activeRefreshJob = scope.launch { executeRefresh(silent, pairing) }
    }

    private suspend fun executeRefresh(silent: Boolean, pairing: Boolean) {
        val cfg = _state.value.config
        if (!silent) _state.update { it.copy(isRefreshing = true, errorMessage = null) }
        // A cancelled refresh may still be inside a blocking HTTP call.
        refreshMutex.withLock {
            val outcome = withContext(Dispatchers.IO) {
                api.syncSnapshot(cfg, store.loadNtfySince())
            }
            if (_state.value.config !== cfg) return
            val now = System.currentTimeMillis() / 1000L
            if (outcome.snapshot != null && outcome.rawSnapshotJson != null) {
                withContext(Dispatchers.IO) {
                    store.saveCachedSnapshot(outcome.rawSnapshotJson, outcome.sourceLabel)
                    ManaNotifier.dispatchUnseenEvents(appContext, store, outcome.snapshot.recentEvents)
                    ManaWidgetUpdater.updateAll(appContext)
                }
                if (_state.value.config !== cfg) return
                _state.update {
                    it.copy(
                        snapshot = outcome.snapshot,
                        isRefreshing = false,
                        syncSourceLabel = outcome.sourceLabel,
                        lastSyncAt = now,
                        errorMessage = null,
                    )
                }
            } else {
                val newNtfy = outcome.fallbackNtfyEvents
                if (newNtfy.isNotEmpty()) {
                    withContext(Dispatchers.IO) {
                        val latest = newNtfy.maxOf { ev -> ev.createdAt }
                        if (latest > 0L) store.saveNtfySince(latest)
                        ManaNotifier.dispatchUnseenEvents(appContext, store, newNtfy)
                    }
                }
                if (_state.value.config !== cfg) return
                _state.update { state ->
                    state.copy(
                        ntfyExtraEvents = (newNtfy + state.ntfyExtraEvents).distinctBy { it.eventId }.take(100),
                        isRefreshing = false,
                        syncSourceLabel = outcome.sourceLabel,
                        errorMessage = outcome.errorMessage,
                    )
                }
            }
            if (pairing && _state.value.pairingDialog == null) {
                showPairingMessage(
                    if (outcome.snapshot != null) "配对成功，已通过${outcome.sourceLabel}同步。"
                    else "已保存配对信息，但同步失败。请检查电脑端服务、地址和令牌。"
                )
            }
        }
    }

    fun saveLocalConfig(newConfig: LocalAppConfig, pairing: Boolean = false) {
        store.saveConfig(newConfig)
        _state.update {
            it.copy(
                config = newConfig,
                isRefreshing = false,
                statusBanner = "本地配置已保存",
                errorMessage = null,
            )
        }
        if (newConfig.hasAnySyncTarget()) {
            ManaSyncWorker.schedulePeriodic(appContext, newConfig.backgroundSyncMinutes)
            refreshNow(silent = false, pairing = pairing)
            if (newConfig.hasCompanionServer()) {
                loadRemoteSettings()
                syncFcmToken(force = true)
            }
        } else {
            activeRefreshJob?.cancel()
        }
        ManaWidgetUpdater.updateAll(appContext)
    }

    fun syncFcmToken(force: Boolean = false) {
        if (!BuildConfig.FCM_CONFIGURED) return
        val cfg = _state.value.config
        runCatching {
            FirebaseMessaging.getInstance().token.addOnCompleteListener { task ->
                if (!task.isSuccessful) {
                    if (force) {
                        _state.update {
                            it.copy(
                                fcmStatusText = "获取 FCM Token 失败（请确认手机 Google 服务正常）",
                                statusBanner = "FCM Token 获取失败：${task.exception?.localizedMessage ?: "未知错误"}",
                            )
                        }
                    }
                    return@addOnCompleteListener
                }
                val token = task.result?.trim().orEmpty()
                if (token.isBlank()) return@addOnCompleteListener
                store.saveFcmToken(token)
                _state.update { it.copy(fcmTokenReady = true) }

                val now = System.currentTimeMillis() / 1000L
                val lastReg = store.loadFcmRegisteredAt()
                val shouldRegister = force || lastReg == 0L || (now - lastReg) > 6 * 3600L
                if (!cfg.hasCompanionServer() || cfg.bearerToken.isBlank()) {
                    _state.update { it.copy(fcmStatusText = "已获取 FCM Token，请先填写 Bearer Token") }
                    return@addOnCompleteListener
                }
                if (!shouldRegister) return@addOnCompleteListener

                scope.launch {
                    val device = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
                    val res = withContext(Dispatchers.IO) {
                        api.registerFcmToken(cfg, token, device)
                    }
                    res.onSuccess { msg ->
                        val ts = System.currentTimeMillis() / 1000L
                        store.saveFcmRegisteredAt(ts)
                        _state.update {
                            it.copy(
                                fcmRegisteredAt = ts,
                                fcmStatusText = msg,
                                statusBanner = if (force) msg else it.statusBanner,
                            )
                        }
                    }.onFailure { err ->
                        _state.update {
                            it.copy(
                                fcmStatusText = "FCM 上报失败：${err.message}",
                                statusBanner = if (force) "FCM 上报失败：${err.message}" else it.statusBanner,
                            )
                        }
                    }
                }
            }
        }.onFailure { err ->
            if (force) {
                _state.update { it.copy(fcmStatusText = "FCM 初始化不可用：${err.message}") }
            }
        }
    }

    fun testConnection() {
        val cfg = _state.value.config
        scope.launch {
            _state.update { it.copy(statusBanner = "正在检测连接...") }
            val report = withContext(Dispatchers.IO) { api.testConnection(cfg) }
            _state.update { it.copy(statusBanner = report) }
        }
    }

    fun loadRemoteSettings() {
        val cfg = _state.value.config
        if (!cfg.hasCompanionServer()) return
        scope.launch {
            val res = withContext(Dispatchers.IO) { api.fetchRemoteSettings(cfg) }
            if (_state.value.config !== cfg) return@launch
            res.onSuccess { remote ->
                _state.update { it.copy(remoteSettings = remote) }
            }.onFailure { err ->
                _state.update { it.copy(errorMessage = err.message) }
            }
        }
    }

    fun updateRemoteSettings(updated: DaemonSettings) {
        val cfg = _state.value.config
        if (!cfg.hasCompanionServer()) {
            _state.update { it.copy(statusBanner = "请先配置并连接 PC 伴侣服务") }
            return
        }
        scope.launch {
            val res = withContext(Dispatchers.IO) { api.patchRemoteSettings(cfg, updated) }
            res.onSuccess { saved ->
                _state.update {
                    it.copy(
                        remoteSettings = saved,
                        statusBanner = "已同步到 PC 伴侣（ntfy 模式：${saved.ntfyMode.labelZh}）",
                    )
                }
                refreshNow(silent = true)
            }.onFailure { err ->
                _state.update { it.copy(statusBanner = "保存失败：${err.message}") }
            }
        }
    }

    fun triggerTestPush(channel: String) {
        val cfg = _state.value.config
        scope.launch {
            _state.update { it.copy(statusBanner = "正在发送测试推送...") }
            val res = withContext(Dispatchers.IO) { api.triggerTestPush(cfg, channel) }
            res.onSuccess { msg ->
                _state.update { it.copy(statusBanner = msg) }
                refreshNow(silent = true)
            }.onFailure { err ->
                _state.update { it.copy(statusBanner = "测试推送失败：${err.message}") }
            }
        }
    }

    fun submitManualCalibration(req: ManualCalibrationRequest) {
        val cfg = _state.value.config
        scope.launch {
            if (cfg.hasCompanionServer()) {
                val res = withContext(Dispatchers.IO) { api.ingestManualCalibration(cfg, req) }
                res.onSuccess {
                    _state.update { it.copy(statusBanner = "已校准 ${req.label} 并同步到 PC 伴侣") }
                    refreshNow(silent = false)
                }.onFailure { err ->
                    applyLocalOverlayCalibration(req, "PC 伴侣暂不可达，已本地记录（${err.message}）")
                }
            } else {
                applyLocalOverlayCalibration(req, "已在本地记录 ${req.label}（连接 PC 伴侣后可双向同步）")
            }
        }
    }

    private fun applyLocalOverlayCalibration(req: ManualCalibrationRequest, banner: String) {
        val now = System.currentTimeMillis() / 1000L
        val id = "antigravity:${req.bucketId}"
        val newQuota = QuotaWindow(
            id = id,
            provider = "antigravity",
            group = req.group,
            label = req.label,
            windowLabel = if (req.durationMinutes >= 10080) "每周额度" else "${req.durationMinutes / 60} 小时额度",
            durationMinutes = req.durationMinutes.toDouble(),
            remainingPercent = req.remainingPercent.coerceIn(0.0, 100.0),
            resetsAt = req.resetsAtEpochSeconds,
            resetStatus = if (req.resetsAtEpochSeconds != null) "scheduled" else "unknown",
            source = "manual",
            observedAt = now,
            stale = false,
            muted = false,
            pinned = true,
        )
        _state.update { st ->
            val replaced = st.snapshot.quotas.filterNot { it.id == id } + newQuota
            st.copy(
                snapshot = st.snapshot.copy(quotas = replaced, generatedAt = now),
                statusBanner = banner,
            )
        }
        ManaWidgetUpdater.updateAll(appContext)
    }
}
