package sh.zeren.link

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import sh.zeren.link.crypto.Handshake
import sh.zeren.link.crypto.KeyPair
import sh.zeren.link.crypto.NoiseException

private fun hex(text: String) = ByteArray(text.length / 2) { text.substring(2 * it, 2 * it + 2).toInt(16).toByte() }

/**
 * The Noise reference vectors for the two suites Zeren speaks (the `cacophony` set the desktop's `snow` library is
 * tested against): every handshake message and transport message must match byte for byte, so this implementation and
 * the desktop agree on the wire.
 */
class NoiseVectorsTest {
    private val vectors: JSONArray = JSONObject(javaClass.getResource("/noise-vectors.json")!!.readText()).getJSONArray("vectors")

    private fun vector(name: String): JSONObject = (0 until vectors.length()).map { vectors.getJSONObject(it) }.first { it.getString("protocol_name") == name }

    private fun check(name: String) {
        val v = vector(name)
        val psk = v.optJSONArray("init_psks")?.let { hex(it.getString(0)) }
        val responderStatic = KeyPair.fromPrivate(hex(v.getString("resp_static")))
        val initiator = Handshake.initiator(name, hex(v.getString("init_prologue")), KeyPair.fromPrivate(hex(v.getString("init_static"))), responderStatic.publicKey, psk, hex(v.getString("init_ephemeral")))
        val responder = Handshake.responder(name, hex(v.getString("resp_prologue")), responderStatic, v.optJSONArray("resp_psks")?.let { hex(it.getString(0)) }, hex(v.getString("resp_ephemeral")))
        assertArrayEquals(hex(v.getString("init_remote_static")), responderStatic.publicKey)

        val messages = v.getJSONArray("messages")
        for (i in 0 until 3) {
            val m = messages.getJSONObject(i)
            val (writer, reader) = if (i % 2 == 0) initiator to responder else responder to initiator
            val sealed = writer.write(hex(m.getString("payload")))
            assertArrayEquals("handshake message $i", hex(m.getString("ciphertext")), sealed)
            assertArrayEquals(hex(m.getString("payload")), reader.read(sealed))
        }
        assertArrayEquals(hex(v.getString("handshake_hash")), initiator.handshakeHash)
        assertArrayEquals(hex(v.getString("handshake_hash")), responder.handshakeHash)
        assertArrayEquals(responderStatic.publicKey, initiator.remoteStatic)
        val a = initiator.split()
        val b = responder.split()
        for (i in 3 until messages.length()) {
            val m = messages.getJSONObject(i)
            val (sender, receiver) = if (i % 2 == 0) a to b else b to a
            val sealed = sender.seal(hex(m.getString("payload")))
            assertArrayEquals("transport message $i", hex(m.getString("ciphertext")), sealed)
            assertArrayEquals(hex(m.getString("payload")), receiver.open(sealed))
        }
    }

    @Test fun pairingHandshakeMatchesTheReferenceVector() = check(Handshake.PAIR)

    @Test fun reconnectHandshakeMatchesTheReferenceVector() = check(Handshake.RECONNECT)

    @Test fun aWrongPreSharedSecretFailsTheHandshake() {
        val desktop = KeyPair.generate()
        val phone = KeyPair.generate()
        val a = Handshake.initiator(Handshake.PAIR, byteArrayOf(1), phone, desktop.publicKey, ByteArray(32) { 1 })
        val b = Handshake.responder(Handshake.PAIR, byteArrayOf(1), desktop, ByteArray(32) { 2 })
        b.read(a.write())
        a.read(b.write())
        assertThrows(NoiseException::class.java) { b.read(a.write()) }
    }

    @Test fun aTamperedTransportMessageIsRejected() {
        val desktop = KeyPair.generate()
        val phone = KeyPair.generate()
        val a = Handshake.initiator(Handshake.RECONNECT, byteArrayOf(), phone, desktop.publicKey)
        val b = Handshake.responder(Handshake.RECONNECT, byteArrayOf(), desktop)
        b.read(a.write()); a.read(b.write()); b.read(a.write())
        assertEquals(phone.publicKey.toList(), b.remoteStatic!!.toList())
        val sealed = a.split().seal("hello".toByteArray())
        sealed[0] = (sealed[0].toInt() xor 1).toByte()
        assertThrows(NoiseException::class.java) { b.split().open(sealed) }
    }
}
