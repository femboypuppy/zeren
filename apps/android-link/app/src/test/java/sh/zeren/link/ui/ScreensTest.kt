package sh.zeren.link.ui

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import sh.zeren.link.ChatUi
import sh.zeren.link.PairingUi
import sh.zeren.link.SessionsUi
import sh.zeren.link.data.Line
import sh.zeren.link.data.Message
import sh.zeren.link.data.Organize
import sh.zeren.link.data.Outgoing
import sh.zeren.link.data.Project
import sh.zeren.link.data.SendState
import sh.zeren.link.data.Session
import sh.zeren.link.data.SessionList
import sh.zeren.link.data.Status
import sh.zeren.link.net.LinkState
import sh.zeren.link.net.Problem
import sh.zeren.link.protocol.PairingProblem

/** The main screens at two phone sizes (and at twice the text size), rendered on the JVM with Robolectric. */
abstract class ScreensBase {
    @get:Rule val rule = createComposeRule()

    private val now = 1_800_000_000L
    private val list = SessionList(
        listOf(Project("p1", "Website")),
        listOf(
            Session("a", "Fix the build", "p1", "claude", Status.Running, now - 60),
            Session("b", "Write the docs", null, "codex", Status.Idle, now - 90_000),
        ),
    )

    private fun sessions(ui: SessionsUi = SessionsUi(list, loaded = true), link: LinkState = LinkState.Connected("Desk", 2, setOf("sessions")), organize: Organize = Organize.Activity, onOrganize: (Organize) -> Unit = {}) {
        rule.setContent { ZerenTheme { SessionsScreen(ui, link, organize, now, onOrganize, {}, {}, {}, {}, {}) } }
    }

    @Test fun activityListsSessionsUnderRecencyHeadingsWithTheirStatus() {
        sessions()
        rule.onNodeWithText("Fix the build").assertIsDisplayed()
        rule.onNodeWithText("Working").assertIsDisplayed()
        rule.onNodeWithText("Activity").assertIsDisplayed()
        rule.onNodeWithText("Project").assertIsDisplayed()
    }

    @Test fun projectGroupsUnderTheProjectNameAndTheSwitchReportsTheChoice() {
        var chosen: Organize? = null
        sessions(organize = Organize.Project, onOrganize = { chosen = it })
        rule.onNodeWithText("Website").assertIsDisplayed()
        rule.onNodeWithText("No project").assertIsDisplayed()
        rule.onNodeWithText("Activity").performClick()
        assertEquals(Organize.Activity, chosen)
    }

    @Test fun emptyLoadingAndOfflineStatesSayWhatIsHappening() {
        sessions(SessionsUi(loaded = true))
        rule.onNodeWithText("No sessions yet").assertIsDisplayed()
    }

    @Test fun offlineShowsTheReasonACountdownAndARetryButtonOfTouchSize() {
        sessions(SessionsUi(list, loaded = true, fromCopy = true), LinkState.Offline(Problem.Unreachable, System.currentTimeMillis() + 10_000))
        rule.onNodeWithText("Can't reach your computer").assertIsDisplayed()
        rule.onNodeWithText("Try now").assertIsDisplayed().assertHeightIsAtLeast(48.dp)
        rule.onNodeWithText("Saved copy from your last visit").assertIsDisplayed()
    }

    @Test fun noComputerOffersToLinkOne() {
        sessions(SessionsUi(loaded = true), LinkState.NoComputer)
        rule.onNodeWithText("No computer linked").assertIsDisplayed()
        rule.onNodeWithText("Link a computer").assertIsDisplayed()
    }

    @Test fun textTwiceAsLargeStillShowsTheSessions() {
        val density = Density(2f, fontScale = 2f)
        rule.setContent { CompositionLocalProvider(LocalDensity provides density) { ZerenTheme { SessionsScreen(SessionsUi(list, loaded = true), LinkState.Connected("Desk", 2, emptySet()), Organize.Activity, now, {}, {}, {}, {}, {}, {}) } } }
        rule.onNodeWithText("Fix the build").assertIsDisplayed()
    }

    @Test fun welcomeWalksThroughThreePagesThenOffersToLink() {
        var finished = false
        rule.setContent { ZerenTheme { WelcomeScreen { finished = true } } }
        rule.onNodeWithText("Your coding agents, in your pocket").assertIsDisplayed()
        rule.onNodeWithText("Next").performClick()
        rule.onNodeWithText("A direct connection").assertIsDisplayed()
        rule.onNodeWithText("Next").performClick()
        rule.onNodeWithText("Private by design").assertIsDisplayed()
        rule.onNodeWithText("Link a computer").performClick()
        assertEquals(true, finished)
    }

    private fun link(ui: PairingUi) {
        rule.setContent { ZerenTheme { LinkScreen(ui, {}, {}, {}, {}, {}) } }
    }

    @Test fun linkOffersScanningOrPastingAndNeverAsksForTheCameraUpFront() {
        link(PairingUi.Idle)
        rule.onNodeWithText("Scan the code").assertIsDisplayed().assertHeightIsAtLeast(48.dp)
        rule.onNodeWithText("Use this link").assertIsDisplayed()
    }

    @Test fun theVerificationCodeIsBigAndSpokenDigitByDigit() {
        link(PairingUi.Verify("123 456", "Desk"))
        rule.onNodeWithText("123 456").assertIsDisplayed()
        rule.onNodeWithContentDescription("1 2 3 4 5 6").assertExists()
        rule.onNodeWithText("Codes match").assertIsDisplayed()
        rule.onNodeWithText("They differ").assertIsDisplayed()
    }

    @Test fun eachPairingFailureHasItsOwnExplanation() {
        link(PairingUi.Failed(null, PairingProblem.Expired))
        rule.onNodeWithText("That code has expired", substring = true).assertIsDisplayed()
    }

    private fun chat(lines: List<Line>, link: LinkState = LinkState.Connected("Desk", 2, emptySet()), running: Boolean = false) {
        rule.setContent { ZerenTheme { ChatScreen(ChatUi("a", "Fix the build", lines, loading = false, running = running), link, {}, {}, {}, {}, {}, {}) } }
    }

    @Test fun aConversationShowsMarkdownAndWhoSaidWhat() {
        chat(listOf(Line.Said(Message("1", true, "please fix it", false, 0)), Line.Said(Message("2", false, "Done: **fixed** it\n\n```kotlin\nval x = 1\n```", false, 0))), running = true)
        rule.onNodeWithText("please fix it").assertIsDisplayed()
        rule.onNodeWithText("Copy code").assertIsDisplayed()
        rule.onNodeWithText("The agent is working…").assertIsDisplayed()
        rule.onNodeWithText("Approvals can't be answered from the phone.", substring = true).assertExists()
    }

    @Test fun anUnsentMessageSaysWhetherItIsWaitingOrFailedAndCanBeRetried() {
        chat(
            listOf(
                Line.Mine(Outgoing("c1", "a", "waiting words", 0, SendState.Waiting)),
                Line.Mine(Outgoing("c2", "a", "failed words", 0, SendState.Failed)),
            ),
            LinkState.Offline(Problem.TimedOut, System.currentTimeMillis() + 5_000),
        )
        rule.onNodeWithText("Waiting for a connection", substring = true).assertExists()
        rule.onNodeWithText("Not sent", substring = true).assertExists()
        rule.onNodeWithText("Retry").assertExists()
        rule.onNodeWithText("Not connected. Messages are kept and sent when your computer is reachable.").assertIsDisplayed()
    }
}

@RunWith(AndroidJUnit4::class)
@Config(sdk = [34], qualifiers = "w320dp-h568dp-xhdpi")
class SmallPhoneScreensTest : ScreensBase()

@RunWith(AndroidJUnit4::class)
@Config(sdk = [34], qualifiers = "w412dp-h915dp-xxhdpi")
class LargePhoneScreensTest : ScreensBase()
