package sh.zeren.link.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import sh.zeren.link.AppModel
import sh.zeren.link.Route
import sh.zeren.link.Tab
import sh.zeren.link.data.ThemeChoice

@Composable
fun ZerenLinkRoot(model: AppModel, version: String) {
    val settings by model.settings.collectAsStateWithLifecycle()
    val dark = when (settings.theme) {
        ThemeChoice.System -> isSystemInDarkTheme()
        ThemeChoice.Light -> false
        ThemeChoice.Dark -> true
    }
    ZerenTheme(dark) {
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            val stack by model.stack.collectAsStateWithLifecycle()
            BackHandler(enabled = stack.size > 1) { model.back() }
            AnimatedContent(
                targetState = stack.last(),
                transitionSpec = {
                    val deeper = targetState is Route.Chat || targetState == Route.Link
                    if (deeper) (slideInHorizontally { it / 5 } + fadeIn()) togetherWith (fadeOut())
                    else fadeIn() togetherWith (slideOutHorizontally { it / 5 } + fadeOut())
                },
                label = "route",
            ) { route ->
                when (route) {
                    Route.Welcome -> WelcomeScreen(onFinish = model::finishIntro)
                    Route.Home -> Home(model, version)
                    Route.Link -> {
                        val pairing by model.pairing.collectAsStateWithLifecycle()
                        LinkScreen(pairing, model::startPairing, model::confirmPairing, model::resetPairing, model::doneLinking, onBack = { model.back() })
                    }
                    is Route.Chat -> {
                        val chat by model.chat.collectAsStateWithLifecycle()
                        val link by model.client.state.collectAsStateWithLifecycle()
                        chat?.let {
                            ChatScreen(it, link, { model.back() }, model::send, model::retry, model::discard, model::loadEarlier, model.client::kick)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Home(model: AppModel, version: String) {
    val tab by model.tab.collectAsStateWithLifecycle()
    val settings by model.settings.collectAsStateWithLifecycle()
    val sessions by model.sessions.collectAsStateWithLifecycle()
    val link by model.client.state.collectAsStateWithLifecycle()
    val scope = rememberCoroutineScope()
    var cleared by remember { mutableStateOf(false) }
    var now by remember { mutableStateOf(System.currentTimeMillis() / 1000) }
    LaunchedEffect(Unit) { while (true) { delay(60_000); now = System.currentTimeMillis() / 1000 } }
    LaunchedEffect(cleared) { if (cleared) { delay(3000); cleared = false } }
    Scaffold(bottomBar = { BottomTabs(tab, model::selectTab) }) { padding ->
        Box(Modifier.padding(padding).fillMaxSize()) {
            when (tab) {
                Tab.Sessions -> SessionsScreen(
                    sessions, link, settings.organize, now, model::setOrganize,
                    { model.openChat(it.id, it.title) }, model::refreshSessions, model.client::kick,
                    { model.go(Route.Link) }, { model.forgetLocally(model.devices.active()?.id ?: "") },
                )
                Tab.Computers -> ComputersScreen(
                    model.devices.all(), model.devices.unreadable, link, { model.go(Route.Link) }, model::rename, model::addAddress,
                    model::removeAddress, model.client::kick, { id -> scope.launch { model.unlink(id) } }, model::forgetLocally,
                )
                Tab.Settings -> SettingsScreen(settings, version, cleared, model::setTheme, model::setKeepCopy, { model.clearCopy(); cleared = true })
            }
        }
    }
}
