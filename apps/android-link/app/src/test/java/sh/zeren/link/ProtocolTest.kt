package sh.zeren.link

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import sh.zeren.link.protocol.Address
import sh.zeren.link.protocol.PairingException
import sh.zeren.link.protocol.PairingLink
import sh.zeren.link.protocol.PairingProblem
import sh.zeren.link.protocol.Protocol
import java.util.Base64

class ProtocolTest {
    private fun link(v: Int = 1, expires: Long = 2_000, addresses: List<String> = listOf("192.168.1.20:41000", "[2001:db8::5]:41000"), key: ByteArray = ByteArray(32) { 1 }, secret: ByteArray = ByteArray(32) { 2 }): String {
        val json = JSONObject().put("v", v).put("n", "Desk").put("k", Base64.getUrlEncoder().withoutPadding().encodeToString(key))
            .put("p", Base64.getUrlEncoder().withoutPadding().encodeToString(secret)).put("a", JSONArray(addresses)).put("e", expires)
        return "zeren-link://v1/" + Base64.getUrlEncoder().withoutPadding().encodeToString(json.toString().toByteArray())
    }

    private fun problem(text: String, now: Long = 1_000) = assertThrows(PairingException::class.java) { PairingLink.parse(text, now) }.problem

    @Test fun aGoodCodeIsReadWithItsAddressesAndExpiry() {
        val parsed = PairingLink.parse(link(), 1_000)
        assertEquals("Desk", parsed.desktopName)
        assertEquals(listOf("192.168.1.20:41000", "[2001:db8::5]:41000"), parsed.addresses.map { it.toString() })
        assertEquals(2_000, parsed.expires)
        assertEquals(32, parsed.desktopKey.size)
    }

    @Test fun codesThatCannotBeUsedAreRejectedWithTheirReason() {
        assertEquals(PairingProblem.NotAZerenCode, problem("https://example.com"))
        assertEquals(PairingProblem.Incompatible, problem("zeren-link://v2/abcd"))
        assertEquals(PairingProblem.Incompatible, problem(link(v = 2)))
        assertEquals(PairingProblem.Expired, problem(link(expires = 999)))
        assertEquals(PairingProblem.Expired, problem(link(expires = 1_000), now = 1_000))
        assertEquals(PairingProblem.Malformed, problem("zeren-link://v1/!!!"))
        assertEquals(PairingProblem.Malformed, problem(link(key = ByteArray(5))))
        assertEquals(PairingProblem.Malformed, problem(link(addresses = listOf("nonsense", "host:99999"))))
    }

    @Test fun addressesParseHostsIpv4AndBracketedIpv6Only() {
        assertEquals("1.2.3.4:5", Address.parse(" 1.2.3.4:5 ").toString())
        assertEquals("[2001:db8::1]:80", Address.parse("[2001:db8::1]:80").toString())
        assertEquals("pc.local:4100", Address.parse("pc.local:4100").toString())
        for (bad in listOf("", "1.2.3.4", "1.2.3.4:0", "1.2.3.4:70000", "2001:db8::1:80", "a b:5", "[::1]5", "http://x:5")) assertNull(bad, Address.parse(bad))
    }

    @Test fun theVerificationCodeIsTheDesktopsDerivation() {
        // Computed independently from the documented formula (SHA-256 of the label and the hash, first four bytes mod 1e6).
        assertEquals("928 837", Protocol.sas(ByteArray(32)))
        assertEquals("308 963", Protocol.sas(ByteArray(32) { it.toByte() }))
    }

    @Test fun aDevicesIdIsTheStartOfTheHashOfItsKey() {
        assertEquals("ba7816bf8f01cfea", Protocol.fingerprint("abc".toByteArray()))
    }

    @Test fun namesAreCleanedAndNeverEmpty() {
        assertEquals("Pixel 9", Protocol.cleanName("  Pixel\u0007 9 "))
        assertEquals("Phone", Protocol.cleanName("   "))
        assertEquals(Protocol.MAX_NAME, Protocol.cleanName("x".repeat(100)).length)
    }
}
