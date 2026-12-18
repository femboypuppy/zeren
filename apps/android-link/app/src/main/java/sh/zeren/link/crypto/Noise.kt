package sh.zeren.link.crypto

import org.bouncycastle.crypto.digests.SHA256Digest
import org.bouncycastle.crypto.InvalidCipherTextException
import org.bouncycastle.crypto.macs.HMac
import org.bouncycastle.crypto.modes.ChaCha20Poly1305
import org.bouncycastle.crypto.params.AEADParameters
import org.bouncycastle.crypto.params.KeyParameter
import org.bouncycastle.math.ec.rfc7748.X25519
import java.security.SecureRandom

/**
 * The Noise Protocol Framework (revision 34) for the two handshakes Zeren uses, built on BouncyCastle's X25519,
 * ChaCha20-Poly1305, SHA-256 and HMAC. Nothing here is a new primitive or a new construction: it is the spec's
 * symmetric state, and it is checked against the reference vectors the desktop's `snow` library also passes
 * (`noise-vectors.json`, NoiseVectorsTest).
 *
 *  - `Noise_XKpsk3_25519_ChaChaPoly_SHA256` pairs (the QR's secret is the pre-shared key).
 *  - `Noise_XK_25519_ChaChaPoly_SHA256` reconnects a phone the computer already knows.
 */
class NoiseException(message: String) : Exception(message)

class KeyPair(val privateKey: ByteArray, val publicKey: ByteArray) {
    companion object {
        fun generate(random: SecureRandom = SecureRandom()): KeyPair {
            val private = ByteArray(32).also { X25519.generatePrivateKey(random, it) }
            return fromPrivate(private)
        }

        fun fromPrivate(private: ByteArray): KeyPair {
            val public = ByteArray(32)
            X25519.generatePublicKey(private, 0, public, 0)
            return KeyPair(private, public)
        }
    }
}

private fun sha256(vararg parts: ByteArray): ByteArray {
    val digest = SHA256Digest()
    for (p in parts) digest.update(p, 0, p.size)
    return ByteArray(32).also { digest.doFinal(it, 0) }
}

private fun hmac(key: ByteArray, vararg parts: ByteArray): ByteArray {
    val mac = HMac(SHA256Digest())
    mac.init(KeyParameter(key))
    for (p in parts) mac.update(p, 0, p.size)
    return ByteArray(32).also { mac.doFinal(it, 0) }
}

private fun hkdf(chainingKey: ByteArray, input: ByteArray, outputs: Int): List<ByteArray> {
    val temp = hmac(chainingKey, input)
    val first = hmac(temp, byteArrayOf(1))
    val second = hmac(temp, first, byteArrayOf(2))
    if (outputs == 2) return listOf(first, second)
    return listOf(first, second, hmac(temp, second, byteArrayOf(3)))
}

private fun dh(private: ByteArray, public: ByteArray): ByteArray {
    val out = ByteArray(32)
    if (!X25519.calculateAgreement(private, 0, public, 0, out, 0)) throw NoiseException("invalid key")
    return out
}

class CipherState(private var key: ByteArray? = null) {
    private var nonce = 0L

    fun hasKey() = key != null

    internal fun setKey(k: ByteArray) {
        key = k
        nonce = 0
    }

    private fun run(encrypt: Boolean, ad: ByteArray, input: ByteArray): ByteArray {
        val k = key!!
        val iv = ByteArray(12)
        for (i in 0 until 8) iv[4 + i] = (nonce ushr (8 * i)).toByte()
        val cipher = ChaCha20Poly1305()
        cipher.init(encrypt, AEADParameters(KeyParameter(k), 128, iv, ad))
        val out = ByteArray(cipher.getOutputSize(input.size))
        try {
            var n = cipher.processBytes(input, 0, input.size, out, 0)
            n += cipher.doFinal(out, n)
            nonce++
            return out.copyOf(n)
        } catch (e: InvalidCipherTextException) {
            throw NoiseException("authentication failed")
        }
    }

    fun encrypt(plain: ByteArray, ad: ByteArray = ByteArray(0)): ByteArray = if (key == null) plain else run(true, ad, plain)

    fun decrypt(sealed: ByteArray, ad: ByteArray = ByteArray(0)): ByteArray {
        if (key == null) return sealed
        if (sealed.size < 16) throw NoiseException("short message")
        return run(false, ad, sealed)
    }
}

/** What both sides use after the handshake: one cipher per direction, each message at most 65535 bytes. */
class Transport(private val send: CipherState, private val receive: CipherState, val handshakeHash: ByteArray) {
    fun seal(plain: ByteArray): ByteArray {
        if (plain.size > MAX_PLAIN) throw NoiseException("message too large")
        return send.encrypt(plain)
    }

    fun open(sealed: ByteArray): ByteArray {
        if (sealed.size > 65535) throw NoiseException("message too large")
        return receive.decrypt(sealed)
    }

    companion object {
        const val MAX_PLAIN = 65535 - 16
    }
}

class Handshake private constructor(
    private val initiator: Boolean,
    private val patterns: List<List<String>>,
    private val usesPsk: Boolean,
    name: String,
    prologue: ByteArray,
    private val s: KeyPair?,
    private var rs: ByteArray?,
    private val psk: ByteArray?,
    private val fixedEphemeral: ByteArray?,
) {
    private var h: ByteArray
    private var ck: ByteArray
    private val cipher = CipherState()
    private var e: KeyPair? = null
    private var re: ByteArray? = null
    private var step = 0

    init {
        val raw = name.toByteArray()
        h = if (raw.size <= 32) raw.copyOf(32) else sha256(raw)
        ck = h
        mixHash(prologue)
        // `XK` has the responder's static key known up front: both sides hash it before anything is sent.
        mixHash(if (initiator) rs!! else s!!.publicKey)
    }

    val remoteStatic: ByteArray? get() = rs
    val isComplete: Boolean get() = step == patterns.size
    val handshakeHash: ByteArray get() = h

    private fun mixHash(data: ByteArray) {
        h = sha256(h, data)
    }

    private fun mixKey(input: ByteArray) {
        val (next, key) = hkdf(ck, input, 2)
        ck = next
        cipher.setKey(key)
    }

    private fun mixKeyAndHash(input: ByteArray) {
        val (next, temp, key) = hkdf(ck, input, 3)
        ck = next
        mixHash(temp)
        cipher.setKey(key)
    }

    private fun encryptAndHash(plain: ByteArray): ByteArray = cipher.encrypt(plain, h).also { mixHash(it) }

    private fun decryptAndHash(sealed: ByteArray): ByteArray = cipher.decrypt(sealed, h).also { mixHash(sealed) }

    /** Whether it is this side's turn to write: the initiator writes the first, third, ... messages. */
    val myTurn: Boolean get() = !isComplete && (step % 2 == 0) == initiator

    fun write(payload: ByteArray = ByteArray(0)): ByteArray {
        if (!myTurn) throw NoiseException("not my turn")
        val out = java.io.ByteArrayOutputStream()
        for (token in patterns[step]) {
            when (token) {
                "e" -> {
                    val pair = fixedEphemeral?.let { KeyPair.fromPrivate(it) } ?: KeyPair.generate()
                    e = pair
                    out.write(pair.publicKey)
                    mixHash(pair.publicKey)
                    if (usesPsk) mixKey(pair.publicKey)
                }
                "s" -> out.write(encryptAndHash(s!!.publicKey))
                "psk" -> mixKeyAndHash(psk!!)
                else -> dhToken(token)
            }
        }
        out.write(encryptAndHash(payload))
        step++
        return out.toByteArray()
    }

    fun read(message: ByteArray): ByteArray {
        if (myTurn || isComplete) throw NoiseException("not their turn")
        var at = 0
        fun take(n: Int): ByteArray {
            if (message.size - at < n) throw NoiseException("short message")
            return message.copyOfRange(at, at + n).also { at += n }
        }
        for (token in patterns[step]) {
            when (token) {
                "e" -> {
                    val key = take(32)
                    re = key
                    mixHash(key)
                    if (usesPsk) mixKey(key)
                }
                "s" -> rs = decryptAndHash(take(if (cipher.hasKey()) 48 else 32))
                "psk" -> mixKeyAndHash(psk!!)
                else -> dhToken(token)
            }
        }
        val payload = decryptAndHash(message.copyOfRange(at, message.size))
        step++
        return payload
    }

    private fun dhToken(token: String) {
        val (mine, theirs) = when (token) {
            "ee" -> e!!.privateKey to re!!
            "es" -> if (initiator) e!!.privateKey to rs!! else s!!.privateKey to re!!
            "se" -> if (initiator) s!!.privateKey to re!! else e!!.privateKey to rs!!
            else -> throw NoiseException("unknown token $token")
        }
        mixKey(dh(mine, theirs))
    }

    fun split(): Transport {
        if (!isComplete) throw NoiseException("handshake is not finished")
        val (first, second) = hkdf(ck, ByteArray(0), 2)
        val initiatorToResponder = CipherState(first)
        val responderToInitiator = CipherState(second)
        return if (initiator) Transport(initiatorToResponder, responderToInitiator, h) else Transport(responderToInitiator, initiatorToResponder, h)
    }

    companion object {
        const val PAIR = "Noise_XKpsk3_25519_ChaChaPoly_SHA256"
        const val RECONNECT = "Noise_XK_25519_ChaChaPoly_SHA256"
        private val XK = listOf(listOf("e", "es"), listOf("e", "ee"), listOf("s", "se"))
        private val XKPSK3 = listOf(listOf("e", "es"), listOf("e", "ee"), listOf("s", "se", "psk"))

        /** [fixedEphemeral] exists for the reference vectors only. */
        fun initiator(
            name: String,
            prologue: ByteArray,
            staticKey: KeyPair,
            remoteStatic: ByteArray,
            psk: ByteArray? = null,
            fixedEphemeral: ByteArray? = null,
        ) = Handshake(true, patternOf(name), name == PAIR, name, prologue, staticKey, remoteStatic, psk, fixedEphemeral)

        fun responder(
            name: String,
            prologue: ByteArray,
            staticKey: KeyPair,
            psk: ByteArray? = null,
            fixedEphemeral: ByteArray? = null,
        ) = Handshake(false, patternOf(name), name == PAIR, name, prologue, staticKey, null, psk, fixedEphemeral)

        private fun patternOf(name: String) = when (name) {
            PAIR -> XKPSK3
            RECONNECT -> XK
            else -> throw NoiseException("unsupported handshake $name")
        }
    }
}
