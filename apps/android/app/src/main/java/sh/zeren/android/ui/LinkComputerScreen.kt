@file:OptIn(ExperimentalMaterial3ExpressiveApi::class)

package sh.zeron.android.ui

import android.content.ClipboardManager
import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import sh.zeron.android.core.AppModel

/**
 * Link this phone to a computer: read the QR code the computer shows in
 * Settings → Phone (scanner, the camera app through the zeren://link link,
 * or a pasted code), then wait while the person at the computer checks the
 * six digits and allows the phone.
 */
@Composable
fun LinkComputerScreen(model: AppModel, flow: AppModel.LinkFlow) {
    val context = LocalContext.current
    BackHandler { model.closeLink() }
    Column(
        Modifier
            .fillMaxSize()
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 28.dp, vertical = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        when (flow) {
            AppModel.LinkFlow.Start -> Start(
                onScan = { scanCode(context, model) },
                onPaste = {
                    val text = clipboardText(context)
                    if (text != null && model.isLinkCode(text)) {
                        model.beginLink(text)
                    } else {
                        model.linkFailed("The clipboard doesn't hold a Zeren link code.")
                    }
                },
                onBack = { model.closeLink() },
            )
            is AppModel.LinkFlow.Connecting -> Busy(
                title = "Connecting to ${flow.computer ?: "your computer"}",
                detail = "Finding it on your network, or through the internet if it's elsewhere.",
                onCancel = { model.closeLink() },
            )
            is AppModel.LinkFlow.Waiting -> Waiting(flow, onCancel = { model.closeLink() })
            is AppModel.LinkFlow.Failed -> Failed(
                message = flow.message,
                onRetry = { model.restartLink() },
                onBack = { model.closeLink() },
            )
        }
    }
}

@Composable
private fun Start(onScan: () -> Unit, onPaste: () -> Unit, onBack: () -> Unit) {
    Text("Link to a computer", style = MaterialTheme.typography.displaySmall, textAlign = TextAlign.Center)
    Spacer(Modifier.height(14.dp))
    Text(
        "On your computer, open Zeren, go to Settings → Phone and choose Show code. " +
            "This phone then talks to that computer directly, with no account.",
        style = MaterialTheme.typography.bodyLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
    Spacer(Modifier.height(40.dp))
    Button(
        onClick = onScan,
        modifier = Modifier.fillMaxWidth().heightIn(min = ButtonDefaults.MediumContainerHeight),
        shapes = ButtonDefaults.shapes(),
        contentPadding = ButtonDefaults.contentPaddingFor(ButtonDefaults.MediumContainerHeight),
    ) {
        Text("Scan the code", style = ButtonDefaults.textStyleFor(ButtonDefaults.MediumContainerHeight))
    }
    Spacer(Modifier.height(12.dp))
    OutlinedButton(
        onClick = onPaste,
        modifier = Modifier.fillMaxWidth().heightIn(min = ButtonDefaults.MediumContainerHeight),
        shapes = ButtonDefaults.shapes(),
    ) {
        Text("Paste a copied code", style = ButtonDefaults.textStyleFor(ButtonDefaults.MediumContainerHeight))
    }
    Spacer(Modifier.height(20.dp))
    Text(
        "Your camera app works too: point it at the code and open the link.",
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
    Spacer(Modifier.height(12.dp))
    TextButton(onClick = onBack) { Text("Back") }
}

@Composable
private fun Busy(title: String, detail: String, onCancel: () -> Unit) {
    LoadingIndicator()
    Spacer(Modifier.height(24.dp))
    Text(title, style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
    Spacer(Modifier.height(10.dp))
    Text(
        detail,
        style = MaterialTheme.typography.bodyLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
    Spacer(Modifier.height(28.dp))
    TextButton(onClick = onCancel) { Text("Cancel") }
}

@Composable
private fun Waiting(flow: AppModel.LinkFlow.Waiting, onCancel: () -> Unit) {
    Text("Allow this phone on ${flow.computer}", style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
    Spacer(Modifier.height(12.dp))
    Text(
        "Your computer is asking whether to let this phone in. Check that it shows this code, then choose Allow there.",
        style = MaterialTheme.typography.bodyLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
    Spacer(Modifier.height(28.dp))
    Text(
        flow.code,
        style = MaterialTheme.typography.displayMedium.copy(fontFamily = FontFamily.Monospace, letterSpacing = 2.sp),
        color = MaterialTheme.colorScheme.primary,
    )
    Spacer(Modifier.height(28.dp))
    LoadingIndicator()
    Spacer(Modifier.height(20.dp))
    Text(
        "If the codes differ, don't allow it: someone else is trying to link.",
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
    Spacer(Modifier.height(12.dp))
    TextButton(onClick = onCancel) { Text("Cancel") }
}

@Composable
private fun Failed(message: String, onRetry: () -> Unit, onBack: () -> Unit) {
    Text("Couldn't link", style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
    Spacer(Modifier.height(12.dp))
    Text(
        message,
        style = MaterialTheme.typography.bodyLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
    Spacer(Modifier.height(32.dp))
    Button(
        onClick = onRetry,
        modifier = Modifier.fillMaxWidth().heightIn(min = ButtonDefaults.MediumContainerHeight),
        shapes = ButtonDefaults.shapes(),
    ) {
        Text("Try again", style = ButtonDefaults.textStyleFor(ButtonDefaults.MediumContainerHeight))
    }
    Spacer(Modifier.height(12.dp))
    TextButton(onClick = onBack) { Text("Back") }
}

/** Google's code scanner: no camera permission (it runs in Play services). */
private fun scanCode(context: Context, model: AppModel) {
    val options = GmsBarcodeScannerOptions.Builder()
        .setBarcodeFormats(Barcode.FORMAT_QR_CODE)
        .enableAutoZoom()
        .build()
    GmsBarcodeScanning.getClient(context, options)
        .startScan()
        .addOnSuccessListener { barcode ->
            val text = barcode.rawValue
            if (text != null && model.isLinkCode(text)) {
                model.beginLink(text)
            } else {
                model.linkFailed("That code isn't from Zeren. Scan the one in Settings → Phone on your computer.")
            }
        }
        .addOnFailureListener {
            model.linkFailed(
                "The scanner isn't available right now (it may still be downloading). " +
                    "Try again in a moment, or scan the code with your camera app.",
            )
        }
    // Cancelled: stay on the start page.
}

private fun clipboardText(context: Context): String? {
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return null
    val clip = clipboard.primaryClip ?: return null
    if (clip.itemCount == 0) return null
    return clip.getItemAt(0).coerceToText(context)?.toString()
}
