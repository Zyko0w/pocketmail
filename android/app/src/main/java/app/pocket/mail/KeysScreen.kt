package app.pocket.mail

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.CreateDocument
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private val KINDS = mapOf("pgp" to "OpenPGP", "smime" to "S/MIME")

/** Empreinte lisible à voix haute : groupes de quatre. */
fun spell(fingerprint: String) = fingerprint.chunked(4).joinToString(" ")

private fun detail(k: Key): String {
    val end = k.expires?.let { val d = Instant.ofEpochSecond(it).atZone(ZoneId.systemDefault()).format(DateTimeFormatter.ofPattern("dd/MM/yyyy")); if (it * 1000 < System.currentTimeMillis()) "expirée le $d" else "jusqu’au $d" }
    return listOfNotNull(KINDS[k.scheme], k.issuer.ifBlank { null }, end, if (k.verified) "contrôlée" else null).joinToString(" · ")
}

/** Clés de chiffrement : les siennes, et celles des correspondants. */
@Composable
fun KeysScreen(s: State) = Column(Modifier.fillMaxSize().systemBarsPadding().imePadding()) {
    val context = LocalContext.current
    var own by remember { mutableStateOf(emptyList<Key>()) }
    var contacts by remember { mutableStateOf(emptyList<Key>()) }
    var round by remember { mutableIntStateOf(0) }
    var opened by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var target by remember { mutableStateOf<Pair<Key, Boolean>?>(null) }
    LaunchedEffect(round) { s.run { own = s.api.ask("own_keys"); contacts = s.api.ask("contact_keys") } }
    fun act(f: suspend () -> Unit) = s.run { f(); round++ }

    val bring = rememberLauncherForActivityResult(OpenDocument()) { uri ->
        if (uri != null) act {
            val email = opened.removePrefix("+")
            s.api.raw("import_own_key", read(context, uri)) { arg("email", email); arg("password", password) }
            opened = ""; password = ""
            s.say(Notice("Clé importée"))
        }
    }
    val add = rememberLauncherForActivityResult(OpenDocument()) { uri ->
        if (uri != null) act { val l: List<String> = s.api.ask("import_contact_key", read(context, uri)); s.say(Notice("Clé ajoutée pour ${l.joinToString()}")) }
    }
    val save = rememberLauncherForActivityResult(CreateDocument("application/octet-stream")) { uri ->
        val (k, secret) = target ?: return@rememberLauncherForActivityResult
        target = null
        if (uri != null) act {
            write(context, uri, s.api.raw("export_own_key") { arg("email", k.email); arg("scheme", k.scheme); if (secret) arg("password", password) })
            if (secret) { opened = ""; password = "" }
            s.say(Notice(if (secret) "Sauvegarde enregistrée. Gardez-la avec son mot de passe." else "Clé publique enregistrée"))
        }
    }

    TopBar("Chiffrement") { s.back() }
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), Arrangement.spacedBy(16.dp)) {
        Help("Un message chiffré n’est lisible que par vous et son destinataire. Les clés s’échangent toutes seules : il suffit que votre correspondant vous écrive une fois avec un logiciel compatible (Pocket Mail, Thunderbird…).")
        for (email in s.config.accounts.flatMap { listOf(it.email) + it.aliases }.map { it.lowercase() }.distinct()) Panel(email) {
            val mine = own.filter { it.email == email }
            for (k in mine) Column(Modifier.padding(16.dp, 12.dp), Arrangement.spacedBy(10.dp)) {
                Column { Text(detail(k), fontWeight = FontWeight.Medium); Text(spell(k.fingerprint.take(40)), color = c.muted, fontFamily = Mono, fontSize = 12.sp) }
                Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
                    Btn("Partager", Modifier.weight(1f), Kind.Ghost) { target = k to false; save.launch("$email-publique.${if (k.scheme == "pgp") "asc" else "cer"}") }
                    if (k.scheme == "pgp") Btn("Sauvegarder", Modifier.weight(1f), Kind.Ghost) { opened = if (opened == email) "" else email; password = "" }
                }
                if (opened == email && k.scheme == "pgp") {
                    Field(password, { password = it }, "Mot de passe de la sauvegarde", hint = "10 caractères minimum", secret = Secret, options = SecretKeys)
                    Btn("Enregistrer la sauvegarde", Modifier.fillMaxWidth(), enabled = password.length >= 10) { target = k to true; save.launch("$email-PRIVEE.asc") }
                }
                Btn("Retirer cette clé", Modifier.fillMaxWidth(), Kind.Danger) {
                    s.ask = Ask("Retirer cette clé ?", "Sans elle, les messages chiffrés pour $email deviendront illisibles, pour toujours si vous n’en avez pas de sauvegarde.", "Retirer", danger = true) {
                        act { s.api.raw("remove_own_key") { arg("email", email); arg("scheme", k.scheme) } }
                    }
                }
                HorizontalDivider(color = c.line)
            }
            Column(Modifier.padding(16.dp, 12.dp), Arrangement.spacedBy(10.dp)) {
                if (mine.none { it.scheme == "pgp" }) Btn("Créer une clé", Modifier.fillMaxWidth(), icon = Icons.lock) { act { s.api.raw("create_key") { arg("email", email) }; s.say(Notice("Clé créée. Pensez à la sauvegarder.")) } }
                if (mine.size < 2) Btn("Importer une clé…", Modifier.fillMaxWidth(), Kind.Ghost) { opened = if (opened == "+$email") "" else "+$email"; password = "" }
                if (opened == "+$email") {
                    Help("Clé privée OpenPGP (.asc), ou certificat S/MIME (.p12, .pfx).")
                    Field(password, { password = it }, "Mot de passe du fichier", hint = "Vide s’il n’y en a pas", secret = Secret, options = SecretKeys)
                    Btn("Choisir le fichier", Modifier.fillMaxWidth()) { bring.launch(arrayOf("*/*")) }
                }
            }
        }
        Panel("Mes correspondants") {
            if (contacts.isEmpty()) Help("Aucune clé pour l’instant. Elles arrivent avec les messages reçus.", Modifier.padding(16.dp))
            for (k in contacts) Column(Modifier.padding(16.dp, 12.dp), Arrangement.spacedBy(10.dp)) {
                Column { Text(k.email, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis); Help(detail(k)) }
                Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
                    Btn(if (k.verified) "Ne plus croire" else "Contrôler", Modifier.weight(1f), Kind.Ghost) {
                        fun set() = act { s.api.raw("verify_contact_key") { arg("email", k.email); arg("scheme", k.scheme); arg("on", !k.verified) } }
                        if (k.verified) set() else s.ask = Ask("Clé de ${k.email}", "Lisez cette empreinte à votre correspondant, par téléphone : ${spell(k.fingerprint)}. Est-ce bien la sienne ?", "Oui, la même") { set() }
                    }
                    Btn("Retirer", Modifier.weight(1f), Kind.Danger) { act { s.api.raw("remove_contact_key") { arg("email", k.email); arg("scheme", k.scheme) } } }
                }
                HorizontalDivider(color = c.line)
            }
            Column(Modifier.padding(16.dp, 12.dp)) { Btn("Ajouter depuis un fichier", Modifier.fillMaxWidth(), Kind.Ghost, Icons.plus) { add.launch(arrayOf("*/*")) } }
        }
    }
}
