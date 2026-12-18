package sh.zeren.link.data

import org.json.JSONObject
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId

enum class Status { Idle, Running, Waiting }

data class Project(val id: String, val name: String)

data class Session(
    val id: String,
    val title: String,
    val project: String?,
    val agent: String?,
    val status: Status,
    val updated: Long,
)

data class Message(val id: String, val fromMe: Boolean, val text: String, val cut: Boolean, val at: Long)

data class SessionList(val projects: List<Project>, val sessions: List<Session>, val cut: Boolean = false) {
    companion object {
        val Empty = SessionList(emptyList(), emptyList())

        fun parse(reply: JSONObject): SessionList {
            val projects = reply.optJSONArray("projects")?.let { a -> (0 until a.length()).map { a.getJSONObject(it).let { p -> Project(p.getString("id"), p.optString("name", "Project")) } } } ?: emptyList()
            val sessions = reply.optJSONArray("sessions")?.let { a ->
                (0 until a.length()).map { i ->
                    val s = a.getJSONObject(i)
                    Session(
                        s.getString("id"),
                        s.optString("title", "").ifBlank { "New session" },
                        s.optString("project", "").ifEmpty { null },
                        s.optString("agent", "").ifEmpty { null },
                        when (s.optString("status")) { "running" -> Status.Running; "waiting" -> Status.Waiting; else -> Status.Idle },
                        s.optLong("updated", 0),
                    )
                }
            } ?: emptyList()
            return SessionList(projects, sessions, reply.optBoolean("cut", false))
        }
    }
}

data class History(val chat: String, val messages: List<Message>, val from: Int, val total: Int, val running: Boolean, val more: Boolean) {
    /** Whether older messages can be asked for. */
    val hasEarlier: Boolean get() = from > 0

    companion object {
        fun parse(reply: JSONObject): History {
            val a = reply.optJSONArray("messages")
            val messages = if (a == null) emptyList() else (0 until a.length()).map { i ->
                val m = a.getJSONObject(i)
                Message(m.getString("id"), m.optString("role") == "user", m.optString("text"), m.optBoolean("cut"), m.optLong("at", 0))
            }
            return History(reply.optString("chat"), messages, reply.optInt("from", 0), reply.optInt("total", messages.size), reply.optBoolean("running"), reply.optBoolean("more"))
        }
    }
}

enum class Recency { Today, Yesterday, ThisWeek, Earlier }

/** One group in the list: a recency heading (Activity), a project (Project), or none. */
data class Section(val key: String, val recency: Recency?, val project: Project?, val sessions: List<Session>)

object Organizer {
    /**
     * Activity: every session, newest first, under Today / Yesterday / This week / Earlier.
     * Project: sessions grouped by their project (newest activity first), then those with no project.
     */
    fun organize(list: SessionList, mode: Organize, nowSeconds: Long, zone: ZoneId = ZoneId.systemDefault()): List<Section> {
        val newest = list.sessions.sortedByDescending { it.updated }
        return when (mode) {
            Organize.Activity -> {
                val today = Instant.ofEpochSecond(nowSeconds).atZone(zone).toLocalDate()
                newest.groupBy { recency(it.updated, today, zone) }
                    .toSortedMap()
                    .map { (r, items) -> Section("recency:$r", r, null, items) }
            }
            Organize.Project -> {
                val byProject = newest.groupBy { s -> list.projects.firstOrNull { it.id == s.project } }
                val named = byProject.filterKeys { it != null }.entries.sortedByDescending { it.value.first().updated }
                    .map { (p, items) -> Section("project:${p!!.id}", null, p, items) }
                val loose = byProject[null]?.let { listOf(Section("project:none", null, null, it)) } ?: emptyList()
                named + loose
            }
        }
    }

    private fun recency(updated: Long, today: LocalDate, zone: ZoneId): Recency {
        val day = Instant.ofEpochSecond(updated).atZone(zone).toLocalDate()
        return when {
            !day.isBefore(today) -> Recency.Today
            day == today.minusDays(1) -> Recency.Yesterday
            day.isAfter(today.minusDays(7)) -> Recency.ThisWeek
            else -> Recency.Earlier
        }
    }
}

/** What the conversation shows: what the computer returned, then what is still on its way, each with its state. */
sealed interface Line {
    val key: String
    data class Said(val message: Message) : Line { override val key get() = message.id }
    data class Mine(val outgoing: Outgoing) : Line { override val key get() = "out:" + outgoing.cid }
}

object Conversation {
    /** A message that was sent shows up in history as the same text from the person, after the last one seen when it was written. */
    fun arrived(history: List<Message>, out: Outgoing): Boolean {
        val start = out.after?.let { id -> history.indexOfFirst { it.id == id }.takeIf { it >= 0 }?.plus(1) } ?: 0
        return history.drop(start).any { it.fromMe && it.text.trim() == out.text }
    }

    fun lines(history: List<Message>, outbox: List<Outgoing>): List<Line> =
        history.map { Line.Said(it) } + outbox.filterNot { it.state == SendState.Sent && arrived(history, it) }.map { Line.Mine(it) }
}
