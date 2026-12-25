package moe.mana.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class PairingTest {
    private val base = "manamoe://pair?v=1&lan=http%3A%2F%2F192.0.2.5%3A18745"
    private val valid = "$base&token=secret"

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
        assertEquals("http://192.0.2.5:18745", parsed.lan)
        assertEquals("https://example.org/api", parsed.remote)
        assertEquals("a+b=&%2B", parsed.token)
        assertEquals("家 PC", parsed.name)
        assertFalse(parsed.toString().contains(parsed.token))
    }

    @Test
    fun acceptsMissingOrEmptyRemoteAndName() {
        val expected = Pairing("http://192.0.2.5:18745", "", "secret", "")
        assertEquals(expected, Pairing.parse(valid))
        assertEquals(expected, Pairing.parse("$valid&remote=&name="))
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
