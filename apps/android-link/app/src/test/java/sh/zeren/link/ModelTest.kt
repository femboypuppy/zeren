package sh.zeren.link

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import sh.zeren.link.data.Conversation
import sh.zeren.link.data.Message
import sh.zeren.link.data.Organize
import sh.zeren.link.data.Organizer
import sh.zeren.link.data.Outgoing
import sh.zeren.link.data.Project
import sh.zeren.link.data.Recency
import sh.zeren.link.data.SendState
import sh.zeren.link.data.Session
import sh.zeren.link.data.SessionList
import sh.zeren.link.data.Status
import sh.zeren.link.ui.Block
import sh.zeren.link.ui.Markdown
import sh.zeren.link.ui.Span
import java.time.ZoneOffset

class ModelTest {
    private val day = 86_400L
    private val now = 1_800_000_000L + 12 * 3600 - (1_800_000_000L % day) // noon UTC on some day
    private val utc = ZoneOffset.UTC

    private fun session(id: String, project: String?, updated: Long, title: String = id) = Session(id, title, project, null, Status.Idle, updated)

    private val list = SessionList(
        listOf(Project("p1", "Website"), Project("p2", "API")),
        listOf(
            session("a", "p1", now - 60),
            session("b", "p2", now - day - 60),
            session("c", null, now - 3 * day),
            session("d", "p1", now - 30 * day),
            session("e", "p2", now - 10),
        ),
    )

    @Test fun activityListsEverySessionNewestFirstUnderRecencyHeadings() {
        val sections = Organizer.organize(list, Organize.Activity, now, utc)
        assertEquals(listOf(Recency.Today, Recency.Yesterday, Recency.ThisWeek, Recency.Earlier), sections.map { it.recency })
        assertEquals(listOf("e", "a", "b", "c", "d"), sections.flatMap { it.sessions }.map { it.id })
    }

    @Test fun projectGroupsSessionsByProjectWithTheMostRecentProjectFirstAndLooseOnesLast() {
        val sections = Organizer.organize(list, Organize.Project, now, utc)
        assertEquals(listOf("API", "Website", null), sections.map { it.project?.name })
        assertEquals(listOf("e", "b"), sections[0].sessions.map { it.id })
        assertEquals(listOf("a", "d"), sections[1].sessions.map { it.id })
        assertEquals(listOf("c"), sections[2].sessions.map { it.id })
    }

    @Test fun aSessionWhoseProjectIsUnknownIsListedAsHavingNoProject() {
        val sections = Organizer.organize(SessionList(emptyList(), listOf(session("x", "gone", now))), Organize.Project, now, utc)
        assertEquals(listOf(null), sections.map { it.project })
        assertEquals(1, sections.single().sessions.size)
    }

    @Test fun anEmptyListIsNoSections() {
        assertTrue(Organizer.organize(SessionList.Empty, Organize.Activity, now, utc).isEmpty())
        assertTrue(Organizer.organize(SessionList.Empty, Organize.Project, now, utc).isEmpty())
    }

    private fun said(id: String, mine: Boolean, text: String) = Message(id, mine, text, false, 0)
    private fun out(text: String, state: SendState, after: String? = "m1") = Outgoing("cid-$text", "chat", text, 0, state, after)

    @Test fun aSentMessageDisappearsOnceItAppearsInTheHistoryAndNotBefore() {
        val history = listOf(said("m1", false, "hi"))
        val waiting = Conversation.lines(history, listOf(out("go", SendState.Sent)))
        assertEquals(2, waiting.size)
        val arrived = Conversation.lines(history + said("m2", true, "go"), listOf(out("go", SendState.Sent)))
        assertEquals(2, arrived.size)
        assertTrue(arrived.all { it is sh.zeren.link.data.Line.Said })
    }

    @Test fun anEarlierMessageWithTheSameWordsDoesNotHideANewOne() {
        val history = listOf(said("m0", true, "go"), said("m1", false, "ok"))
        assertTrue(Conversation.lines(history, listOf(out("go", SendState.Sent))).any { it is sh.zeren.link.data.Line.Mine })
    }

    @Test fun aMessageThatWasNotConfirmedStaysVisibleWhateverItsState() {
        val history = listOf(said("m1", false, "hi"), said("m2", true, "go"))
        for (state in listOf(SendState.Waiting, SendState.Sending, SendState.Failed)) {
            assertTrue(state.name, Conversation.lines(history, listOf(out("go", state))).any { it is sh.zeren.link.data.Line.Mine })
        }
    }

    @Test fun markdownKeepsCodeBlocksListsAndInlineStyles() {
        val blocks = Markdown.parse("# Title\n\nSome **bold** and `code` and [a link](https://x.y).\n\n- one\n- two\n\n1. first\n2. second\n\n```kotlin\nval x = 1\n```\n\n> quoted\n\n---")
        assertTrue(blocks[0] is Block.Heading)
        val paragraph = blocks[1] as Block.Paragraph
        assertTrue(paragraph.spans.any { it is Span.Bold && it.text == "bold" })
        assertTrue(paragraph.spans.any { it is Span.Code && it.text == "code" })
        assertTrue(paragraph.spans.any { it is Span.Link && it.url == "https://x.y" })
        assertEquals(2, (blocks[2] as Block.Bullets).items.size)
        assertEquals(2, (blocks[3] as Block.Numbered).items.size)
        assertEquals(Block.Code("kotlin", "val x = 1"), blocks[4])
        assertTrue(blocks[5] is Block.Quote)
        assertEquals(Block.Rule, blocks[6])
    }

    @Test fun aCodeBlockStillStreamingShowsWhatHasArrived() {
        assertEquals(Block.Code("", "partial\nlines"), Markdown.parse("```\npartial\nlines").single())
    }

    @Test fun unclosedMarkersStayPlainText() {
        assertEquals(listOf<Span>(Span.Text("2 * 3 and **open and `tick")), Markdown.spans("2 * 3 and **open and `tick"))
    }
}
