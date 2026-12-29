package moe.mana.app

import moe.mana.app.model.DaemonSettings
import moe.mana.app.model.ManaJson
import moe.mana.app.model.ManualCalibrationRequest
import moe.mana.app.model.NtfyMode
import moe.mana.app.model.isSafeHttpsUrl
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ModelBoundaryTest {
    private val snapshot = """{"schema_version":1,"generated_at":123,"daemon":{"status":"running"},"quotas":[]}"""

    @Test
    fun emptyOrMalformedSnapshotsAndSettingsCannotReplaceValidData() {
        listOf(
            "{}", """{"ok":true}""", "$snapshot{}", snapshot.replace("version\":1", "version\":2"),
            snapshot.replace("123", "null"), snapshot.replace("\"running\"", "[]"),
            snapshot.replace("[]", "{}"), snapshot.replace("[]", "[null]"),
            snapshot.replace("[]", """[{"remaining_percent":"NaN"}]"""),
        ).forEach {
            assertThrows(IllegalArgumentException::class.java) { ManaJson.parseSnapshot(it) }
        }
        listOf("{}", """{"ntfy":{}}""", """{"rules":{}}""").forEach {
            assertThrows(IllegalArgumentException::class.java) { ManaJson.parseSettings(it) }
        }
    }

    @Test
    fun offlineUsesDaemonStateAndIgnoresIndividualStaleWindows() {
        listOf("waiting_for_pc", "pc_offline").forEach {
            assertTrue(ManaJson.parseSnapshot(snapshot.replace("running", it)).isOffline)
        }
        assertTrue(ManaJson.parseSnapshot(snapshot.replace("\"status\"", "\"stale\":true,\"status\"")).isOffline)
        val staleWindow = snapshot.replace("[]", """[{"stale":true,"remaining_percent":25}]""")
        assertFalse(ManaJson.parseSnapshot(staleWindow).isOffline)
    }

    @Test
    fun legacyRadarDefaultsRemainCompatibleWithV1AndMissingOptionalLists() {
        val legacy = JSONObject("""
            {
              "status":"ok", "updated_at":120,
              "sources":{"home":{"status":"ok","last_success_at":119},"speed":{"status":"error"}},
              "reset_ledger":[{"title":"重置","date":"12-29","url":"https://example.org/reset"}],
              "news":[{"title":"服务异常"},{"title":"新功能"}],
              "ratings":[{"model":"codex","score":8.8,"sample_count":2}],
              "speed":[{"model":"codex","tokens_per_second":33.2}],
              "future_version_field":true
            }
        """.trimIndent())
        for (meta in listOf(null, JSONObject.NULL, JSONObject(), JSONObject("""{"unknown":42}"""))) {
            val radar = ManaJson.parseSnapshot(JSONObject(snapshot).put("radar", legacy.put("source_meta", meta)).toString()).radar
            assertEquals(setOf("home", "speed"), radar.sources.map { it.name }.toSet())
            val home = radar.sources.single { it.name == "home" }
            assertEquals("home", home.displayName)
            assertEquals("community", home.tier)
            assertEquals("codex", home.provider)
            assertFalse(home.stale)
            assertEquals(0, home.itemCount)
            assertEquals(119L, home.lastSuccessAt)
            assertTrue(radar.incidents.isEmpty() && radar.tracks.isEmpty() && radar.serviceStatus.isEmpty())
            val entry = radar.resetLedger.single()
            assertTrue(entry.isHighImportance)
            assertEquals("codex", entry.provider)
            assertEquals("community", entry.verification)
            assertTrue(entry.reportedBy.isEmpty() && entry.evidenceUrls.isEmpty())
            assertFalse(entry.primaryVerified)
            assertNull(entry.publishedAtEpoch)
            assertEquals(listOf("high", "normal"), radar.news.map { it.importance })
            assertTrue(radar.news.all { it.provider == "codex" && it.independentEvidenceCount == 0 })
            assertEquals(10.0, radar.ratings.single().scale, 0.0)
            assertEquals("5m", radar.speed.single().window)
            assertEquals(0, radar.speed.single().samples)
            assertFalse(radar.speed.single().lowSample)
        }
    }

    @Test
    fun invalidRadarMeasurementsCannotProduceNonFiniteValuesOrWrapCounts() {
        val radar = ManaJson.parseSnapshot("""
            {
              "schema_version":1, "generated_at":123, "daemon":{"status":"running"}, "quotas":[],
              "radar":{
                "source_meta":{"one":{"item_count":-1,"name":null,"tier":null}},
                "tracks":[null,{"reported_by":[null,42,"","home","home"],"independent_evidence_count":-1}],
                "ratings":[
                  {"score":"NaN","scale":"Infinity","sample_count":4294967300},
                  {"score":"Infinity","scale":0,"sample_count":-3},
                  {"score":-4,"scale":"-Infinity","sample_count":"1.5"},
                  {"score":"invalid","scale":-3,"sample_count":"9223372036854775808"}
                ],
                "speed":[
                  {"tokens_per_second":"-Infinity","samples":-10,"devices":2147483648},
                  {"tokens_per_second":"NaN","samples":1.5,"devices":"invalid"},
                  {"tokens_per_second":-20,"samples":null,"devices":-1}
                ]
              }
            }
        """.trimIndent()).radar
        assertEquals(0, radar.sources.single().itemCount)
        assertEquals("one", radar.sources.single().displayName)
        assertEquals(listOf("home"), radar.tracks.single().reportedBy)
        assertEquals(0, radar.tracks.single().independentEvidenceCount)
        assertEquals(listOf(Int.MAX_VALUE, 0, 0, 0), radar.ratings.map { it.sampleCount })
        assertTrue(radar.ratings.all { it.score == 0.0 && it.scale == 10.0 })
        assertEquals(listOf(Int.MAX_VALUE, 0, 0), radar.speed.map { it.devices })
        assertTrue(radar.speed.all { it.tokensPerSecond == 0.0 && it.samples == 0 })
    }

    @Test
    fun radarLinksOnlyAllowBoundedHttpsUrlsWithoutCredentials() {
        val origin = "https://example.org/"
        assertTrue(isSafeHttpsUrl("HTTPS://example.org:443/incident/123"))
        assertTrue(isSafeHttpsUrl(origin.padEnd(2048, 'a')))
        listOf(
            "", "javascript:alert(1)", "http://example.org/", "https:///path", "//example.org/",
            "https://name:password@example.org/", "https://@example.org/", "https://bad host/",
            "https://example.org:99999/", "https://example.org\\@other.invalid/", "https://example.org/\n",
            "https://example.org/?next=other", "https://example.org/#fragment",
            origin.padEnd(2049, 'a'), origin + "中".repeat(700),
        ).forEach { assertFalse(it, isSafeHttpsUrl(it)) }
    }

    @Test
    fun repeatedIdsAndGeneratedIdsCannotDisplaceRealIds() {
        val raw = """
            {
              "schema_version":1, "generated_at":123, "daemon":{"status":"running"},
              "quotas":[
                {"id":"a","remaining_percent":10}, {"id":"a","remaining_percent":20},
                {"id":"a#2","remaining_percent":30}, {"id":"","remaining_percent":40},
                {"id":"q_3","remaining_percent":50}
              ],
              "credits":{"codex_reset_credits":{"items":[{"id":"b"},{"id":"b"},{"id":"b#2"}]}}
            }
        """.trimIndent()
        val parsed = ManaJson.parseSnapshot(raw)
        assertEquals(listOf("a", "a#3", "a#2", "q_3#2", "q_3"), parsed.quotas.map { it.id })
        assertEquals(listOf("b", "b#3", "b#2"), parsed.credits.codexResetCredits.items.map { it.id })
    }

    @Test
    fun optionalNumbersStayFiniteAndCalibrationRejectsNonFiniteValues() {
        val raw = """
            {
              "schema_version":1, "generated_at":123, "daemon":{"status":"running","poll_latency_seconds":"NaN"},
              "quotas":[{"duration_minutes":"Infinity","remaining_percent":120}],
              "credits":{"codex_credits":{"balance":"-Infinity"}},
              "radar":{"ratings":[{"score":"Infinity"}],"speed":[{"tokens_per_second":"NaN"}]}
            }
        """.trimIndent()
        val parsed = ManaJson.parseSnapshot(raw)
        assertNull(parsed.daemon.pollLatencySeconds)
        assertNull(parsed.credits.codexCredits.balance)
        assertTrue(parsed.quotas.single().durationMinutes.isFinite())
        assertEquals(100.0, parsed.quotas.single().remainingPercent, 0.0)
        assertTrue(parsed.radar.ratings.single().score.isFinite())
        assertTrue(parsed.radar.speed.single().tokensPerSecond.isFinite())
        val settings = ManaJson.parseSettings("""{"ntfy":{},"rules":{"quota_drop_step_percent":"Infinity"}}""")
        assertTrue(settings.quotaDropStepPercent.isFinite())
        assertThrows(IllegalArgumentException::class.java) {
            ManaJson.buildSettingsPatchJson(settings, settings.copy(quotaDropStepPercent = Double.NaN))
        }
        val request = ManualCalibrationRequest("bucket", "AI", "AI", 300, Double.POSITIVE_INFINITY, null)
        assertThrows(IllegalArgumentException::class.java) { ManaJson.buildManualCalibrationJson(request) }
        assertThrows(IllegalArgumentException::class.java) {
            ManaJson.buildManualCalibrationJson(request.copy(remainingPercent = 10.0, aiCreditsRemaining = Double.NaN))
        }
    }

    @Test
    fun ntfyKeepsBusinessIdAndLatestTransportTimestamp() {
        val events = ManaJson.parseNtfyNdjson("""
            {"event":"message","time":1,"id":"m1","event_id":"evt_01"}
            {"event":"message","time":3,"id":"m2","event_id":"evt_01"}
            {"event":"message","time":2,"id":"m3","event_id":null}
            {"event":"message","time":1,"id":"m4","event_id":"null"}
        """.trimIndent())
        assertEquals(listOf("evt_01", "ntfy:m3", "ntfy:m4"), events.map { it.eventId })
        assertEquals(3L, events.first().createdAt)
        val anonymous = ManaJson.parseNtfyNdjson("""
            {"event":"message","time":4,"title":"Aa"}
            {"event":"message","time":4,"title":"BB"}
        """.trimIndent())
        assertEquals(2, anonymous.size)
    }

    @Test
    fun settingsPatchOnlySendsChangedWritableFields() {
        val before = DaemonSettings()
        val readOnly = before.copy(ntfyTopicConfigured = true)
        assertEquals("{}", ManaJson.buildSettingsPatchJson(before, readOnly))
        val mode = JSONObject(ManaJson.buildSettingsPatchJson(before, before.copy(ntfyMode = NtfyMode.ALWAYS)))
        assertFalse(mode.has("rules"))
        assertEquals(1, mode.getJSONObject("ntfy").length())
        assertEquals("always", mode.getJSONObject("ntfy").getString("mode"))
        val after = before.copy(quietHours = before.quietHours.copy(start = "23:30"), excludedWindows = emptyList())
        val patch = JSONObject(ManaJson.buildSettingsPatchJson(before, after))
        assertFalse(patch.has("ntfy"))
        val rules = patch.getJSONObject("rules")
        assertEquals(2, rules.length())
        assertEquals(0, rules.getJSONArray("excluded_windows").length())
        val quiet = rules.getJSONObject("quiet_hours")
        assertEquals(1, quiet.length())
        assertEquals("23:30", quiet.getString("start"))
    }
}
