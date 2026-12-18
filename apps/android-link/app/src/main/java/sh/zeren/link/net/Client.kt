package sh.zeren.link.net

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import sh.zeren.link.crypto.Handshake
import sh.zeren.link.crypto.KeyPair
import sh.zeren.link.crypto.NoiseException
import sh.zeren.link.data.Desktop
import sh.zeren.link.data.DeviceStore
import sh.zeren.link.protocol.Address
import sh.zeren.link.protocol.PairingLink
import sh.zeren.link.protocol.Protocol
import java.io.EOFException
import java.io.IOException
import java.net.SocketTimeoutException

enum class Problem {
    /** Nothing answered at any of the addresses. */
    Unreachable,
    /** The computer answered, then went quiet. */
    TimedOut,
    /** The computer closed the connection during the handshake: an expired or used code, or a phone it does not know. */
    Refused,
    /** The computer says it no longer trusts this phone. */
    Unlinked,
    /** The person on the computer said the codes differ. */
    Declined,
    /** Something arrived that this version does not understand. */
    Protocol,
    /** Not connected right now (used for requests made while offline). */
    Offline,
}

class LinkException(val problem: Problem, val code: String? = null) : Exception("$problem${code?.let { ": $it" } ?: ""}")

private fun <T> mapped(block: () -> T): T = try {
    block()
} catch (e: LinkException) {
    throw e
} catch (e: SocketTimeoutException) {
    throw LinkException(Problem.TimedOut)
} catch (e: EOFException) {
    throw LinkException(Problem.Refused)
} catch (e: NoiseException) {
    throw LinkException(Problem.Refused)
} catch (e: IOException) {
    throw LinkException(Problem.Unreachable)
} catch (e: org.json.JSONException) {
    throw LinkException(Problem.Protocol)
}

/** A pairing that reached the computer and is waiting for both people to compare [code]. */
class Verification internal constructor(
    val code: String,
    val desktopName: String,
    private val secure: Secure,
    private val link: PairingLink,
    private val mine: KeyPair,
    private val address: Address,
) {
    /** The person's answer. Accepting waits for the computer's own answer, then completes the link. */
    suspend fun confirm(accept: Boolean, now: Long): Desktop = withContext(Dispatchers.IO) {
        try {
            if (!accept) throw LinkException(Problem.Declined)
            mapped {
                secure.wire.timeout(130_000)
                val theirs = secure.receive()
                if (theirs.optString("type") != "confirm") throw LinkException(Problem.Protocol)
                if (!theirs.optBoolean("ok")) throw LinkException(Problem.Declined)
                secure.send(JSONObject().put("type", "confirm").put("ok", true))
                val trusted = secure.receive()
                if (trusted.optString("type") != "trusted") throw LinkException(Problem.Protocol)
                Desktop(
                    Protocol.fingerprint(link.desktopKey),
                    Protocol.cleanName(trusted.optString("name", link.desktopName)),
                    link.desktopKey, mine.privateKey, mine.publicKey,
                    (listOf(address) + link.addresses).distinct(), emptyList(), now, now,
                )
            }
        } finally {
            secure.close()
        }
    }

    fun cancel() = secure.close()
}

object Pairing {
    suspend fun begin(link: PairingLink, deviceName: String, mine: KeyPair = KeyPair.generate()): Verification = withContext(Dispatchers.IO) {
        val (socket, address) = Dialer.dial(link.addresses) ?: throw LinkException(Problem.Unreachable)
        val wire = Wire(socket)
        try {
            mapped {
                wire.timeout(10_000)
                val hs = Handshake.initiator(Handshake.PAIR, Protocol.PROLOGUE_PAIR, mine, link.desktopKey, link.secret)
                wire.write(byteArrayOf(Protocol.VERSION.toByte(), Protocol.MODE_PAIR.toByte()) + hs.write())
                hs.read(wire.read())
                wire.write(hs.write())
                val secure = Secure(wire, hs.split())
                secure.send(JSONObject().put("type", "hello").put("v", Protocol.VERSION).put("name", Protocol.cleanName(deviceName)))
                // A computer that does not accept the code hangs up; one that does waits quietly for its person.
                if (wire.closedWithin(1_500)) throw LinkException(Problem.Refused)
                Verification(Protocol.sas(secure.handshakeHash), link.desktopName, secure, link, mine, address)
            }
        } catch (e: Throwable) {
            wire.close()
            throw e
        }
    }
}

/** An open, authenticated connection to a linked computer. */
class Connection internal constructor(
    private val secure: Secure,
    val desktopName: String,
    val protocol: Int,
    val features: Set<String>,
    val address: Address,
) {
    private val lock = Mutex()
    private var nextId = 1

    @Volatile
    var alive = true
        private set

    /** One request, one answer. A request while another is in flight waits its turn. */
    suspend fun call(request: JSONObject, timeoutMillis: Int = 15_000): JSONObject = lock.withLock {
        withContext(Dispatchers.IO) {
            try {
                mapped {
                    val id = nextId++
                    secure.wire.timeout(timeoutMillis)
                    secure.send(request.put("id", id))
                    while (true) {
                        val reply = secure.receive()
                        if (reply.optString("type") == "error" && reply.optString("code") == "unlinked") throw LinkException(Problem.Unlinked)
                        if (reply.optInt("id", -1) != id) continue
                        if (reply.optString("type") == "error") throw LinkException(Problem.Protocol, reply.optString("code"))
                        return@mapped reply
                    }
                    @Suppress("UNREACHABLE_CODE")
                    throw IllegalStateException()
                }
            } catch (e: LinkException) {
                if (e.problem != Problem.Protocol) close()
                throw e
            }
        }
    }

    suspend fun ping() = lock.withLock {
        withContext(Dispatchers.IO) {
            try {
                mapped {
                    secure.wire.timeout(10_000)
                    secure.send(JSONObject().put("type", "ping"))
                    while (true) {
                        val reply = secure.receive()
                        if (reply.optString("type") == "error" && reply.optString("code") == "unlinked") throw LinkException(Problem.Unlinked)
                        if (reply.optString("type") == "pong") return@mapped
                    }
                }
            } catch (e: LinkException) {
                close()
                throw e
            }
        }
    }

    /** Takes this phone off the computer's list too, then closes. */
    suspend fun unlink() = lock.withLock {
        withContext(Dispatchers.IO) {
            try {
                mapped {
                    secure.wire.timeout(10_000)
                    secure.send(JSONObject().put("type", "unlink"))
                    secure.receive()
                }
            } finally {
                close()
            }
        }
    }

    fun close() {
        alive = false
        secure.close()
    }

    companion object {
        suspend fun open(desktop: Desktop): Connection = withContext(Dispatchers.IO) {
            val (socket, address) = Dialer.dial(desktop.reachable) ?: throw LinkException(Problem.Unreachable)
            val wire = Wire(socket)
            try {
                mapped {
                    wire.timeout(10_000)
                    val mine = KeyPair(desktop.privateKey, desktop.publicKey)
                    val hs = Handshake.initiator(Handshake.RECONNECT, Protocol.PROLOGUE_RECONNECT, mine, desktop.desktopKey)
                    wire.write(byteArrayOf(Protocol.VERSION.toByte(), Protocol.MODE_RECONNECT.toByte()) + hs.write())
                    hs.read(wire.read())
                    wire.write(hs.write())
                    val secure = Secure(wire, hs.split())
                    secure.send(JSONObject().put("type", "hello").put("v", Protocol.NEWEST))
                    val ready = secure.receive()
                    if (ready.optString("type") == "error" && ready.optString("code") == "unlinked") throw LinkException(Problem.Unlinked)
                    if (ready.optString("type") != "ready") throw LinkException(Problem.Protocol)
                    val features = ready.optJSONArray("features")?.let { a -> (0 until a.length()).map { a.getString(it) }.toSet() } ?: emptySet()
                    Connection(secure, Protocol.cleanName(ready.optString("name", desktop.name)), ready.optInt("v", 1), features, address)
                }
            } catch (e: Throwable) {
                wire.close()
                throw e
            }
        }
    }
}

sealed interface LinkState {
    data object NoComputer : LinkState
    data class Connecting(val attempt: Int) : LinkState
    data class Connected(val desktopName: String, val protocol: Int, val features: Set<String>) : LinkState
    data class Offline(val problem: Problem, val retryAtMillis: Long) : LinkState
    data object Unlinked : LinkState
}

/**
 * Keeps one connection to the linked computer while the app is on screen: connects, notices when it drops, retries
 * with a growing pause (cut short by [kick] when the network changes) and tells the UI which state it is in. It never
 * runs in the background: the OS would not allow a reliable always-on connection, and nothing is pretended.
 */
class LinkClient(
    private val scope: CoroutineScope,
    private val devices: DeviceStore,
    private val opener: suspend (Desktop) -> Connection = { Connection.open(it) },
    private val millis: () -> Long = { System.currentTimeMillis() },
    private val backoffMillis: (Int) -> Long = { minOf(30_000L, 2_000L shl minOf(it, 4)) },
) {
    private val _state = MutableStateFlow<LinkState>(if (devices.active() == null) LinkState.NoComputer else LinkState.Connecting(0))
    val state: StateFlow<LinkState> = _state.asStateFlow()

    private val wake = Channel<Unit>(Channel.CONFLATED)
    private var job: Job? = null

    @Volatile
    private var connection: Connection? = null

    /** Called when the app comes on screen, and whenever a computer is linked. */
    @Synchronized
    fun start() {
        if (job?.isActive == true) return
        job = scope.launch { loop() }
    }

    /** Called when the app leaves the screen: the connection is closed, not kept in the background. */
    @Synchronized
    fun stop() {
        job?.cancel()
        job = null
        connection?.close()
        connection = null
        if (devices.active() != null && _state.value is LinkState.Connected) _state.value = LinkState.Connecting(0)
    }

    /** The network changed, or the person asked to retry: do not wait out the pause. */
    fun kick() {
        wake.trySend(Unit)
    }

    /** Re-reads which computer is linked (after pairing or removing one). */
    fun refresh() {
        stop()
        if (devices.active() == null) _state.value = LinkState.NoComputer else start()
    }

    suspend fun call(request: JSONObject): JSONObject {
        val live = connection?.takeIf { it.alive } ?: throw LinkException(Problem.Offline)
        try {
            return live.call(request)
        } catch (e: LinkException) {
            if (e.problem != Problem.Protocol) {
                if (connection === live) connection = null
                if (e.problem == Problem.Unlinked) _state.value = LinkState.Unlinked
                kick()
            }
            throw e
        }
    }

    /** Asks the computer to forget this phone; returns whether it heard. Either way the caller removes the local link. */
    suspend fun unlinkOnComputer(): Boolean {
        val live = connection?.takeIf { it.alive } ?: return false
        return try {
            live.unlink()
            true
        } catch (e: Exception) {
            false
        } finally {
            connection = null
        }
    }

    private suspend fun loop() {
        var attempt = 0
        while (true) {
            val desktop = devices.active() ?: run { _state.value = LinkState.NoComputer; return }
            _state.value = LinkState.Connecting(attempt)
            try {
                val live = opener(desktop)
                attempt = 0
                connection = live
                devices.update(desktop.id) { d -> d.copy(addresses = (listOf(live.address) + d.addresses).distinct(), lastConnected = millis() / 1000) }
                _state.value = LinkState.Connected(live.desktopName, live.protocol, live.features)
                watch(live)
                if (_state.value is LinkState.Unlinked) return
            } catch (e: LinkException) {
                if (e.problem == Problem.Unlinked) {
                    _state.value = LinkState.Unlinked
                    return
                }
                val pause = backoffMillis(attempt)
                _state.value = LinkState.Offline(e.problem, millis() + pause)
                attempt++
                withTimeoutOrNull(pause) { wake.receive() }
                continue
            }
            connection = null
            val pause = backoffMillis(attempt)
            _state.value = LinkState.Offline(Problem.Unreachable, millis() + pause)
            attempt++
            withTimeoutOrNull(pause) { wake.receive() }
        }
    }

    /** Returns when the connection is gone: a failed request, a missed ping, or the computer closing it. */
    private suspend fun watch(live: Connection) {
        var quiet = 0
        while (live.alive) {
            delay(1_000)
            if (++quiet < 15) continue
            quiet = 0
            try {
                live.ping()
            } catch (e: LinkException) {
                if (e.problem == Problem.Unlinked) _state.value = LinkState.Unlinked
                return
            }
        }
    }
}
