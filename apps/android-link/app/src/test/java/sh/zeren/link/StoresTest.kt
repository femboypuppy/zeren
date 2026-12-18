package sh.zeren.link

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import sh.zeren.link.data.Copy
import sh.zeren.link.data.Desktop
import sh.zeren.link.data.DeviceStore
import sh.zeren.link.data.Organize
import sh.zeren.link.data.Outbox
import sh.zeren.link.data.PlainSealer
import sh.zeren.link.data.Prefs
import sh.zeren.link.data.SecureFile
import sh.zeren.link.data.Sealer
import sh.zeren.link.data.SendState
import sh.zeren.link.data.ThemeChoice
import sh.zeren.link.protocol.Address
import java.io.File

class StoresTest {
    @get:Rule val tmp = TemporaryFolder()

    /** A sealer that visibly scrambles, so a test can tell sealed bytes from plain ones. */
    private val xor = object : Sealer {
        override fun seal(plain: ByteArray) = ByteArray(plain.size) { (plain[it].toInt() xor 0x5a).toByte() }
        override fun open(sealed: ByteArray) = seal(sealed)
    }

    private fun desktop(id: String = "d1") = Desktop(id, "Desk", ByteArray(32) { 1 }, ByteArray(32) { 2 }, ByteArray(32) { 3 }, listOf(Address("1.2.3.4", 5)), emptyList(), 10, null)

    @Test fun linkedComputersAreKeptSealedAndReadBackIntact() {
        val file = File(tmp.root, "devices.bin")
        val store = DeviceStore(SecureFile(file, xor))
        store.add(desktop())
        assertFalse("the file is not plain JSON", String(file.readBytes()).contains("Desk"))
        val again = DeviceStore(SecureFile(file, xor)).active()!!
        assertEquals("Desk", again.name)
        assertEquals(listOf(Address("1.2.3.4", 5)), again.addresses)
        assertEquals(32, again.privateKey.size)
    }

    @Test fun anUnreadableLinkFileIsNeverOverwrittenUntilThePersonRemovesIt() {
        val file = File(tmp.root, "devices.bin").also { it.writeBytes(byteArrayOf(1, 2, 3)) }
        val store = DeviceStore(SecureFile(file, xor))
        assertNull(store.active())
        assertTrue(store.unreadable)
        runCatching { store.add(desktop()) }
        assertEquals(listOf<Byte>(1, 2, 3), file.readBytes().toList())
        store.remove("x")
        assertFalse(store.unreadable)
        store.add(desktop())
        assertEquals("d1", store.active()!!.id)
    }

    @Test fun addressesCanBeAddedAndTheLastWorkingOneIsTriedFirst() {
        val store = DeviceStore(SecureFile(File(tmp.root, "d.bin"), PlainSealer))
        store.add(desktop())
        store.update("d1") { it.copy(manual = listOf(Address("203.0.113.5", 4100))) }
        assertEquals(listOf("1.2.3.4:5", "203.0.113.5:4100"), store.active()!!.reachable.map { it.toString() })
    }

    @Test fun preferencesDefaultToActivityAndAreRemembered() {
        val values = Prefs.Memory()
        assertEquals(Organize.Activity, Prefs(values).organize)
        Prefs(values).organize = Organize.Project
        assertEquals("a new Prefs on the same storage sees it, as after a restart", Organize.Project, Prefs(values).organize)
        assertEquals(ThemeChoice.System, Prefs(values).theme)
        assertTrue("a saved copy is on unless turned off", Prefs(values).keepCopy)
        Prefs(values).keepCopy = false
        assertFalse(Prefs(values).keepCopy)
    }

    @Test fun aMessageIsKeptUntilDeliveredAndANewSendGetsItsOwnId() {
        var now = 1_000L
        val file = SecureFile(File(tmp.root, "o.bin"), xor)
        val outbox = Outbox(file, { now })
        val a = outbox.enqueue("chat", "  hello ", "m1")
        val b = outbox.enqueue("chat", "hello", "m1")
        assertEquals("hello", a.text)
        assertTrue("the same words written twice are two messages, each with its own id", a.cid != b.cid)
        outbox.mark(a.cid, SendState.Sending)
        val restarted = Outbox(file, { now })
        assertEquals("what was in flight when the app stopped waits and is sent again by id", SendState.Waiting, restarted.forChat("chat").first { it.cid == a.cid }.state)
        assertEquals(listOf(a.cid, b.cid), restarted.due().map { it.cid })
        restarted.mark(a.cid, SendState.Sent)
        assertEquals(listOf(b.cid), restarted.due().map { it.cid })
    }

    @Test fun aMessageThatWaitedADayIsNotSentSurprisinglyLate() {
        var now = 1_000L
        val outbox = Outbox(SecureFile(File(tmp.root, "o.bin"), PlainSealer), { now })
        val m = outbox.enqueue("chat", "old", null)
        now += Outbox.EXPIRES_SECONDS + 1
        assertTrue(outbox.due().isEmpty())
        val failed = outbox.forChat("chat").single()
        assertEquals(SendState.Failed, failed.state)
        assertEquals("expired", failed.error)
        assertEquals(m.cid, failed.cid)
    }

    @Test fun theSavedCopyKeepsTheNewestConversationsOnlyAndCanBeCleared() {
        val file = File(tmp.root, "c.bin")
        val copy = Copy(SecureFile(file, xor))
        copy.saveSessions(JSONObject().put("sessions", org.json.JSONArray()))
        repeat(Copy.MAX_CHATS + 5) { copy.saveHistory("chat$it", JSONObject().put("total", it)) }
        assertEquals(Copy.MAX_CHATS, JSONObject(String(xor.open(file.readBytes()))).getJSONObject("history").length())
        assertTrue(file.exists())
        copy.clear()
        assertFalse(file.exists())
        assertNull(copy.sessions())
        assertNull(copy.history("chat1"))
    }
}
