package sh.zeren.link.fake

import org.json.JSONArray
import org.json.JSONObject
import sh.zeren.link.crypto.Handshake
import sh.zeren.link.crypto.KeyPair
import sh.zeren.link.net.Secure
import sh.zeren.link.net.Wire
import sh.zeren.link.protocol.Protocol
import java.io.Closeable
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CompletableFuture
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/** The desktop's side of protocol v1/v2, as docs/phone-link.md describes it (and src/phone_link.rs implements it). */
class FakeDesktop(val key: KeyPair = KeyPair.generate(), val name: String = "Test desktop") : Closeable {
    private val server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
    val port: Int get() = server.localPort

    @Volatile var secret: ByteArray? = null
    @Volatile var maxProtocol = 2
    val trusted = CopyOnWriteArrayList<String>()
    val delivered = CopyOnWriteArrayList<JSONObject>()
    @Volatile var decision: CompletableFuture<Boolean> = CompletableFuture.completedFuture(true)
    @Volatile var code = CompletableFuture<String>()
    @Volatile var engineDown = false
    val connections = java.util.concurrent.atomic.AtomicInteger()

    @Volatile var sessions: JSONObject = JSONObject()
        .put("type", "sessions")
        .put("projects", JSONArray().put(JSONObject().put("id", "p1").put("name", "Website")))
        .put("sessions", JSONArray()
            .put(JSONObject().put("id", "a").put("title", "Fix the build").put("project", "p1").put("agent", "claude").put("status", "running").put("updated", 1_800_000_100L))
            .put(JSONObject().put("id", "b").put("title", "Write docs").put("agent", "codex").put("status", "idle").put("updated", 1_700_000_000L)))
    @Volatile var messages: List<JSONObject> = listOf(
        JSONObject().put("id", "m1").put("role", "user").put("text", "hello").put("cut", false).put("at", 1),
        JSONObject().put("id", "m2").put("role", "assistant").put("text", "**Hi** there").put("cut", false).put("at", 2),
    )

    init {
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val socket = try { server.accept() } catch (e: Exception) { break }
                connections.incrementAndGet()
                thread(isDaemon = true) { runCatching { handle(socket) }.also { runCatching { socket.close() } } }
            }
        }
    }

    fun openPairing(): ByteArray = ByteArray(32).also { java.security.SecureRandom().nextBytes(it); secret = it }

    private fun handle(socket: Socket) {
        val wire = Wire(socket)
        wire.timeout(10_000)
        val first = wire.read()
        val msg1 = first.copyOfRange(2, first.size)
        when (first[1].toInt()) {
            Protocol.MODE_PAIR -> pair(wire, msg1)
            Protocol.MODE_RECONNECT -> reconnect(wire, msg1)
        }
    }

    private fun pair(wire: Wire, msg1: ByteArray) {
        val psk = secret ?: return
        val hs = Handshake.responder(Handshake.PAIR, Protocol.PROLOGUE_PAIR, key, psk)
        hs.read(msg1)
        wire.write(hs.write())
        hs.read(wire.read())
        val phone = hs.remoteStatic!!
        val secure = Secure(wire, hs.split())
        secure.receive() // hello
        code.complete(Protocol.sas(secure.handshakeHash))
        val ok = decision.get(10, TimeUnit.SECONDS)
        secure.send(JSONObject().put("type", "confirm").put("ok", ok))
        if (!ok) return
        val theirs = secure.receive()
        if (!theirs.optBoolean("ok")) return
        val id = Protocol.fingerprint(phone)
        trusted += id
        secret = null
        secure.send(JSONObject().put("type", "trusted").put("id", id).put("name", name))
    }

    private fun reconnect(wire: Wire, msg1: ByteArray) {
        val hs = Handshake.responder(Handshake.RECONNECT, Protocol.PROLOGUE_RECONNECT, key)
        hs.read(msg1)
        wire.write(hs.write())
        hs.read(wire.read())
        val id = Protocol.fingerprint(hs.remoteStatic!!)
        val secure = Secure(wire, hs.split())
        if (id !in trusted) {
            secure.send(JSONObject().put("type", "error").put("code", "unlinked"))
            return
        }
        val v = minOf(secure.receive().optInt("v", 1), maxProtocol)
        secure.send(JSONObject().put("type", "ready").put("v", v).put("name", name)
            .put("features", if (v >= 2) JSONArray(listOf("sessions", "history", "send")) else JSONArray()))
        while (true) {
            val request = secure.receive()
            // Like the real desktop: a phone removed meanwhile is told so by the next thing it sends.
            if (id !in trusted) {
                secure.send(JSONObject().put("type", "error").put("code", "unlinked"))
                return
            }
            val reply = when (request.optString("type")) {
                "ping" -> JSONObject().put("type", "pong")
                "unlink" -> { trusted.remove(id); secure.send(JSONObject().put("type", "unlinked")); return }
                "sessions" -> if (v < 2) unsupported(request) else if (engineDown) error(request, "engine") else JSONObject(sessions.toString()).put("id", request.opt("id"))
                "history" -> if (v < 2) unsupported(request) else history(request)
                "send" -> if (v < 2) unsupported(request) else send(request)
                else -> unsupported(request)
            }
            secure.send(reply)
        }
    }

    private fun history(request: JSONObject): JSONObject {
        val limit = request.optInt("limit", 40)
        val end = if (request.has("before")) request.getInt("before") else messages.size
        val from = maxOf(0, end - limit)
        return JSONObject().put("type", "history").put("id", request.opt("id")).put("chat", request.optString("chat"))
            .put("total", messages.size).put("from", from).put("running", false).put("more", false)
            .put("messages", JSONArray(messages.subList(from, end).map { JSONObject(it.toString()) }))
    }

    private fun send(request: JSONObject): JSONObject {
        if (engineDown) return error(request, "engine")
        val duplicate = delivered.any { it.optString("cid") == request.optString("cid") }
        if (!duplicate) {
            delivered += request
            messages = messages + JSONObject().put("id", "m${messages.size + 1}").put("role", "user").put("text", request.optString("text")).put("cut", false).put("at", 3)
        }
        return JSONObject().put("type", "sent").put("id", request.opt("id")).put("cid", request.optString("cid")).put("duplicate", duplicate)
    }

    private fun unsupported(request: JSONObject) = error(request, "unsupported")
    private fun error(request: JSONObject, code: String) = JSONObject().put("type", "error").put("id", request.opt("id")).put("code", code)

    /** The computer removes a phone while it is connected. */
    fun revokeAll() = trusted.clear()

    override fun close() = server.close()
}
