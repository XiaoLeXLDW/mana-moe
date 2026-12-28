package moe.mana.app

import moe.mana.app.model.LocalAppConfig
import moe.mana.app.ui.PairingDialog
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class PairingTest {
    private val base = "manamoe://pair?v=1&lan=http%3A%2F%2F192.168.0.5%3A18745"
    private val valid = "$base&token=secret"
    private val v2Base = base.replace("v=1", "v=2")
    private val code = "pairing-secret-1"
    private val v2 = "$v2Base&code=$code"

    private fun reject(link: String) {
        val error = assertThrows(IllegalArgumentException::class.java) { Pairing.parse(link) }
        assertTrue(error.message.orEmpty().any { it in '\u4e00'..'\u9fff' })
        assertFalse(error.message.orEmpty().contains("secret"))
    }

    @Test
    fun decodesEachFieldOnceAndTrimsName() {
        val parsed = Pairing.parse(
            "$base&remote=https%3A%2F%2Fexample.org%2Fapi&token=a%2Bb%3D%26%252B&name=+%E5%AE%B6+PC%20",
        )
        assertEquals("http://192.168.0.5:18745", parsed.lan)
        assertEquals("https://example.org/api", parsed.remote)
        assertEquals("a+b=&%2B", parsed.token)
        assertEquals("家 PC", parsed.name)
        assertFalse(parsed.toString().contains(parsed.token))
    }

    @Test
    fun acceptsMissingOrEmptyRemoteAndName() {
        val expected = Pairing("http://192.168.0.5:18745", "", "secret", "")
        assertEquals(expected, Pairing.parse(valid))
        assertEquals(expected, Pairing.parse("$valid&remote=&name="))
        assertFalse(expected.isOneTimeCode)
    }

    @Test
    fun decodesOneTimeCodeOnceAndRedactsBothCredentials() {
        val parsed = Pairing.parse(
            "$v2%2B%3D%26%252B&remote=https%3A%2F%2F127.0.0.1%2Fapi&exp=1795590000&name=+%E5%AE%B6+PC%20",
        )
        assertTrue(parsed.isOneTimeCode)
        assertEquals(2, parsed.version)
        assertEquals("http://192.168.0.5:18745", parsed.lan)
        assertEquals("https://127.0.0.1/api", parsed.remote)
        assertEquals("", parsed.token)
        assertEquals("$code+=&%2B", parsed.code)
        assertEquals(1795590000L, parsed.expiresAt)
        assertEquals("家 PC", parsed.name)
        val diagnostic = parsed.copy(token = "bearer-value").toString()
        assertFalse(diagnostic.contains(code))
        assertFalse(diagnostic.contains("bearer-value"))
    }

    @Test
    fun allowsOptionalFieldsAndChecksOneTimeCodeLinkAddressesAndName() {
        val expected = Pairing("http://192.168.0.5:18745", "", "", "", version = 2, code = code)
        assertEquals(expected, Pairing.parse(v2))
        assertEquals(expected, Pairing.parse("$v2&name=&remote="))
        assertEquals(0L, expected.expiresAt)
        assertFalse(expected.copy(code = "").isOneTimeCode)
        reject("manamoe://pair?v=2&code=$code")
        reject(v2.replace("18745", "65536"))
        reject("$v2&remote=http://192.168.0.5")
        reject("$v2&name=${"家".repeat(65)}")
    }

    @Test
    fun rejectsMixedVersionsAndDuplicateOrUnknownParameters() {
        listOf("code=", "code=$code", "exp=", "exp=1").forEach { reject("$valid&$it") }
        listOf("token=", "token=secret", "code=$code", "exp=1&exp=2", "v=2", "other=value").forEach {
            reject("$v2&$it")
        }
        reject(v2.replace("v=2", "v=3"))
        reject(v2.replace("v=2", "v=02"))
    }

    @Test
    fun enforcesOneTimeCodeLengthAndCharacterRules() {
        reject(v2Base)
        reject("$v2Base&code=")
        reject("$v2Base&code=${code.dropLast(1)}")
        val longest = "a".repeat(512)
        assertEquals(longest, Pairing.parse("$v2Base&code=$longest").code)
        reject("$v2Base&code=${longest}a")
        val symbol = "\uD83D\uDE00"
        reject("$v2Base&code=${symbol.repeat(15)}")
        assertEquals(symbol.repeat(512), Pairing.parse("$v2Base&code=${symbol.repeat(512)}").code)
        listOf("+", "%20", "%C2%A0", "%00", "%0D", "%E2%80%8B", "%EF%BF%BD", "%FF", "%ZZ").forEach {
            reject("$v2$it")
        }
        listOf(" ", "\n", "\u200B", "\uFFFD", "\uDB40\uDC01", "\uD800").forEach {
            val error = assertThrows(IllegalArgumentException::class.java) { Pairing.validateCode(code + it) }
            assertFalse(error.message.orEmpty().contains(code))
        }
    }

    @Test
    fun acceptsOnlyPositiveUnixSecondsWithinLongRange() {
        assertEquals(1L, Pairing.parse("$v2&exp=1").expiresAt)
        assertEquals(1L, Pairing.parse("$v2&exp=01").expiresAt)
        assertEquals(Long.MAX_VALUE, Pairing.parse("$v2&exp=${Long.MAX_VALUE}").expiresAt)
        listOf("", "0", "-1", "%2B1", "1.0", "1e3", "1%20", "１", "9223372036854775808").forEach {
            reject("$v2&exp=$it")
        }
    }

    @Test
    fun reviewAllowsThirtySecondsOfClockSkewAndKeepsRelayPairingOffCleartext() {
        val now = 1_795_590_000L
        val review = PairingDialog.Review(Pairing.parse("$v2&exp=$now"))
        assertFalse(review.isExpired(now + 30L))
        assertTrue(review.isExpired(now + 31L))
        assertFalse(PairingDialog.Review(Pairing.parse(v2)).isExpired(now))
        assertFalse(PairingDialog.Review(Pairing.parse("$v2&exp=${Long.MAX_VALUE}")).isExpired(now))
        val relay = PairingDialog.Review(Pairing.parse("$v2&remote=https://relay.invalid"))
        val config = LocalAppConfig()
        assertTrue(review.applyTo(config, "new-token").allowCleartextLan)
        assertFalse(relay.applyTo(config, "new-token").allowCleartextLan)
    }

    @Test
    fun checksSchemeAuthorityVersionAndParameters() {
        reject(valid.replace("manamoe", "https"))
        reject(valid.replace("pair", "other"))
        reject(valid.replace("pair", "user@pair"))
        reject(valid.replace("pair", "pair/extra"))
        reject(valid.replace("v=1&", ""))
        reject(valid.replace("v=1", "v=2"))
        reject("$valid#fragment")
        reject("$valid&token=second")
        reject("$valid&other=unknown")
        reject("$valid&name=%ZZ")
        reject("$valid&name=%FF")
    }

    @Test
    fun requiresLanAndChecksBothAddresses() {
        reject("manamoe://pair?v=1&token=secret")
        listOf("javascript:alert(1)", "file:///tmp", "http:///path", "http://host:65536",
            "https://user@host", "https://host%23frag", "https://host%3Fq=x", "http://host%0D%0A").forEach {
            reject("manamoe://pair?v=1&token=secret&lan=$it")
            reject("$valid&remote=$it")
        }
    }

    @Test
    fun cleartextIsLimitedToLoopbackOrPrivateLanLiterals() {
        listOf("localhost", "127.0.0.1", "127.1.2.3", "[::1]", "[0:0:0:0:0:0:0:1]").forEach {
            assertTrue(it, Pairing.isLoopback("http://$it:18745"))
            assertTrue(it, Pairing.isValidUrl("http://$it"))
        }
        listOf("10.0.0.1", "172.16.0.1", "172.31.255.254", "192.168.0.5", "[fd00::1]").forEach {
            val url = "http://$it:18745"
            assertFalse(it, Pairing.isLoopback(url))
            assertFalse(it, Pairing.isValidUrl(url))
            assertTrue(it, Pairing.isValidUrl(url, lan = true))
        }
        listOf("localhost.example.org", "pc.local", "172.15.0.1", "172.32.0.1", "192.0.2.5",
            "010.0.0.1", "127.1", "127.0.0.1.example.org", "[2001:db8::1]").forEach {
            assertFalse(it, Pairing.isValidUrl("http://$it", lan = true))
        }
        reject(valid.replace("192.168.0.5", "192.0.2.5"))
        reject("$valid&remote=http://192.168.0.5")
    }

    @Test
    fun manualConfigurationUsesTheSameAddressRulesAndAllowsDisconnectedProfiles() {
        Pairing.validateConfig(LocalAppConfig())
        val config = LocalAppConfig(
            primaryBaseUrl = " https://relay.example.org/proxy/ ",
            lanBaseUrl = "http://192.168.0.5",
            ntfyTopicUrl = "http://localhost/topic",
        )
        assertFalse(config.allowCleartextLan)
        Pairing.validateConfig(config)
        listOf(
            config.copy(primaryBaseUrl = "http://relay.example.org"),
            config.copy(lanBaseUrl = "http://pc.local"),
            config.copy(ntfyTopicUrl = "http://192.168.0.5/topic"),
            config.copy(ntfyTopicUrl = "https://user:secret@example.org/topic"),
            config.copy(primaryBaseUrl = "https://relay.example.org?token=secret"),
            config.copy(lanBaseUrl = "https://pc.local/#secret"),
            config.copy(bearerToken = "secret\nvalue"),
            config.copy(ntfyToken = "secret\rvalue"),
        ).forEach {
            val error = assertThrows(IllegalArgumentException::class.java) { Pairing.validateConfig(it) }
            assertFalse(error.message.orEmpty().contains("secret"))
        }
    }

    @Test
    fun rejectsMissingEmptyAndUnsafeTokens() {
        reject(base)
        reject("$base&token=")
        listOf("+", "%20", "%09", "%0D", "%0A", "%0D%0A", "\r\n", "%00", "%C2%A0").forEach {
            reject("$valid${it}value")
        }
    }

    @Test
    fun enforcesTokenAndNameLimits() {
        val token = "a".repeat(512)
        val name = "家".repeat(64)
        assertEquals(token, Pairing.parse("$base&token=$token").token)
        assertEquals(name, Pairing.parse("$valid&name=$name").name)
        reject("$base&token=${token}a")
        reject("$valid&name=${name}a")
    }
}
