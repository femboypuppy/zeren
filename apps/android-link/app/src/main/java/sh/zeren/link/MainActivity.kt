package sh.zeren.link

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import sh.zeren.link.ui.ZerenLinkRoot

class MainActivity : ComponentActivity() {
    private val model get() = (application as ZerenLinkApp).model

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // The connection exists only while the app is on screen.
        lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) = model.onShown()
            override fun onStop(owner: LifecycleOwner) = model.onHidden()
        })
        handle(intent)
        val version = packageManager.getPackageInfo(packageName, 0).versionName ?: ""
        setContent { ZerenLinkRoot(model, version) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    /** A `zeren-link://` link opened from elsewhere (a message, a scanner app) starts pairing straight away. */
    private fun handle(intent: Intent?) {
        val link = intent?.data?.takeIf { it.scheme == "zeren-link" }?.toString() ?: return
        model.go(Route.Link)
        model.startPairing(link)
    }
}
