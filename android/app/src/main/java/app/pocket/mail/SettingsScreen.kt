package app.pocket.mail

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.CreateDocument
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect

@Composable
fun SettingsScreen(s: State) = Column(Modifier.fillMaxSize().systemBarsPadding().imePadding()) {
    TopBar("Réglages") { s.back() }
    val v = s.config.settings
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), Arrangement.spacedBy(16.dp)) {
        Panel("Comptes") {
            for (a in s.config.accounts) { AccountRow(s, a); HorizontalDivider(color = c.line) }
            var ordering by remember { mutableStateOf(false) }
            FlowRow(Modifier.padding(16.dp, 12.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp)) {
                Btn("Ajouter un compte", icon = Icons.plus) { s.open(Screen.AddAccount()) }
                if (s.config.accounts.size > 1) Btn("Changer l’ordre", kind = Kind.Ghost, icon = Icons.arrowsDownUp) { ordering = true }
            }
            if (ordering) OrderSheet(s) { ordering = false }
        }
        Transfer(s)
        if (s.config.accounts.isEmpty()) return@Column
        Panel("Apparence") {
            Row(Modifier.fillMaxWidth().padding(16.dp, 10.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                Text("Thème", fontWeight = FontWeight.Medium)
                Segments(listOf("system" to "Auto", "light" to "Clair", "dark" to "Sombre"), v.theme) { t -> s.settings { it.copy(theme = t) } }
            }
            HorizontalDivider(color = c.line)
            Toggle("Regrouper les conversations", v.threads) { on -> s.settings { it.copy(threads = on) } }
            val screen = LocalContext.current
            HorizontalDivider(color = c.line)
            Column(Modifier.padding(16.dp, 12.dp), Arrangement.spacedBy(10.dp)) {
                Btn("Ajouter le widget à l’accueil", kind = Kind.Ghost, icon = Icons.tray) { if (!MailWidget.offer(screen)) s.say(Notice("Appuyez longuement sur l’écran d’accueil, puis « Widgets ».")) }
                Help("Vos derniers mails non lus, sur l’écran d’accueil.")
            }
        }
        Panel("Lecture et envoi") {
            Toggle("Notifications", v.notifications, "Dès l’arrivée du mail, même application fermée.") { on -> s.settings { it.copy(notifications = on) } }
            if (v.notifications) {
                val context = LocalContext.current
                Toggle("Économiser la batterie", v.saveBattery, "Les mails arrivent alors avec 15 minutes de retard environ.") { on ->
                    s.settings { it.copy(saveBattery = on) }
                    if (!on) Listen.askBattery(context)
                }
                if (!v.saveBattery) {
                    var hidden by remember { mutableStateOf(Listen.hidden(context)) }
                    LifecycleResumeEffect(Unit) { hidden = Listen.hidden(context); onPauseOrDispose { } }
                    if (!hidden) Column(Modifier.padding(16.dp, 4.dp, 16.dp, 14.dp), Arrangement.spacedBy(8.dp)) {
                        Btn("Masquer la notification permanente", kind = Kind.Ghost) { runCatching { context.startActivity(Listen.hiding(context)) } }
                        Help("Android l’affiche tant que Pocket Mail reste à l’écoute. Désactivez-la dans la page qui s’ouvre : vos mails continueront d’arriver.")
                    }
                }
            }
            HorizontalDivider(color = c.line)
            Toggle("Toujours charger les images distantes", v.remoteImages, "Déconseillé : l’expéditeur saurait quand vous ouvrez ses mails.") { on -> s.settings { it.copy(remoteImages = on) } }
            HorizontalDivider(color = c.line)
            Row(Modifier.fillMaxWidth().padding(16.dp, 10.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                Text("Annuler un envoi", fontWeight = FontWeight.Medium)
                Segments(listOf("0" to "Non", "5" to "5 s", "10" to "10 s", "30" to "30 s"), "${v.undoSendSecs}") { n -> s.settings { it.copy(undoSendSecs = n.toInt()) } }
            }
        }
        Panel("Derniers mails sur ce téléphone") {
            var used by remember { mutableStateOf(0L) }
            LaunchedEffect(v.keepDays) { used = runCatching { s.api.ask<Long?>("store_usage") }.getOrNull() ?: 0 }
            Row(Modifier.fillMaxWidth().padding(16.dp, 10.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                Text("Garder", fontWeight = FontWeight.Medium)
                Segments(listOf("0" to "Non", "3" to "3 j", "7" to "7 j", "30" to "30 j"), "${v.keepDays}") { n -> s.settings { it.copy(keepDays = n.toInt()) } }
            }
            Help("Pour les relire tout de suite, même sans réseau. Chiffrés, ${v.keepMb} Mo au plus, et effacés d’eux-mêmes passé ce délai. Utilisé : ${size(used)}.", Modifier.padding(16.dp, 0.dp, 16.dp, 10.dp))
            if (v.keepDays > 0) Box(Modifier.padding(16.dp, 0.dp, 16.dp, 14.dp)) { Btn("Effacer maintenant", kind = Kind.Ghost) { s.run { s.api.raw("clear_store"); used = 0; s.say(Notice("Mails effacés de ce téléphone")) } } }
        }
        Panel("Chiffrement") {
            Help("Messages lisibles seulement par vous et leur destinataire (OpenPGP et S/MIME).", Modifier.padding(16.dp, 12.dp, 16.dp, 0.dp))
            Box(Modifier.padding(16.dp, 12.dp)) { Btn("Gérer les clés", Modifier.fillMaxWidth(), Kind.Ghost, Icons.lock) { s.open(Screen.Keys) } }
        }
        if (s.config.rules.isNotEmpty()) Panel("Règles de tri") {
            for (r in s.config.rules) Toggle(r.name, r.enabled) { on -> s.rules(s.config.rules.map { if (it.id == r.id) it.copy(enabled = on) else it }) }
            Help("Les règles se créent sur PC et arrivent ici avec l’import.", Modifier.padding(16.dp, 4.dp, 16.dp, 14.dp))
        }
        Panel("Mises à jour") {
            Toggle("Chercher les nouvelles versions", v.checkUpdates, "À l’ouverture, sur GitHub. Rien ne s’installe sans votre accord.") { on -> s.settings { it.copy(checkUpdates = on) } }
            Box(Modifier.padding(16.dp, 0.dp, 16.dp, 14.dp)) { val context = LocalContext.current; Btn("Chercher maintenant", Modifier.fillMaxWidth(), Kind.Ghost) { s.offerUpdate(context, asked = true) } }
        }
        Help("Pocket Mail ${BuildConfig.VERSION_NAME}.${if (v.keepDays == 0) " Aucun mail n’est enregistré sur ce téléphone." else ""}")
    }
}

@Composable
private fun AccountRow(s: State, a: Account) {
    var open by remember { mutableStateOf(false) }
    var form by remember(a) { mutableStateOf(a) }
    Row(Modifier.fillMaxWidth().clickable { open = !open }.padding(16.dp, 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Box(Modifier.size(11.dp).clip(RoundedCornerShape(3.dp)).background(tint(a.color)))
        Column(Modifier.weight(1f)) { Text(a.title, fontWeight = FontWeight.Medium); Help(if (a.needsAuth) "À reconnecter" else s.offline[a.id]?.message ?: a.imap.host) }
        if (a.needsAuth || s.offline[a.id] != null) Btn("Reconnecter") { s.open(Screen.AddAccount(a)) } else Ic(Icons.caretDown, if (open) "Replier" else "Modifier", size = 14.dp, tint = c.dim)
    }
    if (open) Column(Modifier.background(c.bg).padding(16.dp), Arrangement.spacedBy(14.dp)) {
        Field(form.name, { form = form.copy(name = it) }, "Votre nom")
        Field(form.label, { form = form.copy(label = it) }, "Nom du compte", hint = a.email)
        SignatureFields(s, form) { form = it }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Btn("Enregistrer", enabled = form != a) { s.run { s.api.raw("update_account") { arg("account", form) }; s.say(Notice("Compte enregistré")); s.reload() } }
            Btn("Retirer", kind = Kind.Danger) {
                s.ask = Ask("Retirer ${a.email} ?", "Vos mails restent sur le serveur. Seul l’accès depuis ce téléphone est supprimé.", "Retirer", danger = true) {
                    s.run { s.api.raw("remove_account") { arg("id", a.id) }; s.reload(); s.api.raw("watch") { arg("on", true) } }
                }
            }
        }
    }
}

@Composable
private fun Transfer(s: State) {
    val context = LocalContext.current
    var password by remember { mutableStateOf("") }
    var again by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    fun work(f: suspend () -> Unit) { busy = true; s.run { try { f() } finally { busy = false } } }

    val load = rememberLauncherForActivityResult(OpenDocument()) { uri ->
        if (uri != null) work {
            val n: Int = s.api.ask("import", read(context, uri)) { arg("password", password) }
            password = ""
            s.say(Notice(if (n > 0) "$n comptes importés" else "Ces comptes sont déjà là"))
            s.reload()
            s.api.raw("watch") { arg("on", true) }
        }
    }
    val save = rememberLauncherForActivityResult(CreateDocument("application/octet-stream")) { uri ->
        if (uri != null) work { write(context, uri, s.api.raw("export") { arg("password", password) }); password = ""; again = ""; s.say(Notice("Export enregistré")) }
    }
    val some = s.config.accounts.isNotEmpty()
    var export by remember { mutableStateOf(false) }

    Panel("Changer d’appareil") {
        Column(Modifier.padding(16.dp), Arrangement.spacedBy(14.dp)) {
            if (some) Segments(listOf("in" to "Importer", "out" to "Exporter"), if (export) "out" else "in") { export = it == "out"; password = ""; again = "" }
            if (!export || !some) {
                Help("Sur votre PC : Réglages, Changer d’appareil, puis « Me l’envoyer par mail ». Enregistrez la pièce jointe sur ce téléphone et choisissez-la ici.")
                Field(password, { password = it }, "Mot de passe de l’export", secret = Secret, options = SecretKeys)
                Btn("Choisir le fichier", kind = if (some) Kind.Ghost else Kind.Primary, icon = Icons.folder, enabled = !busy && password.isNotEmpty()) { load.launch(arrayOf("*/*")) }
            } else {
                Help("Un fichier chiffré avec vos comptes et réglages, sans aucun mail. Sans son mot de passe, il est irrécupérable.")
                Field(password, { password = it }, "Mot de passe", hint = "10 caractères minimum", secret = Secret, options = SecretKeys)
                Field(again, { again = it }, "Confirmation", secret = Secret, options = SecretKeys)
                val ok = !busy && password.length >= 10 && password == again
                Btn("Me l’envoyer par mail", icon = Icons.paperPlane, enabled = ok) {
                    val a = s.config.accounts.first()
                    work { val w: String? = s.api.ask<String?>("mail_export") { arg("account", a.id); arg("password", password) }; password = ""; again = ""; s.say(Notice(w ?: "Export envoyé à ${a.email}", bad = w != null)) }
                }
                Btn("Enregistrer le fichier", kind = Kind.Ghost, icon = Icons.download, enabled = ok) { save.launch("mes-comptes.pocketmail") }
            }
        }
    }
}
