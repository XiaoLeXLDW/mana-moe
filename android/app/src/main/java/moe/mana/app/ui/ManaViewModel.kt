package moe.mana.app.ui

import android.app.Application
import android.net.Network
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
import moe.mana.app.data.FcmRegistration
import moe.mana.app.data.ManaRepository
import moe.mana.app.data.PendingCalibration
import moe.mana.app.data.calibrationStatus
import moe.mana.app.data.isCleartextLan
import moe.mana.app.data.isRetryable
import moe.mana.app.model.DaemonSettings
import moe.mana.app.model.DemoSnapshotFactory
import moe.mana.app.model.LocalAppConfig
import moe.mana.app.model.ManaEvent
import moe.mana.app.model.ManaSnapshot
import moe.mana.app.model.ManualCalibrationRequest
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
    data class Review(val pairing: Pairing, val exchanging: Boolean = false) : PairingDialog {
        fun isExpired(nowEpochSeconds: Long): Boolean =
            pairing.expiresAt > 0L && pairing.expiresAt < nowEpochSeconds - 30L

        fun applyTo(config: LocalAppConfig, token: String) = config.copy(
            lanBaseUrl = pairing.lan,
            primaryBaseUrl = pairing.remote,
            bearerToken = token,
            allowCleartextLan = pairing.lan.isCleartextLan() && pairing.remote.isEmpty(),
        )

        internal fun exchangedConfig(
            config: LocalAppConfig, result: Result<String>, bindingCurrent: Boolean, networkCurrent: Boolean,
        ): Result<LocalAppConfig> = result.mapCatching { token ->
            check(bindingCurrent) { "配对信息已变更，请重新扫码" }
            check(networkCurrent) { "局域网已切换，请连接电脑所在的局域网并刷新二维码后重试" }
            applyTo(config, token)
        }
    }
    data object ConfirmLan : PairingDialog
    data class Message(val text: String) : PairingDialog
}

data class ConnectionDraft(
    val primaryBaseUrl: String,
    val lanBaseUrl: String,
    val bearerToken: String,
    val ntfyTopicUrl: String,
    val ntfyToken: String,
    val allowCleartextLan: Boolean,
) {
    constructor(config: LocalAppConfig) : this(
        config.primaryBaseUrl, config.lanBaseUrl, config.bearerToken,
        config.ntfyTopicUrl, config.ntfyToken, config.allowCleartextLan,
    )

    fun applyTo(config: LocalAppConfig) = config.copy(
        primaryBaseUrl = primaryBaseUrl, lanBaseUrl = lanBaseUrl, bearerToken = bearerToken,
        ntfyTopicUrl = ntfyTopicUrl, ntfyToken = ntfyToken,
        allowCleartextLan = allowCleartextLan && lanBaseUrl.trim().isCleartextLan(),
    )

    override fun toString() = "ConnectionDraft(••••)"
}

data class ManaUiState(
    val selectedTab: ManaTab = ManaTab.QUOTAS,
    val pairingDialog: PairingDialog? = null,
    val nowEpochSeconds: Long = System.currentTimeMillis() / 1000L,
    val config: LocalAppConfig = LocalAppConfig(),
    val draft: ConnectionDraft = ConnectionDraft(config),
    val calibrationStatus: String? = null,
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
    val fcmRegistration: FcmRegistration? = null,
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
    private val repository = ManaRepository(appContext)
    private val store = repository.store
    private val api = repository.api
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private val _state = MutableStateFlow(buildInitialState())
    val state: StateFlow<ManaUiState> = _state.asStateFlow()

    private var pollJob: Job? = null
    private var activeRefreshJob: Job? = null
    private val settingsMutex = Mutex()
    private var loadingRevision: Long? = null
    private var tickerJob: Job? = null

    private fun buildInitialState(): ManaUiState {
        val cfg = store.loadConfig()
        val cached = store.loadCachedSnapshot()
        val now = System.currentTimeMillis() / 1000L
        val registration = if (BuildConfig.FCM_CONFIGURED) store.loadFcmRegistration() else null
        val pending = store.pending(cfg)
        return ManaUiState(
            nowEpochSeconds = now,
            config = cfg,
            snapshot = cached ?: if (cfg.hasAnySyncTarget()) ManaSnapshot() else DemoSnapshotFactory.create(now),
            quotaOrder = store.loadQuotaOrder(),
            syncSourceLabel = when {
                !cfg.hasCompanionServer() && pending.isNotEmpty() -> "本地校准"
                store.lastSyncSource() != "none" -> store.lastSyncSource()
                cfg.hasAnySyncTarget() -> "等待同步"
                else -> "示例预览"
            },
            lastSyncAt = store.lastSyncAt(),
            lastReadEventAt = store.loadLastReadEventAt(),
            calibrationStatus = pending.calibrationStatus(),
            fcmRegistration = registration,
        )
    }

    fun startForegroundLoops() {
        syncFcmToken(force = false)
        if (tickerJob == null) {
            tickerJob = scope.launch {
                while (isActive) {
                    delay(1_000L)
                    val registration = if (BuildConfig.FCM_CONFIGURED) store.loadFcmRegistration() else null
                    _state.update { it.copy(nowEpochSeconds = System.currentTimeMillis() / 1000L, fcmRegistration = registration) }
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
        if (_state.value.selectedTab == tab) return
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
        if ((_state.value.pairingDialog as? PairingDialog.Review)?.exchanging == true) return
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
        if (current.pairingDialog !== review || review.exchanging) return
        val pairing = review.pairing
        if (!pairing.isOneTimeCode) {
            saveConnection(review.applyTo(current.config, pairing.token), pairing = true)
            return
        }
        if (review.isExpired(System.currentTimeMillis() / 1000L)) {
            showPairingMessage("一次性配对码已过期，请在电脑端刷新二维码后重试")
            return
        }

        val network = if (pairing.lan.isCleartextLan()) repository.lan.activeLan() else null
        val pending = review.copy(exchanging = true)
        _state.update { it.copy(pairingDialog = pending) }
        scope.launch {
            val result = withContext(Dispatchers.IO) {
                api.exchangePairingCode(pairing.lan, pairing.code) { url -> repository.lan.openPairing(url, network) }
            }
            // A new deep link or another binding can supersede this confirmation during IO.
            if (_state.value.pairingDialog !== pending) return@launch
            val config = pending.exchangedConfig(
                _state.value.config, result,
                bindingCurrent = store.isCurrent(current.config.pairingRevision),
                networkCurrent = network == null || network == repository.lan.activeLan(),
            ).getOrElse {
                showPairingMessage(it.message ?: "一次性配对码兑换失败，请重试")
                return@launch
            }
            saveConnection(config, pairing = true, pairedNetwork = network)
        }
    }

    fun refreshNow(silent: Boolean = false, pairing: Boolean = false) {
        val cfg = _state.value.config
        if (!cfg.hasAnySyncTarget()) {
            if (!silent) {
                _state.update { it.copy(statusBanner = "尚未配置 PC 伴侣地址或 ntfy，无法刷新") }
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
        val outcome = withContext(Dispatchers.IO) { repository.sync(cfg) }
        if (!store.isCurrent(cfg.pairingRevision)) return
        val pending = store.pending(cfg)
        val snapshot = if (pending.isEmpty() && outcome.snapshot != null) outcome.snapshot
            else withContext(Dispatchers.IO) { store.loadCachedSnapshot() }
        if (!store.isCurrent(cfg.pairingRevision)) return
        _state.update { state ->
            state.copy(
                snapshot = snapshot ?: ManaSnapshot(),
                ntfyExtraEvents = (outcome.fallbackNtfyEvents + state.ntfyExtraEvents).distinctBy { it.eventId }.take(100),
                isRefreshing = false,
                syncSourceLabel = outcome.sourceLabel,
                lastSyncAt = store.lastSyncAt(),
                errorMessage = outcome.errorMessage,
                statusBanner = outcome.calibrationMessage ?: state.statusBanner,
                calibrationStatus = pending.calibrationStatus(),
            )
        }
        if (pairing && _state.value.pairingDialog == null) {
            showPairingMessage(
                if (outcome.snapshot != null) "配对成功，已通过${outcome.sourceLabel}同步。"
                else "已保存配对信息，尚未取得新快照。${outcome.errorMessage.orEmpty()}"
            )
        }
    }

    fun editDraft(draft: ConnectionDraft) {
        _state.update { it.copy(draft = draft) }
    }

    fun saveDraft() {
        val state = _state.value
        if (state.config.allowCleartextLan && state.draft.allowCleartextLan && !repository.lan.allowed(state.config)) {
            _state.update { it.copy(pairingDialog = PairingDialog.ConfirmLan) }
            return
        }
        saveConnection(state.draft.applyTo(state.config))
    }

    fun confirmLan() {
        val state = _state.value
        if (state.pairingDialog != PairingDialog.ConfirmLan) return
        saveConnection(state.draft.applyTo(state.config))
    }

    fun updatePreferences(change: (LocalAppConfig) -> LocalAppConfig) {
        val previous = _state.value.config
        val config = store.savePreferences(change(previous))
        _state.update { it.copy(config = config) }
        if (config.ntfyFallbackPollEnabled != previous.ntfyFallbackPollEnabled) {
            schedule(config)
            if (config.hasAnySyncTarget()) refreshNow(silent = true)
        }
    }

    private fun schedule(config: LocalAppConfig) {
        if (config.hasAnySyncTarget()) {
            ManaSyncWorker.schedulePeriodic(appContext, config.backgroundSyncMinutes)
        } else {
            activeRefreshJob?.cancel()
            ManaSyncWorker.cancelPeriodic(appContext)
            _state.update { it.copy(isRefreshing = false, errorMessage = null) }
        }
    }

    private fun saveConnection(newConfig: LocalAppConfig, pairing: Boolean = false, pairedNetwork: Network? = null) {
        val config = try {
            store.saveConfig(newConfig, rebind = pairing)
        } catch (e: IllegalArgumentException) {
            _state.update { it.copy(pairingDialog = null, statusBanner = e.message) }
            return
        }
        repository.lan.confirm(config, pairedNetwork)
        val revisionChanged = _state.value.config.pairingRevision != config.pairingRevision
        val saved = if (revisionChanged) buildInitialState() else _state.value
        _state.update {
            saved.copy(
                config = config,
                draft = ConnectionDraft(config),
                selectedTab = if (pairing) ManaTab.SETTINGS else it.selectedTab,
                pairingDialog = null,
                isRefreshing = false,
                statusBanner = "本地配置已保存",
                errorMessage = null,
            )
        }
        schedule(config)
        if (config.hasAnySyncTarget()) refreshNow(silent = false, pairing = pairing)
        if (config.hasCompanionServer()) {
            loadRemoteSettings()
            syncFcmToken(force = true)
        }
        ManaWidgetUpdater.updateAll(appContext)
    }

    fun syncFcmToken(force: Boolean = false) {
        if (!BuildConfig.FCM_CONFIGURED) return
        val cfg = _state.value.config
        runCatching {
            FirebaseMessaging.getInstance().token.addOnCompleteListener { task ->
                if (!store.isCurrent(cfg.pairingRevision)) return@addOnCompleteListener
                val token = if (task.isSuccessful) task.result?.trim().orEmpty() else ""
                if (token.isBlank()) {
                    if (force) _state.update { it.copy(statusBanner = "FCM Token 获取失败，请检查 Google 服务") }
                    return@addOnCompleteListener
                }
                store.saveFcmToken(token)
                val registration = store.loadFcmRegistration()
                _state.update { it.copy(fcmRegistration = registration, fcmStatusText = "已获取 Token，等待上报到云中继") }
                if (cfg.primaryBaseUrl.isBlank() || cfg.bearerToken.isBlank()) {
                    _state.update { it.copy(fcmStatusText = "已获取 FCM Token，请先保存中继地址和伴侣令牌") }
                    return@addOnCompleteListener
                }
                if (!force && registration != null &&
                    System.currentTimeMillis() / 1000L - registration.registeredAt in 0L..6 * 3600L
                ) return@addOnCompleteListener
                scope.launch {
                    val result = withContext(Dispatchers.IO) { repository.registerFcm(cfg, token) }
                    if (!store.isCurrent(cfg.pairingRevision) || token != store.loadFcmToken()) return@launch
                    val error = result.exceptionOrNull()
                    if (error?.isRetryable() == true) ManaSyncWorker.enqueueFcmRegistration(appContext)
                    val message = result.getOrNull()?.message ?: "FCM 注册失败，请检查云中继配置和网络"
                    _state.update {
                        it.copy(
                            fcmRegistration = store.loadFcmRegistration(),
                            fcmStatusText = if (error == null) "等待注册 FCM" else message,
                            statusBanner = if (force && error != null) message else it.statusBanner,
                        )
                    }
                }
            }
        }.onFailure {
            if (force) _state.update { it.copy(statusBanner = "FCM 初始化不可用") }
        }
    }

    fun testConnection() {
        val state = _state.value
        val cfg = state.config
        if (state.draft != ConnectionDraft(cfg)) {
            _state.update { it.copy(statusBanner = "连接信息尚未保存，请先点击「保存配置」再自检") }
            return
        }
        scope.launch {
            _state.update { it.copy(statusBanner = "正在检测已保存的连接…") }
            val report = withContext(Dispatchers.IO) { api.testConnection(cfg) }
            if (store.isCurrent(cfg.pairingRevision)) _state.update { it.copy(statusBanner = "已保存配置 · $report") }
        }
    }

    fun loadRemoteSettings() {
        val cfg = _state.value.config
        val revision = cfg.pairingRevision
        if (!cfg.hasCompanionServer() || loadingRevision == revision) return
        loadingRevision = revision
        scope.launch {
            try {
                settingsMutex.withLock {
                    if (!store.isCurrent(revision)) return@withLock
                    val res = withContext(Dispatchers.IO) { api.fetchRemoteSettings(cfg) }
                    if (!store.isCurrent(revision)) return@withLock
                    res.onSuccess { remote ->
                        _state.update { it.copy(remoteSettings = remote) }
                    }.onFailure { err ->
                        _state.update { it.copy(statusBanner = err.message) }
                    }
                }
            } finally {
                if (loadingRevision == revision) loadingRevision = null
            }
        }
    }

    fun updateRemoteSettings(revision: Long, change: (DaemonSettings) -> DaemonSettings) {
        if (_state.value.remoteSettings == null) return
        scope.launch {
            settingsMutex.withLock {
                val cfg = _state.value.config
                if (!store.isCurrent(revision) || cfg.pairingRevision != revision) return@withLock
                val previous = _state.value.remoteSettings ?: return@withLock
                val updated = change(previous)
                if (updated == previous) return@withLock
                val res = withContext(Dispatchers.IO) { api.patchRemoteSettings(cfg, previous, updated) }
                if (!store.isCurrent(revision)) return@withLock
                res.onSuccess { saved ->
                    _state.update {
                        it.copy(remoteSettings = saved.value, statusBanner = saved.message("已同步到 PC 伴侣"))
                    }
                    refreshNow(silent = true)
                }.onFailure { err ->
                    _state.update { it.copy(statusBanner = "设置未确认，${err.message}") }
                }
            }
        }
    }

    fun triggerTestPush(channel: String) {
        val cfg = _state.value.config
        scope.launch {
            _state.update { it.copy(statusBanner = "正在发送测试推送…") }
            val res = withContext(Dispatchers.IO) { api.triggerTestPush(cfg, channel) }
            if (!store.isCurrent(cfg.pairingRevision)) return@launch
            res.onSuccess { sent ->
                val msg = if (channel == "both" || channel == "ntfy") sent.message(sent.value) else sent.value
                _state.update { it.copy(statusBanner = msg) }
                refreshNow(silent = true)
            }.onFailure {
                _state.update { it.copy(statusBanner = "测试推送未确认，请检查连接与推送配置") }
            }
        }
    }

    fun submitManualCalibration(req: ManualCalibrationRequest) {
        if (req.remainingPercent !in 0.0..100.0 || req.aiCreditsRemaining?.let { !it.isFinite() || it < 0 } == true) return
        val cfg = _state.value.config
        store.stage(cfg, PendingCalibration(req))
        _state.update {
            it.copy(
                snapshot = store.loadCachedSnapshot() ?: it.snapshot,
                syncSourceLabel = if (cfg.hasCompanionServer()) it.syncSourceLabel else "本地校准",
                calibrationStatus = "校准待同步",
                statusBanner = "已在本地保存 ${req.label}，等待上传",
            )
        }
        ManaWidgetUpdater.updateAll(appContext)
        if (cfg.hasCompanionServer()) refreshNow()
    }
}
