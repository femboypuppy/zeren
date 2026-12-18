package sh.zeren.link.ui

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.NotFoundException
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import kotlinx.coroutines.launch
import sh.zeren.link.PairingUi
import sh.zeren.link.R
import sh.zeren.link.net.Problem
import sh.zeren.link.protocol.PairingProblem
import java.util.concurrent.Executors

/** Three short pages: what this is, how it connects (honestly), and what stays private. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun WelcomeScreen(onFinish: () -> Unit) {
    val spacing = LocalSpacing.current
    val pages = listOf(
        Triple(R.string.welcome_title, R.string.welcome_body, null),
        Triple(R.string.welcome_direct_title, R.string.welcome_direct_body, R.string.welcome_direct_limits),
        Triple(R.string.welcome_private_title, R.string.welcome_private_body, null),
    )
    val pager = rememberPagerState(pageCount = { pages.size })
    val scope = rememberCoroutineScope()
    val last = pager.currentPage == pages.size - 1
    Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing).padding(spacing.l)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            TextButton(onFinish, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.welcome_skip)) }
        }
        HorizontalPager(pager, Modifier.weight(1f)) { index ->
            val (title, body, extra) = pages[index]
            Column(
                Modifier.fillMaxSize().verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.Start,
            ) {
                ZerenMark(56.dp, MaterialTheme.colorScheme.primary, stringResource(R.string.mark_description))
                Spacer(Modifier.height(spacing.l))
                Text(stringResource(title), style = MaterialTheme.typography.headlineLarge, modifier = Modifier.semantics { heading() })
                Spacer(Modifier.height(spacing.m))
                Text(stringResource(body), style = MaterialTheme.typography.bodyLarge)
                extra?.let {
                    Spacer(Modifier.height(spacing.m))
                    Text(stringResource(it), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
        Row(
            Modifier.fillMaxWidth().padding(vertical = spacing.m),
            horizontalArrangement = Arrangement.Center,
        ) {
            repeat(pages.size) { i ->
                Box(
                    Modifier.padding(4.dp).size(if (i == pager.currentPage) 10.dp else 8.dp)
                        .background(if (i == pager.currentPage) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant, CircleShape),
                )
            }
        }
        Button(
            { if (last) onFinish() else scope.launch { pager.animateScrollToPage(pager.currentPage + 1) } },
            Modifier.fillMaxWidth().heightIn(min = 56.dp),
        ) { Text(stringResource(if (last) R.string.welcome_start else R.string.welcome_next)) }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LinkScreen(
    ui: PairingUi,
    onCode: (String) -> Unit,
    onConfirm: (Boolean) -> Unit,
    onReset: () -> Unit,
    onDone: () -> Unit,
    onBack: () -> Unit,
) {
    val spacing = LocalSpacing.current
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.link_title)) },
                navigationIcon = {
                    IconButton(onBack, Modifier.size(MinTouch)) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.chat_back)) }
                },
            )
        },
    ) { padding ->
        AnimatedContent(
            targetState = ui,
            contentKey = { it::class },
            transitionSpec = { (fadeIn() + slideInHorizontally { it / 8 }) togetherWith (fadeOut() + slideOutHorizontally { -it / 8 }) },
            modifier = Modifier.padding(padding).fillMaxSize(),
            label = "link",
        ) { state ->
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(spacing.l), verticalArrangement = Arrangement.spacedBy(spacing.m)) {
                when (state) {
                    PairingUi.Idle -> Start(onCode)
                    PairingUi.Connecting -> Loading(stringResource(R.string.link_connecting))
                    is PairingUi.Verify -> Verify(state.code, state.desktop, onConfirm)
                    PairingUi.Finishing -> Loading(stringResource(R.string.link_finishing))
                    is PairingUi.Done -> {
                        Notice(stringResource(R.string.link_done_title, state.desktop), stringResource(R.string.link_done_body), tone = Tone.Good, action = stringResource(R.string.link_done_button) to onDone)
                    }
                    is PairingUi.Failed -> {
                        Notice(
                            stringResource(R.string.link_title), failure(state), tone = Tone.Warning,
                            icon = Icons.Filled.Warning,
                            action = stringResource(R.string.link_try_again) to onReset,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun failure(state: PairingUi.Failed): String = stringResource(
    when {
        state.link == PairingProblem.NotAZerenCode -> R.string.link_error_not_zeren
        state.link == PairingProblem.Incompatible -> R.string.link_error_incompatible
        state.link == PairingProblem.Expired -> R.string.link_error_expired
        state.link == PairingProblem.Malformed -> R.string.link_error_malformed
        state.problem == Problem.Unreachable -> R.string.link_error_unreachable
        state.problem == Problem.TimedOut -> R.string.link_error_timeout
        state.problem == Problem.Refused -> R.string.link_error_refused
        state.problem == Problem.Declined -> R.string.link_error_declined
        else -> R.string.link_error_other
    },
)

@Composable
private fun Start(onCode: (String) -> Unit) {
    val spacing = LocalSpacing.current
    val context = LocalContext.current
    var scanning by rememberSaveable { mutableStateOf(false) }
    var denied by rememberSaveable { mutableStateOf(false) }
    var pasted by rememberSaveable { mutableStateOf("") }
    // The camera permission is asked for here, only after the person taps "Scan the code".
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        scanning = granted
        denied = !granted
    }
    Text(stringResource(R.string.link_step_open), style = MaterialTheme.typography.bodyLarge)
    if (scanning) {
        Text(stringResource(R.string.link_scanning), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        QrScanner(
            onCode = { scanning = false; onCode(it) },
            Modifier.fillMaxWidth().height(320.dp).clip(MaterialTheme.shapes.large),
        )
        TextButton({ scanning = false }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.cancel)) }
    } else {
        Button(
            {
                if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) scanning = true
                else ask.launch(Manifest.permission.CAMERA)
            },
            Modifier.fillMaxWidth().heightIn(min = 56.dp),
        ) { Text(stringResource(R.string.link_scan)) }
    }
    if (denied) Notice(stringResource(R.string.link_scan), stringResource(R.string.link_camera_denied), tone = Tone.Warning)
    Text(stringResource(R.string.link_or_paste), style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = spacing.m))
    OutlinedTextField(
        pasted, { pasted = it },
        Modifier.fillMaxWidth(),
        label = { Text(stringResource(R.string.link_paste_label)) },
        placeholder = { Text(stringResource(R.string.link_paste_hint)) },
        minLines = 2, maxLines = 4,
    )
    SecondaryButton(stringResource(R.string.link_paste_button), { onCode(pasted) }, Modifier.fillMaxWidth())
}

@Composable
private fun Verify(code: String, desktop: String, onConfirm: (Boolean) -> Unit) {
    val spacing = LocalSpacing.current
    Text(stringResource(R.string.link_verify_title), style = MaterialTheme.typography.headlineMedium, modifier = Modifier.semantics { heading() })
    Text(desktop, style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    // Read out digit by digit, so a screen reader says "1 2 3 4 5 6" instead of "one hundred twenty three".
    Box(
        Modifier.fillMaxWidth().clip(MaterialTheme.shapes.extraLarge).background(MaterialTheme.colorScheme.surfaceContainer).padding(vertical = spacing.xl)
            .semantics { contentDescription = code.filter { it.isDigit() }.toCharArray().joinToString(" ") },
        contentAlignment = Alignment.Center,
    ) {
        Text(code, fontSize = 44.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 4.sp, textAlign = TextAlign.Center)
    }
    Text(stringResource(R.string.link_verify_body), style = MaterialTheme.typography.bodyLarge)
    Button({ onConfirm(true) }, Modifier.fillMaxWidth().heightIn(min = 56.dp)) { Text(stringResource(R.string.link_verify_yes)) }
    SecondaryButton(stringResource(R.string.link_verify_no), { onConfirm(false) }, Modifier.fillMaxWidth())
}

@Composable
fun QrScanner(onCode: (String) -> Unit, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val executor = remember { Executors.newSingleThreadExecutor() }
    var done by remember { mutableStateOf(false) }
    val reader = remember {
        MultiFormatReader().apply {
            setHints(mapOf(DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE), DecodeHintType.TRY_HARDER to true))
        }
    }
    DisposableEffect(Unit) { onDispose { executor.shutdown() } }
    AndroidView(
        modifier = modifier,
        factory = { ctx ->
            PreviewView(ctx).also { view ->
                val future = ProcessCameraProvider.getInstance(ctx)
                future.addListener({
                    val provider = future.get()
                    val preview = Preview.Builder().build().also { it.surfaceProvider = view.surfaceProvider }
                    val analysis = ImageAnalysis.Builder().setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST).build()
                    analysis.setAnalyzer(executor) { image: ImageProxy ->
                        try {
                            val plane = image.planes[0]
                            val bytes = ByteArray(plane.buffer.remaining()).also { plane.buffer.get(it) }
                            val source = PlanarYUVLuminanceSource(bytes, plane.rowStride, image.height, 0, 0, image.width, image.height, false)
                            val text = reader.decodeWithState(BinaryBitmap(HybridBinarizer(source))).text
                            if (!done) {
                                done = true
                                ContextCompat.getMainExecutor(ctx).execute { onCode(text) }
                            }
                        } catch (e: NotFoundException) {
                            // No code in this frame.
                        } finally {
                            reader.reset()
                            image.close()
                        }
                    }
                    provider.unbindAll()
                    provider.bindToLifecycle(owner, CameraSelector.DEFAULT_BACK_CAMERA, preview, analysis)
                }, ContextCompat.getMainExecutor(ctx))
            }
        },
        onRelease = { runCatching { ProcessCameraProvider.getInstance(context).get().unbindAll() } },
    )
}
