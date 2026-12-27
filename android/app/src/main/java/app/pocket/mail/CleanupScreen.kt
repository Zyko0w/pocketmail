package app.pocket.mail

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Qui remplit la réception : tout archiver, tout supprimer, se désabonner. */
@Composable
fun CleanupScreen(s: State) = Column(Modifier.fillMaxSize().systemBarsPadding()) {
    var list by remember { mutableStateOf<List<Sender>?>(null) }
    var error by remember { mutableStateOf("") }
    var filter by remember { mutableStateOf("all") }
    var busy by remember { mutableStateOf(false) }
    var gone by remember { mutableStateOf(setOf<MsgRef>()) }
    var round by remember { mutableIntStateOf(0) }
    val context = androidx.compose.ui.platform.LocalContext.current

    LaunchedEffect(round) {
        error = ""
        try { list = s.api.ask("senders") { arg("sources", s.config.accounts.filter { it.enabled }.map { Source(it.id, "INBOX") }) } } catch (e: MailException) { error = e.message.orEmpty() }
    }
    fun work(f: suspend () -> Unit) { busy = true; s.run { try { f() } finally { busy = false } } }
    fun clear(x: Sender, role: String) {
        val out = role == "trash"
        s.ask = Ask(
            if (out) "Supprimer ${x.count} messages ?" else "Archiver ${x.count} messages ?",
            "Tous les messages de ${x.from.who} dans la réception.${if (out) " Ils restent récupérables dans la corbeille." else ""}", if (out) "Supprimer" else "Archiver", danger = out,
        ) {
            work {
                val moved: List<Moved> = s.api.ask<List<Moved>?>("move_to_role") { arg("messages", x.messages); arg("role", role) }.orEmpty()
                list = list?.minus(x)
                s.say(Notice("${x.count} messages ${if (out) "supprimés" else "archivés"}", action = "Annuler") { s.undo(moved); round++ }, 8000)
                s.refresh()
            }
        }
    }
    fun leave(x: Sender) = work {
        val r: Unsubscribed = s.api.ask("unsubscribe") { arg("message", x.sample) }
        if (r.url != null) browse(context, s, r.url) else { gone = gone + x.sample; s.say(Notice("Désabonnement demandé à ${x.from.who}")) }
    }

    TopBar("Ménage") { s.back() }
    val all = list
    when {
        error.isNotEmpty() -> Column(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp)) { Note(Icons.warning, error, bad = true); Btn("Réessayer", kind = Kind.Ghost) { round++ } }
        all == null -> Column(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp)) { Help("Analyse de la réception…"); LinearProgressIndicator(Modifier.fillMaxWidth(), color = c.accent, trackColor = c.high) }
        else -> LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 90.dp)) {
            item {
                Column(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp)) {
                    Help("D’après les 3 000 derniers messages de chaque compte. Rien n’est effacé définitivement.")
                    Segments(listOf("all" to "Tous", "list" to "Newsletters"), filter) { filter = it }
                }
            }
            val shown = if (filter == "list") all.filter { it.isList } else all
            if (shown.isEmpty()) item { Help("Rien à nettoyer.", Modifier.padding(16.dp)) }
            items(shown, key = { "${it.sample.account}/${it.from.email.lowercase()}" }) { x ->
                Column(Modifier.fillMaxWidth().padding(16.dp, 12.dp, 16.dp, 8.dp)) {
                    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                        Text("${x.count}", Modifier.widthIn(min = 44.dp), color = c.accentText, fontFamily = Mono, fontSize = 20.sp)
                        Column(Modifier.weight(1f)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                if (s.config.accounts.size > 1) Box(Modifier.padding(end = 7.dp).size(9.dp).clip(RoundedCornerShape(3.dp)).background(tint(s.account(x.sample.account)?.color)))
                                Text(x.from.who, fontWeight = FontWeight.SemiBold, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                            Help("${size(x.size)} · ${x.unread} non lus · ${shortDate(x.last)}")
                        }
                    }
                    Row(Modifier.fillMaxWidth().padding(top = 8.dp), Arrangement.spacedBy(8.dp)) {
                        Btn("Archiver", Modifier.weight(1f), Kind.Ghost, enabled = !busy) { clear(x, "archive") }
                        Btn("Supprimer", Modifier.weight(1f), Kind.Danger, enabled = !busy) { clear(x, "trash") }
                    }
                    if (x.isList) Btn(if (x.sample in gone) "Désabonné" else "Se désabonner", Modifier.fillMaxWidth().padding(top = 8.dp), Kind.Ghost, enabled = !busy && x.sample !in gone) { leave(x) }
                }
                HorizontalDivider(color = c.line)
            }
        }
    }
}

/** Rappels et envois programmés. */
@Composable
fun LaterScreen(s: State) = Column(Modifier.fillMaxSize().systemBarsPadding()) {
    TopBar("En attente") { s.back() }
    LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(16.dp, 16.dp, 16.dp, 90.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item { Help("Application fermée, Android réveille Pocket Mail toutes les 15 minutes environ : un départ ou un retour peut avoir ce retard.") }
        if (s.config.later.isEmpty()) item { Text("Rien en attente.", color = c.muted) }
        items(s.config.later.sortedBy { it.at }, key = { it.id }) { l ->
            Column(Modifier.fillMaxWidth().clip(radiusLarge).background(c.surface).padding(16.dp), Arrangement.spacedBy(10.dp)) {
                Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    Ic(if (l.kind == "send") Icons.paperPlane else Icons.clock, tint = c.accentText)
                    Column(Modifier.weight(1f)) {
                        Text(l.title.ifBlank { "(sans objet)" }, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Help("${if (l.kind == "send") "Départ" else "Retour"} ${soonDate(l.at)} · ${s.account(l.account)?.title.orEmpty()}")
                    }
                }
                Btn(if (l.kind == "send") "Annuler l’envoi" else "Remettre en réception", Modifier.fillMaxWidth(), Kind.Ghost) { s.cancelLater(l) }
            }
        }
    }
}
