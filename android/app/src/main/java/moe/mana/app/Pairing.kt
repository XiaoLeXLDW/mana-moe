package moe.mana.app

import moe.mana.app.model.LocalAppConfig
import java.net.URI
import java.net.URISyntaxException
import java.net.URLDecoder

data class Pairing(
    val lan: String,
    val remote: String,
    val token: String,
    val name: String,
    val version: Int = 1,
    val code: String = "",
    val expiresAt: Long = 0L,
) {
    val isOneTimeCode: Boolean get() = version == 2 && code.isNotEmpty()

    override fun toString() =
        "Pairing(lan=$lan, remote=$remote, token=••••, name=$name, version=$version, code=••••, expiresAt=$expiresAt)"

    companion object {
        private val fields = setOf("v", "lan", "remote", "token", "name", "code", "exp")

        fun parse(raw: String): Pairing {
            val link = requireNotNull(uri(raw)) { "配对链接格式不正确" }
            require(link.scheme == "manamoe" && link.rawAuthority == "pair" &&
                link.rawPath.isNullOrEmpty() && link.rawFragment == null
            ) { "请使用有效的 Mana Moe 配对链接" }

            // Split before decoding so escaped '&' and '=' stay inside their value.
            val params = mutableMapOf<String, String>()
            for (part in link.rawQuery.orEmpty().split('&')) {
                val key = part.substringBefore('=')
                require('=' in part && key in fields && key !in params) { "配对链接包含无效或重复的参数" }
                val value = URLDecoder.decode(part.substringAfter('='), "UTF-8")
                require(value.none(::unsafeChar)) {
                    "配对链接含有非法字符"
                }
                params[key] = value
            }
            val lan = params["lan"].orEmpty()
            val remote = params["remote"].orEmpty()
            validateBaseUrl(lan, "局域网地址", lan = true)
            if (remote.isNotEmpty()) validateBaseUrl(remote, "远程地址")
            val name = params["name"].orEmpty().trim()
            require(name.codePointCount(0, name.length) <= 64) { "电脑名称不能超过 64 个字符" }
            return when (params["v"]) {
                "1" -> {
                    require("code" !in params && "exp" !in params) { "旧版配对链接不能包含配对码或过期时间" }
                    val token = params["token"].orEmpty()
                    validateToken(token)
                    Pairing(lan, remote, token, name)
                }
                "2" -> {
                    require("token" !in params) { "一次性配对链接不能包含令牌" }
                    val code = params["code"].orEmpty()
                    validateCode(code)
                    val expiresAt = params["exp"]?.let { value ->
                        val seconds = value.toLongOrNull()
                        require(seconds != null && seconds > 0L && value.all { it in '0'..'9' }) {
                            "配对码过期时间无效"
                        }
                        seconds
                    } ?: 0L
                    Pairing(lan, remote, "", name, version = 2, code = code, expiresAt = expiresAt)
                }
                else -> throw IllegalArgumentException("不支持此配对链接版本")
            }
        }

        fun validateConfig(config: LocalAppConfig) {
            config.lanBaseUrl.trim().takeIf { it.isNotEmpty() }?.let { validateBaseUrl(it, "局域网地址", lan = true) }
            config.primaryBaseUrl.trim().takeIf { it.isNotEmpty() }?.let { validateBaseUrl(it, "远程地址") }
            config.ntfyTopicUrl.trim().takeIf { it.isNotEmpty() }?.let { validateBaseUrl(it, "ntfy 地址") }
            if (config.bearerToken.isNotEmpty()) validateToken(config.bearerToken)
            require(config.ntfyToken.none { it.isWhitespace() || unsafeChar(it) }) { "ntfy 令牌不能包含空白或非法字符" }
        }

        private fun unsafeChar(c: Char) = c.isISOControl() || c == '\uFFFD' || c.category == CharCategory.FORMAT

        internal fun validateToken(token: String) {
            require(token.length in 1..512 && token.none { it.isWhitespace() || unsafeChar(it) }) {
                "配对令牌不能为空、包含空白或非法字符，或超过 512 个字符"
            }
        }

        internal fun validateCode(code: String) {
            require(code.codePointCount(0, code.length) in 16..512 && code.codePoints().noneMatch(::unsafeCodeChar)) {
                "一次性配对码长度应为 16 至 512 个字符，且不能包含空白或非法字符"
            }
        }

        private fun unsafeCodeChar(point: Int): Boolean {
            if (Character.isSupplementaryCodePoint(point)) return Character.getType(point) == Character.FORMAT.toInt()
            val c = point.toChar()
            return c.isSurrogate() || c.isWhitespace() || unsafeChar(c)
        }

        private fun validateBaseUrl(value: String, label: String, lan: Boolean = false) {
            require(isValidUrl(value, lan)) {
                val allowed = if (lan) "私网 IP 或回环地址" else "回环地址"
                "${label}无效，请使用不含用户信息、查询和片段的 HTTPS 地址，HTTP 仅允许$allowed"
            }
        }

        fun isValidUrl(value: String, lan: Boolean = false): Boolean {
            val url = baseUrl(value) ?: return false
            return url.scheme.equals("https", true) || url.isLocalAddress(lan)
        }

        fun isLoopback(value: String): Boolean = baseUrl(value)?.isLocalAddress(lan = false) == true

        private fun baseUrl(value: String): URI? = uri(value)?.takeIf {
            (it.scheme.equals("http", true) || it.scheme.equals("https", true)) &&
                !it.host.isNullOrEmpty() && it.rawUserInfo == null && !it.rawAuthority.endsWith(':') &&
                '%' !in it.rawAuthority && (it.port == -1 || it.port in 1..65535) &&
                it.rawQuery == null && it.rawFragment == null && it.path.none(::unsafeChar)
        }

        // URI has checked the IPv6 syntax. Never resolve hostnames to grant cleartext access.
        private fun URI.isLocalAddress(lan: Boolean): Boolean {
            val name = host.removeSurrounding("[", "]")
            if (name.equals("localhost", ignoreCase = true)) return true
            if (':' in name) {
                val prefix = name.substringBefore(':').toIntOrNull(16)
                return name.trimStart('0', ':') == "1" || (lan && prefix != null && prefix in 0xfc00..0xfdff)
            }
            val octets = name.split('.', limit = 5)
            if (octets.size != 4) return false
            val (first, second) = octets.map {
                val number = it.toIntOrNull() ?: return false
                if (number !in 0..255 || it != number.toString()) return false
                number
            }
            return first == 127 || lan && (first == 10 || first == 172 && second in 16..31 ||
                first == 192 && second == 168)
        }

        private fun uri(value: String): URI? = try {
            URI(value)
        } catch (_: URISyntaxException) {
            // URI exceptions include the original input, which can contain the bearer token or pairing code.
            null
        }
    }
}
