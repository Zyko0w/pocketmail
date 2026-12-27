package app.pocket.mail

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.MailTo
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val app get() = application as App
    private var left = 0L
    private var clock: Job? = null

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        enableEdgeToEdge()
        if (!app.state.ready) app.state.reload()
        if (saved == null) {
            mailto(intent)
            app.scope.launchWhenReady(app.state) { app.state.offerUpdate(app) }
        }
        setContent {
            val s = app.state
            val theme = s.config.settings.theme
            LaunchedEffect(theme) {
                val bars = if (theme == "dark") SystemBarStyle.dark(0) else if (theme == "light") SystemBarStyle.light(0, 0x40000000) else SystemBarStyle.auto(0, 0x40000000)
                enableEdgeToEdge(bars, bars)
            }
            LaunchedEffect(s.config.accounts.isNotEmpty()) {
                if (s.config.accounts.isEmpty() || !s.config.settings.notifications) return@LaunchedEffect
                if (Build.VERSION.SDK_INT >= 33) requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 0) else battery()
            }
            // Compte ajouté ou réglage changé : la surveillance suit aussitôt.
            LaunchedEffect(s.ready, s.config.accounts.any { it.enabled }, s.config.settings.notifications, s.config.settings.saveBattery) {
                if (s.ready) Listen.follow(app, s.config)
            }
            PocketTheme(theme) { Root(s) }
        }
    }

    override fun onRequestPermissionsResult(code: Int, names: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(code, names, results)
        if (results.firstOrNull() == PackageManager.PERMISSION_GRANTED) battery()
    }

    private fun battery() { if (!app.state.config.settings.saveBattery) Listen.askBatteryOnce(this) }

    override fun onNewIntent(intent: Intent) { super.onNewIntent(intent); mailto(intent) }

    private fun mailto(i: Intent?) {
        i?.let { App.redeem(this, it) }?.let { row ->
            app.scope.launchWhenReady(app.state) { while (app.state.stack.size > 1) app.state.back(); app.state.open(Screen.Read(row)) }
            return
        }
        val uri = i?.dataString?.takeIf { it.startsWith("mailto:", true) } ?: return
        val m = runCatching { MailTo.parse(uri) }.getOrNull() ?: return
        app.scope.launchWhenReady(app.state) { app.state.write(people(m.to.orEmpty()), m.subject.orEmpty()) }
    }

    override fun onStart() {
        super.onStart()
        app.visible = true
        val away = SystemClock.elapsedRealtime() - left
        app.state.run {
            // Après une absence, les connexions sont sans doute mortes : autant en ouvrir de neuves.
            if (left > 0 && away > 60_000) app.api.raw("reset")
            app.api.raw("watch") { arg("on", true) }
            app.scope.launchWhenReady(app.state) { Listen.follow(app, app.state.config) }
            if (app.state.ready) app.state.refresh()
        }
        clock = app.scope.launch {
            while (true) { runCatching { app.state.due() }; delay(30_000) }
        }
    }

    /** Hors écran, plus aucune connexion ouverte, sauf notifications immédiates : la relève périodique prend le relais. */
    override fun onStop() {
        super.onStop()
        app.visible = false
        clock?.cancel()
        left = SystemClock.elapsedRealtime()
        app.state.flush()
        app.state.sending?.takeIf { it.isActive }?.let { job -> app.scope.launch { Hold.during(app, "Envoi du message…") { job.join() } } }
        if (!app.listening) app.state.run { app.api.raw("watch") { arg("on", false) } }
        MailWidget.refresh(app)
    }
}

@Composable
fun Root(s: State) = Box(Modifier.fillMaxSize().background(c.bg)) {
    BackHandler(s.stack.size > 1 && s.stack.last() !is Screen.Write) { s.back() }
    when (val top = s.stack.last()) {
        Screen.List -> if (!s.ready) Unit else if (s.config.accounts.isEmpty()) Welcome(s) else ListScreen(s)
        is Screen.Read -> ReadScreen(s, top.row)
        // Un autre message par-dessus (lien « mailto: ») repart d'un écran neuf.
        is Screen.Write -> key(top) { WriteScreen(s, top) }
        is Screen.AddAccount -> AccountScreen(s, top.existing)
        Screen.Settings -> SettingsScreen(s)
        Screen.Cleanup -> CleanupScreen(s)
        Screen.Later -> LaterScreen(s)
        Screen.Keys -> KeysScreen(s)
    }
    AnimatedVisibility(s.notice != null, Modifier.align(Alignment.BottomCenter).navigationBarsPadding().imePadding().padding(12.dp, 12.dp, 12.dp, if (s.stack.last().let { it is Screen.List || it is Screen.Read || it is Screen.Write }) 76.dp else 12.dp)) {
        val n = s.notice ?: return@AnimatedVisibility
        Row(
            Modifier.fillMaxWidth().clip(radius).background(c.high).border(1.dp, if (n.bad) c.bad else c.strong, radius).padding(start = 14.dp, end = 6.dp).semantics { liveRegion = LiveRegionMode.Polite },
            Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
        ) {
            Ic(if (n.bad) Icons.warning else Icons.check, tint = if (n.bad) c.bad else c.ok, size = 18.dp)
            Text(n.text, Modifier.weight(1f).padding(vertical = 13.dp), fontSize = 14.sp)
            if (n.action != null) TextButton({ s.notice = null; n.run() }) { Text(n.action, color = c.accentText, fontWeight = FontWeight.SemiBold) }
        }
    }
    s.ask?.let { a ->
        var typed by remember(a) { mutableStateOf(a.input.orEmpty()) }
        AlertDialog(
            onDismissRequest = { s.ask = null }, shape = radiusLarge, containerColor = c.raised,
            title = { Text(a.title, fontSize = 18.sp, fontWeight = FontWeight.SemiBold) }, text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    if (a.text.isNotEmpty()) Text(a.text)
                    if (a.input != null) Field(typed, { typed = it.take(100) }, "Nom")
                }
            },
            confirmButton = { TextButton({ s.ask = null; a.run(typed.trim()) }, enabled = a.input == null || typed.isNotBlank()) { Text(a.ok, color = if (a.danger) c.bad else c.accentText) } },
            dismissButton = { TextButton({ s.ask = null }) { Text("Annuler", color = c.text) } },
        )
    }
}
