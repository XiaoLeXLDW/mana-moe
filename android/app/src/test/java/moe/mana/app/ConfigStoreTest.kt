package moe.mana.app

import android.content.SharedPreferences
import moe.mana.app.data.ConfigStore
import moe.mana.app.data.FcmRegistration
import moe.mana.app.data.PendingCalibration
import moe.mana.app.data.SyncOutcome
import moe.mana.app.data.calibrationStatus
import moe.mana.app.model.LocalAppConfig
import moe.mana.app.model.ManaJson
import moe.mana.app.model.ManualCalibrationRequest
import moe.mana.app.ui.ConnectionDraft
import moe.mana.app.ui.ManaUiState
import moe.mana.app.ui.PairingDialog
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.lang.reflect.Proxy

class ConfigStoreTest {
    private val prefs = memoryPreferences()
    private val store = ConfigStore(prefs)
    private val pc = LocalAppConfig(primaryBaseUrl = "https://relay.invalid", bearerToken = "old")
    private val calibration = ManualCalibrationRequest("gemini-5h", "Gemini", "Gemini", 300, 55.5, 123, aiCreditsRemaining = 23.5)

    @Test
    fun clientIdBelongsToTheInstallation() {
        val id = store.clientId()
        assertTrue(id.matches(Regex("mana-android-[a-f0-9-]{36}")))
        store.saveConfig(pc)
        assertEquals(id, ConfigStore(prefs).clientId())
        assertNotEquals(id, ConfigStore(memoryPreferences()).clientId())
    }

    @Test
    fun preferenceChangesCannotSaveConnectionFieldsOrLoseADraft() {
        val saved = store.saveConfig(pc)
        val draft = ConnectionDraft(saved).copy(primaryBaseUrl = "http://untrusted.invalid", ntfyToken = "draft")
        val state = ManaUiState(config = saved, draft = draft)
        val changed = store.savePreferences(draft.applyTo(saved).copy(liquidGlassEnabled = false))
        assertEquals(saved.copy(liquidGlassEnabled = false), changed)
        assertEquals(draft, state.copy(config = changed).draft)
        assertFalse(draft.toString().contains("draft"))
    }

    @Test
    fun onlySuccessfulCurrentExchangesCanReplaceTheStoredBindingAndCache() {
        val saved = store.saveConfig(pc.copy(ntfyTopicUrl = "https://ntfy.invalid/topic"))
        val raw = ManaContractTest.SNAPSHOT
        store.recordSync(saved.pairingRevision, SyncOutcome(ManaJson.parseSnapshot(raw), raw, sourceLabel = "远程服务"))
        val pairing = Pairing.parse("manamoe://pair?v=2&lan=http://127.0.0.1&code=one-time-test-code")
        val pending = PairingDialog.Review(pairing, exchanging = true)
        val success = Result.success("new-token")
        val failure = Result.failure<String>(IllegalStateException("兑换失败"))
        for (result in listOf(
            pending.exchangedConfig(saved, failure, bindingCurrent = true, networkCurrent = true),
            pending.exchangedConfig(saved, success, bindingCurrent = false, networkCurrent = true),
            pending.exchangedConfig(saved, success, bindingCurrent = true, networkCurrent = false),
        )) {
            result.onSuccess { store.saveConfig(it, rebind = true) }
            assertTrue(result.isFailure)
            assertEquals(saved, store.loadConfig())
            assertEquals(10L, store.loadCachedSnapshot()!!.generatedAt)
        }
        val next = pending.exchangedConfig(saved, success, bindingCurrent = true, networkCurrent = true).getOrThrow()
        val bound = store.saveConfig(next, rebind = true)
        assertEquals(saved.pairingRevision + 1L, bound.pairingRevision)
        assertEquals("new-token", bound.bearerToken)
        assertEquals(pairing.lan, bound.lanBaseUrl)
        assertEquals("", bound.primaryBaseUrl)
        assertEquals(saved.ntfyTopicUrl, bound.ntfyTopicUrl)
        assertNull(store.loadCachedSnapshot())
    }

    @Test
    fun oldSyncAndFcmCannotCommitAfterRebindingEvenBackToSamePc() {
        val saved = store.saveConfig(pc)
        val old = ConfigStore(prefs)
        val raw = ManaContractTest.SNAPSHOT
        val outcome = SyncOutcome(ManaJson.parseSnapshot(raw), raw, sourceLabel = "远程服务")
        assertTrue(store.recordSync(saved.pairingRevision, outcome))
        assertEquals(10L, store.loadCachedSnapshot()!!.generatedAt)
        store.saveNtfySince(15L)
        store.saveFcmToken("token")
        store.recordNotifiedEventIds(listOf("event"))
        val next = store.saveConfig(saved.copy(bearerToken = "new"))
        assertTrue(next.pairingRevision > saved.pairingRevision)
        assertNull(store.loadCachedSnapshot())
        assertEquals(0L, store.loadNtfySince())
        assertTrue(store.loadNotifiedEventIds().isEmpty())
        val back = store.saveConfig(pc)
        assertTrue(back.pairingRevision > next.pairingRevision)
        assertFalse(old.recordSync(saved.pairingRevision, outcome))
        assertFalse(old.saveFcmRegistration(saved.pairingRevision, "token", FcmRegistration(true, 1, 123)))
        assertNull(store.loadFcmRegistration())
        assertNull(store.loadCachedSnapshot())
        assertEquals(0L, store.lastSyncAt())
    }

    @Test
    fun disabledFcmSurvivesRestartAndTokenRotationDropsPreviousStatus() {
        val saved = store.saveConfig(pc)
        store.saveFcmToken("first")
        assertTrue(store.saveFcmRegistration(saved.pairingRevision, "first", FcmRegistration(false, 2, 123)))
        val status = ConfigStore(prefs).loadFcmRegistration()!!
        assertFalse(status.ready)
        assertEquals("服务端未启用 FCM", status.message)
        store.saveFcmToken("second")
        assertFalse(store.saveFcmRegistration(saved.pairingRevision, "first", FcmRegistration(true, 2, 124)))
        assertNull(store.loadFcmRegistration())
    }

    @Test
    fun offlineStatePreservesTheLastGoodSnapshotAndItsTimestamp() {
        val saved = store.saveConfig(pc)
        val raw = ManaContractTest.SNAPSHOT
        store.recordSync(saved.pairingRevision, SyncOutcome(ManaJson.parseSnapshot(raw), raw, sourceLabel = "远程服务"))
        val stamp = store.lastSyncAt()
        val stale = raw.replace("running", "pc_offline").replace("10", "20")
        store.recordSync(saved.pairingRevision, SyncOutcome(ManaJson.parseSnapshot(stale), stale, sourceLabel = "电脑离线"))
        val snapshot = store.loadCachedSnapshot()!!
        assertTrue(snapshot.isOffline)
        assertEquals(10L, snapshot.generatedAt)
        assertEquals(stamp, store.lastSyncAt())
        assertEquals("电脑离线", store.lastSyncSource())
    }

    @Test
    fun uncertainUploadRetainsItsIdAndCreditsUntilConfirmed() {
        val config = store.saveConfig(pc)
        val edit = PendingCalibration(calibration)
        store.stage(config, edit)
        store.updatePending(config, edit.requestId, remove = false)
        val restarted = ConfigStore(prefs)
        val pending = restarted.pending(config)
        assertEquals("校准待核实", pending.calibrationStatus())
        assertEquals(edit.requestId, pending.single().requestId)
        assertTrue(pending.single().matches(restarted.loadCachedSnapshot()!!))
        assertFalse(pending.single().matches(ManaJson.parseSnapshot(ManaContractTest.SNAPSHOT)))
    }

    @Test
    fun calibrationSurvivesRestartAndOnlyItsOwnAcknowledgementClearsIt() {
        val local = store.loadConfig()
        val draft = PendingCalibration(calibration)
        store.stage(local, draft)
        val restarted = ConfigStore(prefs)
        val display = restarted.loadCachedSnapshot()!!
        assertEquals(55.5, display.quotas.single().remainingPercent, 0.0)
        assertEquals(23.5, display.credits.antigravityAiCredits.remainingAmount!!, 0.0)
        val bound = restarted.saveConfig(pc)
        assertEquals(draft, restarted.pending(bound).single())
        val newer = PendingCalibration(calibration.copy(remainingPercent = 31.0, aiCreditsRemaining = null))
        restarted.stage(bound, newer)
        restarted.updatePending(bound, draft.requestId, remove = true)
        val pending = restarted.pending(bound).single()
        assertEquals(23.5, pending.request.aiCreditsRemaining!!, 0.0)
        val another = restarted.saveConfig(pc.copy(primaryBaseUrl = "https://other.invalid"))
        assertTrue(restarted.pending(another).isEmpty())
        assertNull(restarted.loadCachedSnapshot())
        val back = restarted.saveConfig(pc)
        assertEquals(pending, restarted.pending(back).single())
        restarted.updatePending(back, newer.requestId, remove = true)
        assertTrue(restarted.pending(back).isEmpty())
    }

    // Exercise the real ConfigStore across instances without an Android device or mocking dependency.
    private fun memoryPreferences(): SharedPreferences {
        val values = mutableMapOf<String, Any?>()
        return Proxy.newProxyInstance(javaClass.classLoader, arrayOf(SharedPreferences::class.java)) { _, method, args ->
            val key = args?.firstOrNull() as? String
            when (method.name) {
                "edit" -> {
                    val changes = mutableMapOf<String, Any?>()
                    Proxy.newProxyInstance(javaClass.classLoader, arrayOf(SharedPreferences.Editor::class.java)) { editor, op, params ->
                        when (op.name) {
                            "apply", "commit" -> {
                                changes.forEach { (k, v) -> if (v == null) values.remove(k) else values[k] = v }
                                true
                            }
                            else -> {
                                check(op.name == "remove" || op.name.startsWith("put"))
                                changes[params[0] as String] = params.getOrNull(1)
                                editor
                            }
                        }
                    }
                }
                "contains" -> values.containsKey(key)
                else -> {
                    check(method.name.startsWith("get"))
                    values[key] ?: args[1]
                }
            }
        } as SharedPreferences
    }
}
