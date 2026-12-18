package sh.zeren.link.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.text.style.TextOverflow
import sh.zeren.link.ChatUi
import sh.zeren.link.R
import sh.zeren.link.SessionsUi
import sh.zeren.link.Tab
import sh.zeren.link.data.Line
import sh.zeren.link.data.Message
import sh.zeren.link.data.Organize
import sh.zeren.link.data.Outgoing
import sh.zeren.link.data.Recency
import sh.zeren.link.data.SendState
import sh.zeren.link.data.Organizer
import sh.zeren.link.data.Session
import sh.zeren.link.net.LinkState

@Composable
fun BottomTabs(selected: Tab, onSelect: (Tab) -> Unit) {
    NavigationBar {
        listOf(
            Triple(Tab.Sessions, R.string.tab_sessions, Icons.AutoMirrored.Filled.List),
            Triple(Tab.Computers, R.string.tab_computers, Icons.Filled.Home),
            Triple(Tab.Settings, R.string.tab_settings, Icons.Filled.Settings),
        ).forEach { (tab, label, icon) ->
            NavigationBarItem(
                selected = selected == tab, onClick = { onSelect(tab) },
                icon = { Icon(icon, contentDescription = null) }, label = { Text(stringResource(label)) },
                modifier = Modifier.heightIn(min = MinTouch),
            )
        }
    }
}

/** The list of sessions with the Activity | Project switch: the same two views as the desktop. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SessionsScreen(
    ui: SessionsUi,
    link: LinkState,
    organize: Organize,
    nowSeconds: Long,
    onOrganize: (Organize) -> Unit,
    onOpen: (Session) -> Unit,
    onRefresh: () -> Unit,
    onRetry: () -> Unit,
    onLink: () -> Unit,
    onRemoveUnlinked: () -> Unit,
) {
    val spacing = LocalSpacing.current
    val sections = remember(ui.list, organize, nowSeconds / 60) { Organizer.organize(ui.list, organize, nowSeconds) }
    val organizeLabel = stringResource(R.string.organize_label)
    Scaffold(topBar = { TopAppBar(title = { Text(stringResource(R.string.sessions_title), Modifier.semantics { heading() }) }) }) { padding ->
        LazyColumn(Modifier.padding(padding).fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = spacing.l)) {
            item(key = "organize") {
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(horizontal = spacing.m, vertical = spacing.s).semantics { contentDescription = organizeLabel }) {
                    listOf(Organize.Activity to R.string.organize_activity, Organize.Project to R.string.organize_project).forEachIndexed { i, (value, label) ->
                        SegmentedButton(
                            selected = organize == value, onClick = { onOrganize(value) },
                            shape = SegmentedButtonDefaults.itemShape(i, 2),
                            modifier = Modifier.heightIn(min = MinTouch),
                        ) { Text(stringResource(label)) }
                    }
                }
            }
            item(key = "banner") {
                ConnectionBanner(link, onRetry, onLink, onRemoveUnlinked, Modifier.padding(horizontal = spacing.m, vertical = spacing.xs))
            }
            if (ui.fromCopy) item(key = "copy") {
                Text(
                    stringResource(R.string.sessions_from_copy), Modifier.padding(horizontal = spacing.m, vertical = spacing.xs),
                    style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            when {
                sections.isEmpty() && ui.loading && !ui.loaded -> item(key = "loading") { Loading(stringResource(R.string.sessions_loading)) }
                sections.isEmpty() && link is LinkState.Connected && ui.loaded -> item(key = "empty") {
                    Empty(stringResource(R.string.sessions_empty_title), stringResource(R.string.sessions_empty_body))
                }
                else -> sections.forEach { section ->
                    item(key = section.key) {
                        Text(
                            sectionTitle(section), Modifier.padding(start = spacing.m, end = spacing.m, top = spacing.m, bottom = spacing.xs).semantics { heading() },
                            style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    items(section.sessions, key = { it.id }) { s -> SessionRow(s, ui.list.projects.firstOrNull { it.id == s.project }?.name, organize, { onOpen(s) }) }
                }
            }
            if (ui.list.cut) item(key = "cut") {
                Text(stringResource(R.string.sessions_cut), Modifier.padding(spacing.m), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun sectionTitle(section: sh.zeren.link.data.Section): String = when {
    section.recency == Recency.Today -> stringResource(R.string.recency_today)
    section.recency == Recency.Yesterday -> stringResource(R.string.recency_yesterday)
    section.recency == Recency.ThisWeek -> stringResource(R.string.recency_week)
    section.recency == Recency.Earlier -> stringResource(R.string.recency_earlier)
    section.project != null -> section.project.name
    else -> stringResource(R.string.no_project)
}

@Composable
private fun SessionRow(session: Session, project: String?, organize: Organize, onClick: () -> Unit) {
    val spacing = LocalSpacing.current
    val status = when (session.status) {
        sh.zeren.link.data.Status.Running -> stringResource(R.string.status_running)
        sh.zeren.link.data.Status.Waiting -> stringResource(R.string.status_waiting)
        sh.zeren.link.data.Status.Idle -> stringResource(R.string.status_idle)
    }
    val time = relativeTime(session.updated)
    val detail = listOfNotNull(project.takeIf { organize == Organize.Activity }, session.agent).joinToString(" \u00b7 ")
    Column(
        Modifier.fillMaxWidth().clickable(onClick = onClick).heightIn(min = 64.dp).padding(horizontal = spacing.m, vertical = spacing.s)
            .semantics(mergeDescendants = true) { contentDescription = "${session.title}. $status. $detail. $time" },
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Text(session.title, style = MaterialTheme.typography.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(spacing.s)) {
            StatusChip(session.status)
            val rest = listOf(detail, time).filter { it.isNotEmpty() }.joinToString(" \u00b7 ")
            if (rest.isNotEmpty()) Text(rest, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
fun ChatScreen(
    ui: ChatUi,
    link: LinkState,
    onBack: () -> Unit,
    onSend: (String) -> Unit,
    onRetry: (String) -> Unit,
    onDiscard: (String) -> Unit,
    onEarlier: () -> Unit,
    onRetryConnection: () -> Unit,
) {
    val spacing = LocalSpacing.current
    val context = LocalContext.current
    var draft by rememberSaveable { mutableStateOf("") }
    val list = rememberLazyListState()
    val connected = link is LinkState.Connected
    // Stay at the bottom as replies arrive, unless the person has scrolled up to read.
    val atBottom by remember { derivedAtBottom(list) }
    LaunchedEffect(ui.lines.size) { if (ui.lines.isNotEmpty() && (atBottom || ui.lines.size <= 2)) list.animateScrollToItem(maxOf(0, list.layoutInfo.totalItemsCount - 1)) }
    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Column {
                        Text(ui.title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleMedium)
                        if (ui.running) Text(stringResource(R.string.chat_working), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
                    }
                },
                navigationIcon = { IconButton(onBack, Modifier.size(MinTouch)) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.chat_back)) } },
            )
        },
        bottomBar = {
            Column(Modifier.imePadding().navigationBarsPadding()) {
                if (!connected) {
                    Text(
                        stringResource(R.string.chat_offline_composer),
                        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainer).padding(spacing.s).semantics { liveRegion = LiveRegionMode.Polite },
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
                Row(Modifier.fillMaxWidth().padding(spacing.s), verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(spacing.s)) {
                    OutlinedTextField(
                        draft, { draft = it }, Modifier.weight(1f),
                        placeholder = { Text(stringResource(R.string.chat_message_hint)) },
                        maxLines = 6, shape = MaterialTheme.shapes.large,
                    )
                    Button(
                        { onSend(draft); draft = "" },
                        enabled = draft.isNotBlank(),
                        modifier = Modifier.size(56.dp),
                        contentPadding = androidx.compose.foundation.layout.PaddingValues(0.dp),
                    ) { Icon(Icons.AutoMirrored.Filled.Send, stringResource(R.string.chat_send)) }
                }
            }
        },
    ) { padding ->
        Box(Modifier.padding(padding).fillMaxSize()) {
            LazyColumn(Modifier.fillMaxSize(), state = list, contentPadding = androidx.compose.foundation.layout.PaddingValues(spacing.m), verticalArrangement = Arrangement.spacedBy(spacing.m)) {
                if (ui.fromCopy) item(key = "copy") { Notice(stringResource(R.string.tab_sessions), stringResource(R.string.chat_from_copy)) }
                if (!connected && link !is LinkState.Connecting) item(key = "conn") {
                    ConnectionBanner(link, onRetryConnection, {}, {})
                }
                if (ui.hasEarlier) item(key = "earlier") {
                    TextButton(onEarlier, Modifier.fillMaxWidth().heightIn(min = MinTouch), enabled = !ui.loadingEarlier) { Text(stringResource(R.string.chat_earlier)) }
                }
                when {
                    ui.loading && ui.lines.isEmpty() -> item(key = "loading") { Loading(stringResource(R.string.chat_loading)) }
                    ui.lines.isEmpty() -> item(key = "empty") { Empty(stringResource(R.string.chat_empty), "") }
                }
                items(ui.lines, key = { it.key }) { line ->
                    when (line) {
                        is Line.Said -> MessageView(line.message, onCopy = { copyToClipboard(context, it) })
                        is Line.Mine -> OutgoingView(line.outgoing, onRetry, onDiscard)
                    }
                }
                item(key = "approvals") {
                    Text(stringResource(R.string.chat_approvals_note), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}

private fun derivedAtBottom(list: androidx.compose.foundation.lazy.LazyListState) = androidx.compose.runtime.derivedStateOf {
    val info = list.layoutInfo
    info.totalItemsCount == 0 || (info.visibleItemsInfo.lastOrNull()?.index ?: 0) >= info.totalItemsCount - 2
}

@Composable
private fun MessageView(message: Message, onCopy: (String) -> Unit) {
    val spacing = LocalSpacing.current
    val who = stringResource(if (message.fromMe) R.string.you else R.string.agent)
    if (message.fromMe) {
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
            Surface(
                Modifier.widthIn(max = 320.dp).semantics(mergeDescendants = true) { contentDescription = "$who: ${message.text}" },
                shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surfaceContainerHigh,
            ) {
                SelectionContainer { Text(message.text, Modifier.padding(horizontal = spacing.m, vertical = spacing.s + 2.dp), style = MaterialTheme.typography.bodyLarge) }
            }
        }
    } else {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(spacing.s)) {
            SelectionContainer { Column(verticalArrangement = Arrangement.spacedBy(spacing.s)) { Blocks(Markdown.parse(message.text), onCopy) } }
            if (message.cut) Text(stringResource(R.string.chat_cut), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            val label = stringResource(R.string.chat_copy)
            TextButton({ onCopy(message.text) }, Modifier.heightIn(min = MinTouch).semantics { contentDescription = "$label ($who)" }) { Text(label, style = MaterialTheme.typography.labelMedium) }
        }
    }
}

@Composable
private fun Blocks(blocks: List<Block>, onCopy: (String) -> Unit) {
    val spacing = LocalSpacing.current
    val link = MaterialTheme.colorScheme.primary
    val codeBackground = MaterialTheme.colorScheme.surfaceContainerHigh
    blocks.forEach { block ->
        when (block) {
            is Block.Paragraph -> Text(styled(block.spans, link, codeBackground), style = MaterialTheme.typography.bodyLarge)
            is Block.Heading -> Text(
                styled(block.spans, link, codeBackground),
                style = if (block.level <= 2) MaterialTheme.typography.titleLarge else MaterialTheme.typography.titleMedium,
                modifier = Modifier.semantics { heading() },
            )
            is Block.Quote -> Row(Modifier.fillMaxWidth()) {
                Box(Modifier.width(3.dp).heightIn(min = 20.dp).background(MaterialTheme.colorScheme.outlineVariant))
                Text(styled(block.spans, link, codeBackground), Modifier.padding(start = spacing.s), style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            is Block.Bullets -> Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                block.items.forEach { Row { Text("\u2022 ", style = MaterialTheme.typography.bodyLarge); Text(styled(it, link, codeBackground), style = MaterialTheme.typography.bodyLarge) } }
            }
            is Block.Numbered -> Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                block.items.forEachIndexed { i, item -> Row { Text("${i + 1}. ", style = MaterialTheme.typography.bodyLarge); Text(styled(item, link, codeBackground), style = MaterialTheme.typography.bodyLarge) } }
            }
            Block.Rule -> Box(Modifier.fillMaxWidth().height(1.dp).background(MaterialTheme.colorScheme.outlineVariant))
            is Block.Code -> CodeBlock(block, onCopy)
        }
    }
}

@Composable
private fun CodeBlock(block: Block.Code, onCopy: (String) -> Unit) {
    val spacing = LocalSpacing.current
    Surface(Modifier.fillMaxWidth(), shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
        Column {
            Row(Modifier.fillMaxWidth().padding(start = spacing.m), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
                Text(block.language.ifEmpty { "code" }, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                TextButton({ onCopy(block.text) }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.chat_copy_code), style = MaterialTheme.typography.labelMedium) }
            }
            Box(Modifier.horizontalScroll(rememberScrollState()).padding(start = spacing.m, end = spacing.m, bottom = spacing.m)) {
                Text(block.text, style = Mono, softWrap = false)
            }
        }
    }
}

private fun styled(spans: List<Span>, link: androidx.compose.ui.graphics.Color, codeBackground: androidx.compose.ui.graphics.Color): AnnotatedString = buildAnnotatedString {
    spans.forEach { span ->
        when (span) {
            is Span.Text -> append(span.text)
            is Span.Bold -> withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(span.text) }
            is Span.Italic -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { append(span.text) }
            is Span.Code -> withStyle(SpanStyle(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace, background = codeBackground)) { append(span.text) }
            is Span.Link -> withStyle(SpanStyle(color = link, textDecoration = TextDecoration.Underline)) { append(span.label) }
        }
    }
}

@Composable
private fun OutgoingView(out: Outgoing, onRetry: (String) -> Unit, onDiscard: (String) -> Unit) {
    val spacing = LocalSpacing.current
    val state = when (out.state) {
        SendState.Waiting -> stringResource(R.string.msg_waiting)
        SendState.Sending -> stringResource(R.string.msg_sending)
        SendState.Sent -> stringResource(R.string.msg_sent)
        SendState.Failed -> stringResource(if (out.error == "expired") R.string.msg_failed_expired else R.string.msg_failed)
    }
    val tint by animateColorAsState(
        if (out.state == SendState.Failed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
        tween(200), label = "state",
    )
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Surface(
            Modifier.widthIn(max = 320.dp).semantics(mergeDescendants = true) { contentDescription = "${out.text}. $state" },
            shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surfaceContainerHigh,
        ) { Text(out.text, Modifier.padding(horizontal = spacing.m, vertical = spacing.s + 2.dp), style = MaterialTheme.typography.bodyLarge) }
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) {
            if (out.state == SendState.Failed) Icon(Icons.Filled.Warning, null, Modifier.size(14.dp), tint = tint)
            Text(" $state", style = MaterialTheme.typography.labelMedium, color = tint)
        }
        AnimatedVisibility(out.state == SendState.Failed) {
            Row {
                TextButton({ onRetry(out.cid) }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.msg_retry)) }
                TextButton({ onDiscard(out.cid) }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.msg_discard)) }
            }
        }
        if (out.state == SendState.Waiting) TextButton({ onDiscard(out.cid) }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.msg_discard)) }
    }
}
