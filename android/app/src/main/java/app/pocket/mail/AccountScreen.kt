package app.pocket.mail

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp

val COLORS = listOf("#2f6af5", "#8b5cf6", "#2fb37c", "#e59a2f", "#e5608f", "#4fb8b8")
val Secret = PasswordVisualTransformation()
val SecretKeys = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Password)
private val EmailKeys = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Email)
private val NAMES = mapOf("password" to "Mot de passe", "google" to "Google", "microsoft" to "Microsoft")
private const val GUIDES = "https://github.com/Zyko0w/pocketmail/blob/main/docs/connexion-"

@Composable
fun TopBar(title: String, onBack: () -> Unit) = Row(Modifier.heightIn(min = 60.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
    Tap(Icons.back, "Retour", tint = c.text, onClick = onBack)
    Title(title)
}

@Composable
fun AccountScreen(s: State, old: Account?) {
    val context = LocalContext.current
    var email by remember { mutableStateOf(old?.email ?: "") }
    var name by remember { mutableStateOf(old?.name ?: s.config.accounts.firstOrNull()?.name ?: "") }
    var password by remember { mutableStateOf("") }
    var p by remember { mutableStateOf<Provider?>(null) }
    var imap by remember { mutableStateOf(old?.imap ?: Server()) }
    var smtp by remember { mutableStateOf(old?.smtp ?: Server(port = 465)) }
    var user by remember { mutableStateOf(old?.username ?: "") }
    var how by remember { mutableStateOf(old?.auth ?: "password") }
    var manual by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    var clientId by remember { mutableStateOf("") }
    var clientSecret by remember { mutableStateOf("") }
    val settings = s.config.settings
    // Une application Google « Personnel » ne sert qu'au compte qui l'a créée : un second Gmail a la sienne.
    var own by remember { mutableStateOf(false) }
    val first = how != "password" && how !in p?.ready.orEmpty() && old?.clientId.isNullOrEmpty()
    val needsClient = first || (own && how == "google")

    // Portée de l'application : la connexion se poursuit pendant le passage dans le navigateur.
    fun attempt(f: suspend () -> Unit) {
        busy = true; error = ""
        s.run { try { f() } catch (e: MailException) { error = e.message ?: "" } finally { busy = false } }
    }
    fun open(url: String) = s.run { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
    fun find() = attempt {
        val found: Provider = s.api.ask("discover") { arg("email", email.trim()) }
        if (old == null) { imap = found.imap; smtp = found.smtp; user = found.username; how = found.auth.firstOrNull() ?: "password"; manual = !found.certain }
        p = found
    }
    fun connect() = attempt {
        if (needsClient) {
            if (how == "google") s.api.raw("set_google_secret") { arg("client", if (own) clientId.trim() else ""); arg("secret", clientSecret.trim()) }
            if (!own) {
                val next = settings.run { if (how == "google") copy(googleClientId = clientId.trim()) else copy(microsoftClientId = clientId.trim()) }
                s.api.raw("set_settings") { arg("settings", next) }
                s.config = s.config.copy(settings = next)
            }
        }
        val a = (old ?: Account(color = COLORS[s.config.accounts.size % COLORS.size])).copy(email = email.trim(), name = name.trim(), username = user.trim(), auth = how, imap = imap, smtp = smtp, needsAuth = false).let { if (own && how == "google") it.copy(clientId = clientId.trim()) else it }
        if (how == "password") s.api.raw("add_password_account") { arg("account", a); arg("password", password) } else {
            Hold.during(context.applicationContext, "Connexion en cours…") { s.api.raw("add_oauth_account") { arg("account", a) } }
        }
        s.offline.clear()
        s.stack.removeAll { it is Screen.AddAccount }
        s.say(Notice(if (old == null) "Compte ajouté" else "Compte reconnecté"))
        s.reload()
        s.api.raw("watch") { arg("on", true) }
    }
    LaunchedEffect(Unit) { if (old != null) find() }

    Column(Modifier.fillMaxSize().systemBarsPadding().imePadding()) {
        TopBar(if (old == null) "Ajouter un compte" else "Reconnecter") { s.back() }
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth(), color = c.accent, trackColor = c.high)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(20.dp), Arrangement.spacedBy(18.dp)) {
            Field(email, { email = it; p = null }, "Adresse mail", hint = "prenom@exemple.fr", options = EmailKeys, readOnly = old != null)
            val found = p
            if (found != null) {
                Field(name, { name = it }, "Votre nom", hint = "Affiché à vos correspondants")
                if (found.auth.size > 1) Segments(found.auth.map { it to NAMES.getValue(it) }, how) { how = it }
                if (how == "password") {
                    Field(password, { password = it }, "Mot de passe", secret = Secret, options = SecretKeys)
                    if (found.hint.isNotEmpty()) Column { Help(found.hint); found.helpUrl?.let { TextButton({ open(it) }) { Text("Ouvrir la page", color = c.accentText) } } }
                } else if (needsClient) {
                    Column {
                        Help(if (own) "Autre compte Gmail : créez son identifiant dans le mode Personnel de Google, connecté avec ${email.trim()}." else "Première fois : un identifiant d’application gratuit est nécessaire, à créer une seule fois. S’il est déjà réglé sur votre PC, importez plutôt vos comptes.")
                        TextButton({ open("$GUIDES$how.md") }) { Text("Voir le guide", color = c.accentText) }
                    }
                    Field(clientId, { clientId = it }, "Identifiant client", options = SecretKeys)
                    if (how == "google") Field(clientSecret, { clientSecret = it }, "Code secret client", secret = Secret, options = SecretKeys)
                } else Help("Votre navigateur va s’ouvrir. Choisissez votre compte, acceptez, puis revenez ici : il sera ajouté.")
                if (how == "google" && !first) Toggle("Autre identifiant Google", own, "Nécessaire pour un deuxième Gmail en mode Personnel.") { own = it }
                Text(if (manual) "Masquer les serveurs" else "Serveurs · ${found.name}", Modifier.clickable { manual = !manual }.padding(vertical = 6.dp), color = c.muted)
                if (manual) {
                    ServerFields("Réception (IMAP)", imap) { imap = it }
                    ServerFields("Envoi (SMTP)", smtp) { smtp = it }
                    Field(user, { user = it }, "Identifiant", options = EmailKeys)
                }
            }
            if (error.isNotEmpty()) Note(Icons.warning, error, bad = true)
            val ready = !busy && validEmail(email.trim()) && (found == null || (how == "password" && password.isNotEmpty()) || (how != "password" && (!needsClient || clientId.isNotBlank())))
            Btn(if (found == null) "Continuer" else if (busy && how != "password") "En attente du navigateur…" else if (how == "password") "Se connecter" else "Se connecter avec ${NAMES[how]}", Modifier.fillMaxWidth(), enabled = ready) { if (found == null) find() else connect() }
            Help("Mots de passe chiffrés par la puce de sécurité du téléphone.")
        }
    }
}

@Composable
private fun ServerFields(title: String, v: Server, onChange: (Server) -> Unit) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Field(v.host, { onChange(v.copy(host = it.trim())) }, title, Modifier.weight(1f), options = EmailKeys)
        Field(if (v.port == 0) "" else "${v.port}", { onChange(v.copy(port = it.filter(Char::isDigit).take(5).toIntOrNull()?.coerceAtMost(65535) ?: 0)) }, "Port", Modifier.width(96.dp), options = KeyboardOptions(keyboardType = KeyboardType.Number))
    }
    Segments(listOf("tls" to "TLS", "starttls" to "STARTTLS"), v.security) { onChange(v.copy(security = it)) }
}
