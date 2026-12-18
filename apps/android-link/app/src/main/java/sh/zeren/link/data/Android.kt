package sh.zeren.link.data

import android.content.Context
import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** AES-256-GCM with a key that lives in the Android Keystore and cannot be read out of it. */
class KeystoreSealer(private val alias: String = "zeren-link-storage") : Sealer {
    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(alias, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    override fun seal(plain: ByteArray): ByteArray {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        return cipher.iv + cipher.doFinal(plain)
    }

    override fun open(sealed: ByteArray): ByteArray {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, sealed, 0, 12))
        return cipher.doFinal(sealed, 12, sealed.size - 12)
    }
}

class SharedKeyValue(private val prefs: SharedPreferences) : Prefs.KeyValue {
    override fun string(key: String): String? = prefs.getString(key, null)
    override fun put(key: String, value: String) = prefs.edit().putString(key, value).apply()
}

/** Everything the app keeps, in one place, created once. */
class Storage(dir: java.io.File, val prefs: Prefs, sealer: Sealer, val clock: () -> Long = { System.currentTimeMillis() / 1000 }) {
    val devices = DeviceStore(SecureFile(dir.resolve("devices.bin"), sealer))
    val outbox = Outbox(SecureFile(dir.resolve("outbox.bin"), sealer), clock)
    val copy = Copy(SecureFile(dir.resolve("copy.bin"), sealer))

    /** Forgets conversations and the session list kept for offline viewing. Links and keys stay. */
    fun clearCopy() = copy.clear()

    companion object {
        fun create(context: Context) = Storage(
            context.filesDir.resolve("link"),
            Prefs(SharedKeyValue(context.getSharedPreferences("zeren-link", Context.MODE_PRIVATE))),
            KeystoreSealer(),
        )
    }
}
