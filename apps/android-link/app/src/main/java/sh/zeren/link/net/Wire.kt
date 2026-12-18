package sh.zeren.link.net

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import org.json.JSONObject
import sh.zeren.link.crypto.Transport
import sh.zeren.link.protocol.Address
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.Closeable
import java.io.DataInputStream
import java.net.InetSocketAddress
import java.net.Socket

/** Frames on the TCP stream: a big-endian `u16` length, then that many bytes. */
class Wire(private val socket: Socket) : Closeable {
    private val buffered = BufferedInputStream(socket.getInputStream())
    private val input = DataInputStream(buffered)
    private val output = BufferedOutputStream(socket.getOutputStream())

    fun timeout(millis: Int) {
        socket.soTimeout = millis
    }

    /**
     * Whether the other side closes the connection within [millis]. Nothing is consumed: a byte that arrives is put
     * back. Used right after pairing starts, where a computer that rejects the code just hangs up.
     */
    fun closedWithin(millis: Int): Boolean {
        socket.soTimeout = millis
        buffered.mark(1)
        return try {
            val next = buffered.read()
            if (next != -1) buffered.reset()
            next == -1
        } catch (e: java.net.SocketTimeoutException) {
            false
        } catch (e: java.io.IOException) {
            true
        }
    }

    fun write(bytes: ByteArray) {
        require(bytes.size <= 65535) { "frame too large" }
        output.write(bytes.size ushr 8)
        output.write(bytes.size and 0xff)
        output.write(bytes)
        output.flush()
    }

    fun read(): ByteArray = ByteArray(input.readUnsignedShort()).also { input.readFully(it) }

    override fun close() {
        runCatching { socket.close() }
    }
}

/** An encrypted channel: every frame is one Noise transport message holding one JSON object. */
class Secure(val wire: Wire, private val transport: Transport) : Closeable {
    val handshakeHash: ByteArray get() = transport.handshakeHash

    fun send(message: JSONObject) = wire.write(transport.seal(message.toString().toByteArray()))

    fun receive(): JSONObject = JSONObject(String(transport.open(wire.read())))

    override fun close() = wire.close()
}

object Dialer {
    /** Tries every address at once and keeps the first to answer, so a dead address does not delay a live one. */
    suspend fun dial(addresses: List<Address>, timeoutMillis: Int = 5000): Pair<Socket, Address>? = withContext(Dispatchers.IO) {
        coroutineScope {
            val results = Channel<Pair<Socket, Address>?>(addresses.size)
            for (address in addresses) {
                async {
                    val socket = Socket()
                    val connected = runCatching {
                        socket.connect(InetSocketAddress(address.host, address.port), timeoutMillis)
                        socket.tcpNoDelay = true
                    }.isSuccess
                    if (connected) results.send(socket to address) else {
                        runCatching { socket.close() }
                        results.send(null)
                    }
                }
            }
            var winner: Pair<Socket, Address>? = null
            repeat(addresses.size) {
                val result = results.receive()
                if (result != null && winner == null) winner = result else result?.first?.let { runCatching { it.close() } }
            }
            winner
        }
    }
}
