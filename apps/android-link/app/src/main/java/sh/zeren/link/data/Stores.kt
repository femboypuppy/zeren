package sh.zeren.link.data

import org.json.JSONArray
import org.json.JSONObject
import sh.zeren.link.protocol.Address
import java.io.File
import java.util.Base64
import java.util.UUID

/** Encrypts what is written to the phone's storage. On a device it is backed by the Android Keystore (KeystoreSealer). */
interface Sealer {
    fun seal(plain: ByteArray): ByteArray
    fun open(sealed: ByteArray): ByteArray
}

object PlainSealer : Sealer {
    override fun seal(plain: ByteArray) = plain
    override fun open(sealed: ByteArray) = sealed
}

/** One sealed file, replaced atomically. A file that cannot be read is reported, never silently replaced. */
class SecureFile(private val file: File, private val sealer: Sealer) {
    @Synchronized
    fun read(): ByteArray? {
        if (!file.exists()) return null
        return sealer.open(file.readBytes())
    }

    @Synchronized
    fun write(bytes: ByteArray) {
        file.parentFile?.mkdirs()
        val tmp = File(file.path + ".tmp")
        tmp.writeBytes(sealer.seal(bytes))
        if (!tmp.renameTo(file)) {
            file.delete()
            check(tmp.renameTo(file)) { "could not save ${file.name}" }
        }
    }

    @Synchronized
    fun delete() {
        file.delete()
    }
}

/** A linked computer, with the one long-lived key this phone uses with it. */
data class Desktop(
    val id: String,
    val name: String,
    val desktopKey: ByteArray,
    val privateKey: ByteArray,
    val publicKey: ByteArray,
    val addresses: List<Address>,
    val manual: List<Address> = emptyList(),
    val addedAt: Long,
    val lastConnected: Long? = null,
) {
    /** Every address worth trying, the last one that worked first. */
    val reachable: List<Address> get() = (addresses + manual).distinct()

    fun toJson(): JSONObject = JSONObject()
        .put("id", id).put("name", name)
        .put("desktopKey", b64(desktopKey)).put("privateKey", b64(privateKey)).put("publicKey", b64(publicKey))
        .put("addresses", JSONArray(addresses.map { it.toString() }))
        .put("manual", JSONArray(manual.map { it.toString() }))
        .put("addedAt", addedAt).put("lastConnected", lastConnected ?: JSONObject.NULL)

    companion object {
        fun fromJson(j: JSONObject): Desktop {
            fun list(key: String) = j.optJSONArray(key)?.let { a -> (0 until a.length()).mapNotNull { Address.parse(a.optString(it)) } } ?: emptyList()
            return Desktop(
                j.getString("id"), j.getString("name"), unb64(j.getString("desktopKey")), unb64(j.getString("privateKey")),
                unb64(j.getString("publicKey")), list("addresses"), list("manual"), j.getLong("addedAt"),
                if (j.isNull("lastConnected")) null else j.getLong("lastConnected"),
            )
        }
    }
}

private fun b64(bytes: ByteArray) = Base64.getEncoder().encodeToString(bytes)
private fun unb64(text: String) = Base64.getDecoder().decode(text)

/** The linked computers (credentials live here, sealed on disk). */
class DeviceStore(private val file: SecureFile) {
    private var loaded: MutableList<Desktop>? = null

    /** True when the file exists but could not be read: nothing is overwritten until the person removes the link. */
    var unreadable = false
        private set

    @Synchronized
    fun all(): List<Desktop> {
        loaded?.let { return it.toList() }
        val list = try {
            file.read()?.let { bytes ->
                val array = JSONObject(String(bytes)).getJSONArray("desktops")
                (0 until array.length()).map { Desktop.fromJson(array.getJSONObject(it)) }
            } ?: emptyList()
        } catch (e: Exception) {
            unreadable = true
            emptyList()
        }
        loaded = list.toMutableList()
        return list
    }

    @Synchronized
    private fun save(list: List<Desktop>) {
        check(!unreadable) { "the stored links could not be read" }
        file.write(JSONObject().put("desktops", JSONArray(list.map { it.toJson() })).toString().toByteArray())
        loaded = list.toMutableList()
    }

    fun active(): Desktop? = all().firstOrNull()

    @Synchronized
    fun add(desktop: Desktop) = save(all().filter { it.id != desktop.id } + desktop)

    @Synchronized
    fun update(id: String, change: (Desktop) -> Desktop) = save(all().map { if (it.id == id) change(it) else it })

    @Synchronized
    fun remove(id: String) {
        val rest = all().filter { it.id != id }
        if (unreadable) {
            file.delete()
            unreadable = false
            loaded = mutableListOf()
        } else {
            save(rest)
        }
    }
}

class Prefs(private val values: KeyValue) {
    interface KeyValue {
        fun string(key: String): String?
        fun put(key: String, value: String)
    }

    class Memory : KeyValue {
        private val map = HashMap<String, String>()
        override fun string(key: String) = map[key]
        override fun put(key: String, value: String) {
            map[key] = value
        }
    }

    var organize: Organize
        get() = if (values.string("organize") == "project") Organize.Project else Organize.Activity
        set(v) = values.put("organize", if (v == Organize.Project) "project" else "activity")

    var theme: ThemeChoice
        get() = ThemeChoice.entries.firstOrNull { it.name.lowercase() == values.string("theme") } ?: ThemeChoice.System
        set(v) = values.put("theme", v.name.lowercase())

    /** Keep a sealed copy of the session list and recent messages on this phone, so they show while offline. */
    var keepCopy: Boolean
        get() = values.string("keepCopy") != "false"
        set(v) = values.put("keepCopy", v.toString())

    var introduced: Boolean
        get() = values.string("introduced") == "true"
        set(v) = values.put("introduced", v.toString())
}

enum class Organize { Activity, Project }
enum class ThemeChoice { System, Light, Dark }

enum class SendState { Waiting, Sending, Sent, Failed }

/** A message the person wrote that the computer has not confirmed yet (or that failed). */
data class Outgoing(
    val cid: String,
    val chat: String,
    val text: String,
    val createdAt: Long,
    val state: SendState,
    /** The id of the last message in the conversation when this was written, to tell when it shows up in history. */
    val after: String? = null,
    val error: String? = null,
)

/**
 * Messages waiting to be delivered. Each has its own id (`cid`) that is reused on every retry, and the computer
 * delivers an id once, so a retry after a lost answer never sends a message twice. They are kept sealed on disk, and
 * one that waited longer than [EXPIRES_SECONDS] is marked failed instead of being sent surprisingly late.
 */
class Outbox(private val file: SecureFile, private val clock: () -> Long) {
    private var items: MutableList<Outgoing>? = null

    @Synchronized
    private fun list(): MutableList<Outgoing> {
        items?.let { return it }
        val read = try {
            file.read()?.let { bytes ->
                val a = JSONArray(String(bytes))
                (0 until a.length()).map { i ->
                    val j = a.getJSONObject(i)
                    // Whatever was in flight when the app stopped is unknown: it waits and is sent again by id.
                    val state = SendState.valueOf(j.getString("state")).let { if (it == SendState.Sending) SendState.Waiting else it }
                    Outgoing(j.getString("cid"), j.getString("chat"), j.getString("text"), j.getLong("createdAt"), state, j.optString("after").ifEmpty { null }, j.optString("error").ifEmpty { null })
                }
            } ?: emptyList()
        } catch (e: Exception) {
            emptyList()
        }
        return read.toMutableList().also { items = it }
    }

    @Synchronized
    private fun save() {
        val a = JSONArray(list().map { JSONObject().put("cid", it.cid).put("chat", it.chat).put("text", it.text).put("createdAt", it.createdAt).put("state", it.state.name).put("after", it.after ?: "").put("error", it.error ?: "") })
        file.write(a.toString().toByteArray())
    }

    @Synchronized
    fun enqueue(chat: String, text: String, after: String?): Outgoing {
        val message = Outgoing(UUID.randomUUID().toString(), chat, text.trim(), clock(), SendState.Waiting, after)
        list().add(message)
        save()
        return message
    }

    @Synchronized
    fun mark(cid: String, state: SendState, error: String? = null) {
        val l = list()
        val i = l.indexOfFirst { it.cid == cid }
        if (i < 0) return
        l[i] = l[i].copy(state = state, error = error)
        save()
    }

    @Synchronized
    fun remove(cid: String) {
        if (list().removeAll { it.cid == cid }) save()
    }

    @Synchronized
    fun forChat(chat: String): List<Outgoing> = list().filter { it.chat == chat }

    /** Messages to send now: waiting ones that have not expired. Expired ones are marked failed. */
    @Synchronized
    fun due(): List<Outgoing> {
        val now = clock()
        list().filter { it.state == SendState.Waiting && now - it.createdAt > EXPIRES_SECONDS }.forEach { mark(it.cid, SendState.Failed, "expired") }
        return list().filter { it.state == SendState.Waiting }
    }

    @Synchronized
    fun clear() {
        list().clear()
        file.delete()
    }

    companion object {
        const val EXPIRES_SECONDS = 24 * 60 * 60L
    }
}

/** A sealed copy of what the phone last saw, for the offline view. Off by choice, and clearable. */
class Copy(private val file: SecureFile) {
    fun sessions(): JSONObject? = read()?.optJSONObject("sessions")

    fun history(chat: String): JSONObject? = read()?.optJSONObject("history")?.optJSONObject(chat)

    @Synchronized
    fun saveSessions(reply: JSONObject) = update { it.put("sessions", reply) }

    @Synchronized
    fun saveHistory(chat: String, reply: JSONObject) = update {
        val all = it.optJSONObject("history") ?: JSONObject()
        all.put(chat, reply)
        // Only the newest few conversations are kept.
        val names = all.keys().asSequence().toList()
        if (names.size > MAX_CHATS) names.take(names.size - MAX_CHATS).forEach { old -> all.remove(old) }
        it.put("history", all)
    }

    @Synchronized
    fun clear() = file.delete()

    private fun read(): JSONObject? = try {
        file.read()?.let { JSONObject(String(it)) }
    } catch (e: Exception) {
        null
    }

    private fun update(change: (JSONObject) -> Unit) {
        val json = read() ?: JSONObject()
        change(json)
        file.write(json.toString().toByteArray())
    }

    companion object {
        const val MAX_CHATS = 20
    }
}
