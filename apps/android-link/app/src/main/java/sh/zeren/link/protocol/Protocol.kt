package sh.zeren.link.protocol

import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest
import java.util.Base64

/** The wire protocol shared with the desktop (docs/phone-link.md). Pairing is v1, the connection is up to v2. */
object Protocol {
    const val VERSION = 1
    const val NEWEST = 2
    const val MODE_PAIR = 1
    const val MODE_RECONNECT = 2
    const val LINK_PREFIX = "zeren-link://v1/"
    const val MAX_NAME = 40
    val PROLOGUE_PAIR = "zeren-link/1/pair".toByteArray()
    val PROLOGUE_RECONNECT = "zeren-link/1/reconnect".toByteArray()
    private val SAS_LABEL = "zeren-link/1/sas".toByteArray()

    /** The six digits both screens show, derived from the whole handshake (same as the desktop's `sas`). */
    fun sas(handshakeHash: ByteArray): String {
        val d = MessageDigest.getInstance("SHA-256").digest(SAS_LABEL + handshakeHash)
        val n = (((d[0].toLong() and 0xff) shl 24) or ((d[1].toLong() and 0xff) shl 16) or ((d[2].toLong() and 0xff) shl 8) or (d[3].toLong() and 0xff)) % 1_000_000
        return "%03d %03d".format(n / 1000, n % 1000)
    }

    /** A device's id: the start of the SHA-256 of its public key, in hex. */
    fun fingerprint(key: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(key).take(8).joinToString("") { "%02x".format(it) }

    fun cleanName(raw: String): String {
        val name = raw.filter { !it.isISOControl() }.trim().take(MAX_NAME)
        return name.ifEmpty { "Phone" }
    }
}

data class Address(val host: String, val port: Int) {
    override fun toString() = if (host.contains(':')) "[$host]:$port" else "$host:$port"

    companion object {
        /** `1.2.3.4:5`, `[2001:db8::1]:5` or a host name; anything else is not an address. */
        fun parse(text: String): Address? {
            val t = text.trim()
            val (host, port) = if (t.startsWith("[")) {
                val end = t.indexOf("]:")
                if (end < 0) return null
                t.substring(1, end) to t.substring(end + 2)
            } else {
                val at = t.lastIndexOf(':')
                if (at <= 0 || t.indexOf(':') != at) return null
                t.substring(0, at) to t.substring(at + 1)
            }
            val number = port.toIntOrNull()?.takeIf { it in 1..65535 } ?: return null
            if (host.isEmpty() || host.any { it.isWhitespace() || it == '/' }) return null
            return Address(host, number)
        }
    }
}

enum class PairingProblem { NotAZerenCode, Incompatible, Expired, Malformed }

class PairingException(val problem: PairingProblem) : Exception(problem.name)

/** What the desktop's QR code holds. [parse] rejects anything this app should not act on, saying why. */
class PairingLink(
    val desktopName: String,
    val desktopKey: ByteArray,
    val secret: ByteArray,
    val addresses: List<Address>,
    val expires: Long,
) {
    companion object {
        fun parse(text: String, nowSeconds: Long): PairingLink {
            val t = text.trim()
            if (!t.startsWith("zeren-link://")) throw PairingException(PairingProblem.NotAZerenCode)
            if (!t.startsWith(Protocol.LINK_PREFIX)) throw PairingException(PairingProblem.Incompatible)
            val json = try {
                JSONObject(String(Base64.getUrlDecoder().decode(t.removePrefix(Protocol.LINK_PREFIX))))
            } catch (e: Exception) {
                throw PairingException(PairingProblem.Malformed)
            }
            if (json.optInt("v", -1) != Protocol.VERSION) throw PairingException(PairingProblem.Incompatible)
            val key = key(json.optString("k"))
            val secret = key(json.optString("p"))
            val list: JSONArray = json.optJSONArray("a") ?: JSONArray()
            val addresses = (0 until list.length()).mapNotNull { Address.parse(list.optString(it)) }
            if (addresses.isEmpty()) throw PairingException(PairingProblem.Malformed)
            val expires = json.optLong("e", 0)
            if (expires <= nowSeconds) throw PairingException(PairingProblem.Expired)
            return PairingLink(Protocol.cleanName(json.optString("n", "")).ifEmpty { "Computer" }, key, secret, addresses, expires)
        }

        private fun key(text: String): ByteArray = try {
            Base64.getUrlDecoder().decode(text).also { if (it.size != 32) throw PairingException(PairingProblem.Malformed) }
        } catch (e: IllegalArgumentException) {
            throw PairingException(PairingProblem.Malformed)
        }
    }
}
