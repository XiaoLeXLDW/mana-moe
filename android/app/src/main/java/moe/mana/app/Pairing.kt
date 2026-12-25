package moe.mana.app

import java.net.URI
import java.net.URISyntaxException
import java.net.URLDecoder

data class Pairing(
    val lan: String,
    val remote: String,
    val token: String,
    val name: String,
) {
    override fun toString() = "Pairing(lan=$lan, remote=$remote, token=••••, name=$name)"

    companion object {
        private val fields = setOf("v", "lan", "remote", "token", "name")

        fun parse(raw: String): Pairing {
            val link = uri(raw, "配对链接格式不正确")
            require(link.scheme == "manamoe" && link.rawAuthority == "pair" &&
                link.rawPath.isNullOrEmpty() && link.rawFragment == null
            ) { "请使用有效的 Mana Moe 配对链接" }

            // Split before decoding so escaped '&' and '=' stay inside their value.
            val params = mutableMapOf<String, String>()
            for (part in link.rawQuery.orEmpty().split('&')) {
                val key = part.substringBefore('=')
                require('=' in part && key in fields && key !in params) { "配对链接包含无效或重复的参数" }
                val value = URLDecoder.decode(part.substringAfter('='), "UTF-8")
                require(value.none { it.isISOControl() || it == '\uFFFD' || it.category == CharCategory.FORMAT }) {
                    "配对链接含有非法字符"
                }
                params[key] = value
            }
            require(params["v"] == "1") { "不支持此配对链接版本" }
            val token = params["token"].orEmpty()
            require(token.length in 1..512 && token.none { it.isWhitespace() }) {
                "配对令牌不能为空、包含空白字符或超过 512 个字符"
            }
            val lan = params["lan"].orEmpty()
            val remote = params["remote"].orEmpty()
            validateBaseUrl(lan, "局域网地址")
            if (remote.isNotEmpty()) validateBaseUrl(remote, "远程地址")
            val name = params["name"].orEmpty().trim()
            require(name.codePointCount(0, name.length) <= 64) { "电脑名称不能超过 64 个字符" }
            return Pairing(lan, remote, token, name)
        }

        private fun validateBaseUrl(value: String, label: String) {
            val error = "${label}无效，请使用包含主机名的 HTTP 或 HTTPS 基础地址"
            val url = uri(value, error)
            require((url.scheme.equals("http", true) || url.scheme.equals("https", true)) &&
                !url.host.isNullOrEmpty() && url.rawUserInfo == null && !url.rawAuthority.orEmpty().endsWith(':') &&
                (url.port == -1 || url.port in 1..65535) && url.rawQuery == null && url.rawFragment == null
            ) { error }
        }

        private fun uri(value: String, error: String): URI = try {
            URI(value)
        } catch (_: URISyntaxException) {
            // URI exceptions include the original input, which can contain the bearer token.
            throw IllegalArgumentException(error)
        }
    }
}
