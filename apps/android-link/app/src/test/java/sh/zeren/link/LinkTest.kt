package sh.zeren.link

import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import sh.zeren.link.crypto.KeyPair
import sh.zeren.link.data.Desktop
import sh.zeren.link.fake.FakeDesktop
import sh.zeren.link.net.Connection
import sh.zeren.link.net.LinkException
import sh.zeren.link.net.Pairing
import sh.zeren.link.net.Problem
import sh.zeren.link.protocol.Address
import sh.zeren.link.protocol.PairingLink
import sh.zeren.link.protocol.Protocol
import java.util.Base64
import java.util.concurrent.CompletableFuture
import org.json.JSONArray

/** The phone side against a desktop that follows docs/phone-link.md: pairing, verification, reconnect, revocation. */
class LinkTest {
    private val desktop = FakeDesktop()

    @After fun stop() = desktop.close()

    private fun linkFor(secret: ByteArray, port: Int = desktop.port, expires: Long = 5_000): PairingLink {
        val enc = Base64.getUrlEncoder().withoutPadding()
        val json = JSONObject().put("v", 1).put("n", "Test desktop").put("k", enc.encodeToString(desktop.key.publicKey))
            .put("p", enc.encodeToString(secret)).put("a", JSONArray(listOf("127.0.0.1:$port"))).put("e", expires)
        return PairingLink.parse("zeren-link://v1/" + enc.encodeToString(json.toString().toByteArray()), 1_000)
    }

    private fun <T> run(block: suspend () -> T): T = runBlocking { withTimeout(20_000) { block() } }

    private fun paired(): Desktop = run {
        val v = Pairing.begin(linkFor(desktop.openPairing()), "Pixel 9")
        v.confirm(true, 1_700_000_000)
    }

    @Test fun bothScreensShowTheSameCodeAndOnlyThenThePhoneIsTrusted() {
        val secret = desktop.openPairing()
        val linked = run {
            val v = Pairing.begin(linkFor(secret), "Pixel 9")
            assertEquals("the phone and the computer derive the same digits", desktop.code.get(5, java.util.concurrent.TimeUnit.SECONDS), v.code)
            assertTrue("nothing is trusted before both confirm", desktop.trusted.isEmpty())
            v.confirm(true, 1_700_000_000)
        }
        assertEquals("Test desktop", linked.name)
        assertEquals(listOf(Protocol.fingerprint(linked.publicKey)), desktop.trusted.toList())
        assertEquals(Protocol.fingerprint(desktop.key.publicKey), linked.id)
    }

    @Test fun aWrongSecretIsRefusedAndNothingIsTrusted() {
        desktop.openPairing()
        val failure = assertThrows(LinkException::class.java) { run { Pairing.begin(linkFor(ByteArray(32) { 9 }), "Pixel 9") } }
        assertEquals(Problem.Refused, failure.problem)
        assertTrue(desktop.trusted.isEmpty())
    }

    @Test fun anUnusedPortIsReportedAsUnreachableNotAsAHang() {
        val dead = java.net.ServerSocket(0).use { it.localPort }
        val failure = assertThrows(LinkException::class.java) { run { Pairing.begin(linkFor(ByteArray(32), dead), "Pixel 9") } }
        assertEquals(Problem.Unreachable, failure.problem)
    }

    @Test fun differingCodesLinkNothingOnEitherSide() {
        desktop.decision = CompletableFuture.completedFuture(false)
        val failure = assertThrows(LinkException::class.java) { run { Pairing.begin(linkFor(desktop.openPairing()), "Pixel 9").confirm(true, 1) } }
        assertEquals(Problem.Declined, failure.problem)
        assertTrue(desktop.trusted.isEmpty())

        val phoneSaysNo = assertThrows(LinkException::class.java) { run { Pairing.begin(linkFor(desktop.openPairing()), "Pixel 9").confirm(false, 1) } }
        assertEquals(Problem.Declined, phoneSaysNo.problem)
        assertTrue(desktop.trusted.isEmpty())
    }

    @Test fun aLinkedPhoneReconnectsAndSpeaksVersionTwo() {
        val linked = paired()
        run {
            val c = Connection.open(linked)
            assertEquals(2, c.protocol)
            assertEquals(setOf("sessions", "history", "send"), c.features)
            assertEquals("Test desktop", c.desktopName)
            c.ping()
            val sessions = c.call(JSONObject().put("type", "sessions"))
            assertEquals(2, sessions.getJSONArray("sessions").length())
            c.close()
        }
    }

    @Test fun anOlderDesktopStillConnectsButOffersNothingToAsk() {
        desktop.maxProtocol = 1
        val linked = paired()
        run {
            val c = Connection.open(linked)
            assertEquals(1, c.protocol)
            assertTrue(c.features.isEmpty())
            val failure = assertThrows(LinkException::class.java) { runBlocking { c.call(JSONObject().put("type", "sessions")) } }
            assertEquals("unsupported", failure.code)
            c.close()
        }
    }

    @Test fun aPhoneTheComputerRemovedIsToldItIsUnlinked() {
        val linked = paired()
        desktop.revokeAll()
        val failure = assertThrows(LinkException::class.java) { run { Connection.open(linked) } }
        assertEquals(Problem.Unlinked, failure.problem)
    }

    @Test fun aPhoneThatIsRemovedWhileConnectedHearsAboutItOnTheNextRequest() {
        val linked = paired()
        val c = run { Connection.open(linked) }
        desktop.revokeAll()
        val failure = assertThrows(LinkException::class.java) { run { c.call(JSONObject().put("type", "sessions")) } }
        assertEquals(Problem.Unlinked, failure.problem)
        assertFalse(c.alive)
    }

    @Test fun unlinkingFromThePhoneRemovesItOnTheComputerToo() {
        val linked = paired()
        run { Connection.open(linked).unlink() }
        assertTrue(desktop.trusted.isEmpty())
    }

    @Test fun aSendIsDeliveredOnceEvenWhenRepeated() {
        val linked = paired()
        run {
            val c = Connection.open(linked)
            val send = { JSONObject().put("type", "send").put("chat", "a").put("cid", "c-1").put("text", "go on") }
            assertFalse(c.call(send()).optBoolean("duplicate"))
            assertTrue(c.call(send()).optBoolean("duplicate"))
            c.close()
        }
        assertEquals(1, desktop.delivered.size)
    }

    @Test fun theKeyOnThePhoneIsTheOneTheComputerTrusted() {
        val linked = paired()
        assertNotNull(linked.privateKey)
        assertEquals(Protocol.fingerprint(KeyPair.fromPrivate(linked.privateKey).publicKey), desktop.trusted.single())
        assertEquals(listOf(Address("127.0.0.1", desktop.port)), linked.addresses)
    }
}
