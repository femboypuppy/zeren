package sh.zeren.link

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.json.JSONObject
import sh.zeren.link.data.Conversation
import sh.zeren.link.data.History
import sh.zeren.link.data.Line
import sh.zeren.link.data.Message
import sh.zeren.link.data.Organize
import sh.zeren.link.data.Outgoing
import sh.zeren.link.data.SendState
import sh.zeren.link.data.SessionList
import sh.zeren.link.data.Storage
import sh.zeren.link.data.ThemeChoice
import sh.zeren.link.net.LinkClient
import sh.zeren.link.net.LinkException
import sh.zeren.link.net.LinkState
import sh.zeren.link.net.Pairing
import sh.zeren.link.net.Problem
import sh.zeren.link.net.Verification
import sh.zeren.link.protocol.Address
import sh.zeren.link.protocol.PairingException
import sh.zeren.link.protocol.PairingLink
import sh.zeren.link.protocol.PairingProblem

data class Settings(val organize: Organize, val theme: ThemeChoice, val keepCopy: Boolean, val introduced: Boolean)

data class SessionsUi(
    val list: SessionList = SessionList.Empty,
    val loading: Boolean = false,
    val error: Problem? = null,
    /** True when what is shown is the sealed copy from earlier, not what the computer says now. */
    val fromCopy: Boolean = false,
    val loaded: Boolean = false,
)

data class ChatUi(
    val chat: String,
    val title: String,
    val lines: List<Line> = emptyList(),
    val loading: Boolean = true,
    val error: Problem? = null,
    val running: Boolean = false,
    val hasEarlier: Boolean = false,
    val fromCopy: Boolean = false,
    val loadingEarlier: Boolean = false,
)

sealed interface PairingUi {
    data object Idle : PairingUi
    data object Connecting : PairingUi
    data class Verify(val code: String, val desktop: String) : PairingUi
    data object Finishing : PairingUi
    data class Done(val desktop: String) : PairingUi
    data class Failed(val problem: Problem?, val link: PairingProblem?) : PairingUi
}

sealed interface Route {
    data object Welcome : Route
    /** The main screen with its tabs: the bottom of every navigation stack after the introduction. */
    data object Home : Route
    data object Link : Route
    data class Chat(val id: String, val title: String) : Route
}

enum class Tab { Sessions, Computers, Settings }

/** Everything the screens show and do. Plain Kotlin (no Android types), so it is tested on the JVM. */
class AppModel(
    private val storage: Storage,
    private val scope: CoroutineScope,
    private val deviceName: String,
    private val clock: () -> Long = { System.currentTimeMillis() / 1000 },
    val client: LinkClient = LinkClient(scope, storage.devices),
) {
    private val _settings = MutableStateFlow(read())
    val settings: StateFlow<Settings> = _settings.asStateFlow()

    private val _sessions = MutableStateFlow(SessionsUi())
    val sessions: StateFlow<SessionsUi> = _sessions.asStateFlow()

    private val _chat = MutableStateFlow<ChatUi?>(null)
    val chat: StateFlow<ChatUi?> = _chat.asStateFlow()

    private val _pairing = MutableStateFlow<PairingUi>(PairingUi.Idle)
    val pairing: StateFlow<PairingUi> = _pairing.asStateFlow()

    private val _stack = MutableStateFlow(listOf<Route>(if (storage.prefs.introduced || storage.devices.active() != null) Route.Home else Route.Welcome))
    val stack: StateFlow<List<Route>> = _stack.asStateFlow()

    private val _tab = MutableStateFlow(Tab.Sessions)
    val tab: StateFlow<Tab> = _tab.asStateFlow()

    val devices get() = storage.devices

    private var verification: Verification? = null
    private var poller: Job? = null
    private var pump: Job? = null
    private var history: List<Message> = emptyList()
    /** Index (on the computer) of the oldest message loaded; -1 when none is. */
    private var from = -1

    private fun read() = Settings(storage.prefs.organize, storage.prefs.theme, storage.prefs.keepCopy, storage.prefs.introduced)

    // ---- navigation

    fun go(route: Route) = _stack.update { it + route }

    fun back(): Boolean {
        val stack = _stack.value
        if (stack.size <= 1) return false
        if (stack.last() is Route.Chat) closeChat()
        if (stack.last() == Route.Link) cancelPairing()
        _stack.value = stack.dropLast(1)
        return true
    }

    fun selectTab(tab: Tab) {
        _tab.value = tab
    }

    fun finishIntro() {
        storage.prefs.introduced = true
        _settings.value = read()
        _stack.value = if (storage.devices.active() == null) listOf(Route.Home, Route.Link) else listOf(Route.Home)
    }

    // ---- settings

    fun setOrganize(value: Organize) {
        storage.prefs.organize = value
        _settings.value = read()
    }

    fun setTheme(value: ThemeChoice) {
        storage.prefs.theme = value
        _settings.value = read()
    }

    fun setKeepCopy(value: Boolean) {
        storage.prefs.keepCopy = value
        if (!value) storage.clearCopy()
        _settings.value = read()
    }

    fun clearCopy() = storage.clearCopy()

    // ---- connection

    fun onShown() {
        client.start()
        startPump()
    }

    fun onHidden() {
        client.stop()
        poller?.cancel()
        pump?.cancel()
    }

    fun networkChanged() = client.kick()

    /** Sends what is waiting each time the connection comes up, and as soon as something new is written. */
    private fun startPump() {
        pump?.cancel()
        pump = scope.launch {
            client.state.collect { state ->
                if (state is LinkState.Connected) {
                    deliverWaiting()
                    refreshSessions()
                    _chat.value?.let { refreshChat(it.chat, latest = true) }
                }
            }
        }
    }

    private suspend fun deliverWaiting() {
        for (message in storage.outbox.due()) deliver(message)
    }

    private suspend fun deliver(message: Outgoing) {
        storage.outbox.mark(message.cid, SendState.Sending)
        publishLines()
        try {
            client.call(JSONObject().put("type", "send").put("chat", message.chat).put("cid", message.cid).put("text", message.text))
            storage.outbox.mark(message.cid, SendState.Sent)
        } catch (e: LinkException) {
            // Whether the computer got it is unknown unless it said no: waiting is safe, because the id is delivered once.
            if (e.problem == Problem.Protocol) storage.outbox.mark(message.cid, SendState.Failed, e.code ?: "rejected")
            else storage.outbox.mark(message.cid, SendState.Waiting)
        }
        publishLines()
    }

    // ---- sessions

    fun refreshSessions() {
        scope.launch {
            _sessions.update { it.copy(loading = true) }
            try {
                val reply = client.call(JSONObject().put("type", "sessions"))
                if (storage.prefs.keepCopy) storage.copy.saveSessions(reply)
                _sessions.value = SessionsUi(SessionList.parse(reply), loading = false, loaded = true)
            } catch (e: LinkException) {
                val copy = if (storage.prefs.keepCopy) storage.copy.sessions() else null
                _sessions.value = if (copy != null) SessionsUi(SessionList.parse(copy), false, e.problem, fromCopy = true, loaded = true)
                else _sessions.value.copy(loading = false, error = e.problem, loaded = true)
            }
        }
    }

    // ---- one conversation

    fun openChat(id: String, title: String) {
        history = emptyList()
        from = -1
        _chat.value = ChatUi(id, title)
        go(Route.Chat(id, title))
        scope.launch { storage.copy.history(id)?.takeIf { storage.prefs.keepCopy }?.let { show(History.parse(it), fromCopy = true) } }
        refreshChat(id, latest = true)
        poller?.cancel()
        poller = scope.launch {
            while (true) {
                delay(2_000)
                if (client.state.value is LinkState.Connected) refreshChat(id, latest = true)
            }
        }
    }

    fun closeChat() {
        poller?.cancel()
        _chat.value = null
    }

    private fun refreshChat(id: String, latest: Boolean) {
        scope.launch {
            try {
                val reply = client.call(JSONObject().put("type", "history").put("chat", id).put("limit", 40))
                if (storage.prefs.keepCopy) storage.copy.saveHistory(id, reply)
                show(History.parse(reply), fromCopy = false)
            } catch (e: LinkException) {
                _chat.update { c -> c?.takeIf { it.chat == id }?.copy(loading = false, error = e.problem) ?: c }
            }
        }
    }

    fun loadEarlier() {
        val current = _chat.value ?: return
        if (current.loadingEarlier || from <= 0) return
        _chat.update { it?.copy(loadingEarlier = true) }
        scope.launch {
            try {
                val reply = client.call(JSONObject().put("type", "history").put("chat", current.chat).put("limit", 40).put("before", from))
                val page = History.parse(reply)
                val known = history.map { it.id }.toSet()
                history = page.messages.filter { it.id !in known } + history
                from = page.from
                publishLines(hasEarlier = from > 0)
            } catch (e: LinkException) {
                _chat.update { it?.copy(error = e.problem) }
            } finally {
                _chat.update { it?.copy(loadingEarlier = false) }
            }
        }
    }

    private fun show(page: History, fromCopy: Boolean) {
        val current = _chat.value ?: return
        if (page.chat != current.chat) return
        // The latest page replaces the newest messages; older ones the person already loaded are kept when they line up.
        val cut = page.messages.firstOrNull()?.let { first -> history.indexOfFirst { it.id == first.id } } ?: -1
        if (history.isNotEmpty() && cut >= 0 && from < page.from) {
            history = history.subList(0, cut) + page.messages
        } else {
            history = page.messages
            from = page.from
        }
        for (out in storage.outbox.forChat(page.chat)) if (out.state == SendState.Sent && Conversation.arrived(history, out)) storage.outbox.remove(out.cid)
        _chat.value = current.copy(
            lines = Conversation.lines(history, storage.outbox.forChat(page.chat)),
            loading = false, error = null, running = page.running, hasEarlier = from > 0, fromCopy = fromCopy,
        )
    }

    private fun publishLines(hasEarlier: Boolean? = null) {
        _chat.update { c -> c?.copy(lines = Conversation.lines(history, storage.outbox.forChat(c.chat)), hasEarlier = hasEarlier ?: c.hasEarlier) }
    }

    /** Writes a message: it is kept (sealed) until the computer confirms it, and shows its state meanwhile. */
    fun send(text: String) {
        val current = _chat.value ?: return
        if (text.isBlank()) return
        storage.outbox.enqueue(current.chat, text, history.lastOrNull()?.id)
        publishLines()
        scope.launch { if (client.state.value is LinkState.Connected) deliverWaiting() }
    }

    fun retry(cid: String) {
        storage.outbox.mark(cid, SendState.Waiting)
        publishLines()
        scope.launch { if (client.state.value is LinkState.Connected) deliverWaiting() }
    }

    fun discard(cid: String) {
        storage.outbox.remove(cid)
        publishLines()
    }

    // ---- linking a computer

    fun startPairing(code: String) {
        _pairing.value = PairingUi.Connecting
        scope.launch {
            try {
                val link = PairingLink.parse(code, clock())
                val v = Pairing.begin(link, deviceName)
                verification = v
                _pairing.value = PairingUi.Verify(v.code, v.desktopName)
            } catch (e: PairingException) {
                _pairing.value = PairingUi.Failed(null, e.problem)
            } catch (e: LinkException) {
                _pairing.value = PairingUi.Failed(e.problem, null)
            }
        }
    }

    fun confirmPairing(accept: Boolean) {
        val v = verification ?: return
        _pairing.value = if (accept) PairingUi.Finishing else PairingUi.Idle
        scope.launch {
            try {
                val desktop = v.confirm(accept, clock())
                storage.devices.add(desktop)
                verification = null
                client.refresh()
                _pairing.value = PairingUi.Done(desktop.name)
            } catch (e: LinkException) {
                verification = null
                _pairing.value = if (e.problem == Problem.Declined && !accept) PairingUi.Idle else PairingUi.Failed(e.problem, null)
            }
        }
    }

    fun cancelPairing() {
        verification?.cancel()
        verification = null
        _pairing.value = PairingUi.Idle
    }

    fun resetPairing() {
        _pairing.value = PairingUi.Idle
    }

    fun doneLinking() {
        _pairing.value = PairingUi.Idle
        _stack.value = listOf(Route.Home)
        _tab.value = Tab.Sessions
    }

    // ---- linked computers

    fun rename(id: String, name: String) {
        storage.devices.update(id) { it.copy(name = sh.zeren.link.protocol.Protocol.cleanName(name)) }
        _settings.value = read()
    }

    fun addAddress(id: String, text: String): Boolean {
        val address = Address.parse(text) ?: return false
        storage.devices.update(id) { it.copy(manual = (it.manual + address).distinct()) }
        client.kick()
        _settings.value = read()
        return true
    }

    fun removeAddress(id: String, address: Address) {
        storage.devices.update(id) { it.copy(manual = it.manual - address, addresses = it.addresses - address) }
        _settings.value = read()
    }

    /** Removes the link here, and on the computer when it can be reached. Returns whether the computer was told. */
    suspend fun unlink(id: String): Boolean {
        val told = client.unlinkOnComputer()
        storage.devices.remove(id)
        storage.clearCopy()
        _sessions.value = SessionsUi()
        client.refresh()
        _settings.value = read()
        return told
    }

    /** The computer already removed this phone: only the local half is left to do. */
    fun forgetLocally(id: String) {
        storage.devices.remove(id)
        storage.clearCopy()
        _sessions.value = SessionsUi()
        client.refresh()
        _settings.value = read()
    }
}
