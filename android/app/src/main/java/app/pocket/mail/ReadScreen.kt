package app.pocket.mail

import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.net.MailTo
import android.net.Uri
import android.webkit.CookieManager
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.CreateDocument
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import java.io.ByteArrayInputStream
import kotlinx.coroutines.delay

/** Ouvre une page web dans le navigateur, sans ses paramètres de pistage. */
fun browse(context: Context, s: State, url: String) {
    if (Uri.parse(url).scheme?.lowercase() !in setOf("http", "https")) return
    s.run {
        val clean = if (s.config.settings.cleanLinks) s.api.ask<String?>("clean_url") { arg("url", url) } ?: url else url
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(clean)).addCategory(Intent.CATEGORY_BROWSABLE))
    }
}

/** Ce que vaut la signature, et s'il faut s'en méfier. */
private val SEALS = mapOf(
    "verified" to ("Signature vérifiée. Vous avez contrôlé la clé de cet expéditeur." to false),
    "known" to ("Signature valable, avec la même clé que d’habitude." to false),
    "new" to ("Signature valable. C’est la première fois que cette clé est vue pour cette adresse." to false),
    "changed" to ("Cet expéditeur utilise une nouvelle clé. Demandez-lui de vive voix si c’est normal : un imposteur ferait pareil." to true),
    "expired" to ("Signature faite avec une clé expirée ou révoquée." to true),
    "mismatch" to ("Signé par quelqu’un d’autre que l’expéditeur affiché." to true),
    "unknown" to ("Signé, mais vous n’avez pas la clé pour vérifier." to false),
    "invalid" to ("Signature fausse : ce message a été modifié en route, ou son expéditeur est faux." to true),
)
private val KEY_FILE = Regex(".*\\.(asc|gpg|pgp|cer|crt)", RegexOption.IGNORE_CASE)

@Composable
fun ReadScreen(s: State, row: Row) {
    val context = LocalContext.current
    var m by remember(row.ref) { mutableStateOf<Message?>(null) }
    var error by remember(row.ref) { mutableStateOf("") }
    var images by remember(row.ref) { mutableStateOf(false) }
    var details by remember(row.ref) { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    var moving by remember { mutableStateOf(false) }
    var later by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf<Attachment?>(null) }
    val account = s.account(row.account)
    val sealed = m?.security?.takeIf { it.encrypted }
    // Message chiffré : jamais d'image distante sans accord, et aucune avec S/MIME.
    val allowed = if (sealed != null) images && sealed.scheme == "pgp" else images || s.config.settings.remoteImages || s.config.settings.trustedSenders.any { it.equals(row.from.email, true) }

    var talk by remember(row.ref) { mutableStateOf(emptyList<Row>()) }
    var round by remember { mutableIntStateOf(0) }
    LaunchedEffect(row.ref) {
        // Seulement si le message a l'air d'appartenir à un échange : la recherche coûte au serveur.
        if (!row.draft && (row.references.isNotEmpty() || row.answered)) talk = runCatching { s.api.ask<List<Row>?>("conversation") { arg("message", row.ref) } }.getOrNull().orEmpty()
    }
    LaunchedEffect(row.ref, images, round) {
        try {
            m = s.api.ask("message") { arg("message", row.ref); arg("images", images) }
            if (!row.seen) { delay(s.config.settings.markReadSecs * 1000L); s.mark(listOf(row), "seen", true, quiet = true) }
        } catch (e: MailException) { error = e.message ?: "" }
    }
    val save = rememberLauncherForActivityResult(CreateDocument("application/octet-stream")) { uri ->
        val f = saving
        saving = null
        if (uri != null && f != null) s.run {
            val data = s.api.raw("attachment") { arg("message", row.ref); arg("part", f.part) }
            write(context, uri, data)
            s.say(Notice("Fichier enregistré"))
        }
    }

    fun browse(url: String) = browse(context, s, url)
    fun link(url: String, shown: String) {
        if (url.startsWith("mailto:", true)) { MailTo.parse(url).let { s.write(people(it.to.orEmpty()), it.subject.orEmpty()) }; return }
        val lie = deceptive(shown, url) ?: return browse(url)
        s.ask = Ask("Lien trompeur ?", "Le texte affiche « ${lie.first} », mais le lien ouvre « ${lie.second} ».", "Ouvrir quand même", danger = true) { browse(url) }
    }
    fun leaveList() = s.run {
        val r: Unsubscribed = s.api.ask("unsubscribe") { arg("message", row.ref) }
        if (r.url != null) browse(r.url) else s.say(Notice("Désabonnement demandé"))
    }
    fun answer(mode: String) {
        val (draft, quote) = reply(row, m ?: return, mode, account ?: return)
        s.open(Screen.Write(draft, s.signature(account), quote, sign = account?.signatureHtml.orEmpty()))
    }

    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        Row(Modifier.heightIn(min = 52.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Tap(Icons.back, "Retour", tint = c.text) { s.back() }
            Spacer(Modifier.weight(1f))
            Tap(if (row.flagged) Icons.starFill else Icons.star, if (row.flagged) "Ne plus suivre" else "Suivre", tint = if (row.flagged) c.warn else c.text) { s.mark(listOf(row), "flagged", !row.flagged) }
        }
        HorizontalDivider(color = c.border)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), Arrangement.spacedBy(12.dp)) {
            Text(row.title, fontSize = 21.sp, lineHeight = 27.sp, fontWeight = FontWeight.Bold)
            Row(Modifier.fillMaxWidth().clickable { details = !details }, Arrangement.spacedBy(12.dp)) {
                Box(Modifier.size(40.dp).clip(radius).background(tint(account?.color).copy(alpha = .22f)), Alignment.Center) { Text(row.from.who.take(1).uppercase(), fontFamily = Mono, fontWeight = FontWeight.SemiBold) }
                Column(Modifier.weight(1f)) {
                    Text(row.from.who, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (row.from.name.isNotBlank()) Help(row.from.email)
                    Help("à ${row.to.joinToString { if (details) it.full else it.who }}")
                    if (details && row.cc.isNotEmpty()) Help("copie : ${row.cc.joinToString { it.full }}")
                }
                Text(if (details) fullDate(row.date) else shortDate(row.date), color = c.dim, fontFamily = Mono, fontSize = 11.5.sp)
            }
            val msg = m
            if (error.isNotEmpty()) Note(Icons.warning, error, bad = true)
            else if (msg == null) LinearProgressIndicator(Modifier.fillMaxWidth(), color = c.accent, trackColor = c.high)
            else {
                if (msg.dmarc == "fail") Note(Icons.warning, "Expéditeur non authentifié : l’adresse affichée est peut-être usurpée. Ne donnez aucune information.", bad = true)
                msg.security?.let { x ->
                    val (words, bad) = SEALS[x.trust] ?: ("" to false)
                    Note(if (x.error != null) Icons.warning else if (x.encrypted) Icons.lock else Icons.seal, listOf(if (x.encrypted) "Message chiffré." else "", x.error ?: words).filter { it.isNotEmpty() }.joinToString(" "), bad = bad || x.error != null) {
                        if (x.trust == "changed") TextButton({
                            s.ask = Ask("Accepter la nouvelle clé ?", "Empreinte : ${spell(x.fingerprint)}. Comparez-la avec votre correspondant, par téléphone par exemple.", "Accepter", danger = true) {
                                s.run { s.api.raw("accept_key") { arg("message", row.ref) }; round++; s.say(Notice("Nouvelle clé enregistrée")) }
                            }
                        }) { Text("Accepter la clé", color = c.accentText) }
                        if (x.error != null) TextButton({ s.open(Screen.Keys) }) { Text("Mes clés", color = c.accentText) }
                    }
                }
                if (msg.lookalike != null) Note(Icons.warning, "Attention, ce n’est peut-être pas votre contact habituel. Vous écrivez d’ordinaire à ${msg.lookalike} ; ce mail vient de ${row.from.email}.", bad = true)
                if (msg.blockedImages > 0 && !allowed && sealed?.scheme != "smime") Note(Icons.image, "Images distantes bloquées : elles indiquent à l’expéditeur que vous avez lu ce mail.") {
                    Row {
                        TextButton({ images = true }) { Text("Afficher", color = c.accentText) }
                        if (sealed == null) TextButton({ s.settings { it.copy(trustedSenders = it.trustedSenders + row.from.email) }; images = true }) { Text("Toujours", color = c.accentText) }
                    }
                }
                msg.invite?.let { i ->
                    val lines = listOf((i.title.ifBlank { "Rendez-vous" }) + if (i.cancelled) " · annulé" else "", inviteDates(i) + if (i.repeats) " · se répète" else "", i.place, if (i.organizer.isBlank()) "" else "Organisé par ${i.organizer}")
                    Note(Icons.clock, lines.filter { it.isNotBlank() }.joinToString("\n"), bad = i.cancelled) {
                        if (!i.cancelled) TextButton({ if (runCatching { context.startActivity(eventIntent(i)) }.isFailure) s.say(Notice("Aucune application d’agenda n’est installée.", bad = true)) }) { Text("Ajouter à mon agenda", color = c.accentText) }
                    }
                }
                if (msg.unsubscribe != null) Note(Icons.envelope, "Liste de diffusion.") { TextButton({ leaveList() }) { Text("Se désabonner", color = c.accentText) } }
                for (f in msg.attachments.filter { !it.inline && (it.mime == "application/pgp-keys" || it.name.matches(KEY_FILE)) }) Btn("Ajouter la clé ${f.name}", Modifier.fillMaxWidth(), Kind.Ghost, Icons.lock) {
                    s.run { val l: List<String> = s.api.ask("import_attached_key") { arg("message", row.ref); arg("part", f.part) }; s.say(Notice("Clé ajoutée pour ${l.joinToString()}")) }
                }
                for (f in msg.attachments.filter { !it.inline }) Row(
                    Modifier.fillMaxWidth().clip(radius).border(1.dp, c.strong, radius).clickable(enabled = saving == null) { saving = f; save.launch(safeName(f.name)) }.padding(14.dp, 12.dp),
                    Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
                ) {
                    Ic(Icons.paperclip, size = 17.dp, tint = c.muted)
                    Text(f.name, Modifier.weight(1f), fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(size(f.size), color = c.dim, fontFamily = Mono, fontSize = 11.5.sp)
                    Ic(Icons.download, "Enregistrer", size = 17.dp, tint = c.accentText)
                }
                val html = msg.html
                if (html == null) SelectionContainer { Text(msg.text, fontSize = 16.sp, lineHeight = 24.sp) }
                else Body(html, allowed, c.dark, ::link)
                if (talk.size > 1) Column {
                    HorizontalDivider(Modifier.padding(vertical = 8.dp), color = c.border)
                    Eyebrow("Conversation · ${talk.size} messages", Modifier.padding(vertical = 8.dp))
                    for (r in talk) {
                        val here = r.messageId == row.messageId
                        Row(
                            Modifier.fillMaxWidth().clip(radius).background(if (here) c.soft else Color.Transparent).clickable(enabled = !here) { s.open(Screen.Read(r)) }.heightIn(min = 56.dp).padding(12.dp, 8.dp),
                            Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Text(r.from.who, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(r.title, color = c.muted, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                            Text(shortDate(r.date), color = c.dim, fontFamily = Mono, fontSize = 11.5.sp)
                        }
                    }
                }
            }
        }
        val role = s.folders[row.account]?.find { it.path == row.folder }?.role
        val several = row.to.size + row.cc.size > 1
        Dock {
            DockItem(Icons.reply, "Répondre", main = true, enabled = m != null) { answer("reply") }
            if (several) DockItem(Icons.replyAll, "À tous", enabled = m != null) { answer("all") }
            if (role in setOf("archive", "junk", "trash")) DockItem(Icons.tray, "Remettre en réception", short = "Réception") { s.toRole(listOf(row), "inbox") }
            else DockItem(Icons.archive, "Archiver") { s.toRole(listOf(row), "archive") }
            DockItem(Icons.trash, "Supprimer", tint = c.bad) { s.trash(listOf(row)) }
            DockItem(Icons.dots, "Plus d’actions", short = "Plus") { menu = true }
            Box {
                LaterMenu(later, { later = false }) { s.snooze(listOf(row), it) }
                DropdownMenu(menu, { menu = false }, containerColor = c.raised) {
                    DropdownMenuItem({ Text("Transférer") }, { menu = false; answer("forward") }, enabled = m != null, leadingIcon = { Ic(Icons.forward) })
                    DropdownMenuItem({ Text("Me le rappeler plus tard…") }, { menu = false; later = true }, leadingIcon = { Ic(Icons.clock) })
                    DropdownMenuItem({ Text("Déplacer…") }, { menu = false; moving = true }, leadingIcon = { Ic(Icons.folderMove) })
                    DropdownMenuItem({ Text("Marquer non lu") }, { menu = false; s.back(); s.mark(listOf(row), "seen", false) }, leadingIcon = { Ic(Icons.envelope) })
                    DropdownMenuItem({ Text("Indésirable") }, { menu = false; s.toRole(listOf(row), "junk") }, leadingIcon = { Ic(Icons.spam) })
                    HorizontalDivider(color = c.border)
                    for (t in s.config.settings.tags) DropdownMenuItem({ Text(t.name) }, { menu = false; s.mark(listOf(row), t.id, t.id !in row.tags) }, leadingIcon = { Ic(Icons.tag, tint = tint(t.color)) }, trailingIcon = if (t.id in row.tags) ({ Ic(Icons.check) }) else null)
                }
            }
        }
    }
    if (moving) MoveSheet(s, listOf(row)) { moving = false }
}

/** Le nom d'une pièce jointe est choisi par l'expéditeur : ni chemin, ni inversion de sens. */
fun safeName(name: String) = name.filter { !it.isISOControl() && it !in '\u202a'..'\u202e' && it !in '\u2066'..'\u2069' && it != '\u200e' && it != '\u200f' }
    .replace(Regex("[<>:\"/\\\\|?*]"), "_").trim('.', ' ').take(150).ifEmpty { "fichier" }

/** HTML déjà nettoyé par Rust, affiché sans script, sans cache et sans réseau hors images autorisées. */
@SuppressLint("ClickableViewAccessibility")
@Composable
internal fun Body(html: String, images: Boolean, dark: Boolean, onLink: (String, String) -> Unit) {
    val page = remember(html, images, dark) {
        """<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:${if (images) " https:" else ""}">
<style>html{background:#fff;color:#1a1a1f;font:16px/1.55 sans-serif;color-scheme:light;${if (dark) "filter:invert(.93) hue-rotate(180deg)" else ""}}
body{margin:0;padding:14px;overflow-wrap:anywhere}img{max-width:100%;height:auto;${if (dark) "filter:invert(1) hue-rotate(180deg)" else ""}}
table{max-width:100%}pre{white-space:pre-wrap}a{color:#1a48b8}blockquote{margin:12px 0;padding-left:12px;border-left:3px solid #cfcfd8}</style></head><body>$html</body></html>"""
    }
    AndroidView(
        { context ->
            WebView(context).apply {
                settings.run {
                    javaScriptEnabled = false
                    allowFileAccess = false
                    allowContentAccess = false
                    cacheMode = WebSettings.LOAD_NO_CACHE
                    mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
                    useWideViewPort = true
                    loadWithOverviewMode = true
                    setSupportZoom(true)
                    builtInZoomControls = true
                    displayZoomControls = false
                }
                CookieManager.getInstance().setAcceptCookie(false)
                setBackgroundColor(if (dark) 0xFF121212.toInt() else -1)
                isVerticalScrollBarEnabled = false
            }
        },
        Modifier.fillMaxWidth().clip(radiusLarge),
        onRelease = { it.clearCache(true); it.destroy() },
        update = { web ->
            web.settings.blockNetworkLoads = !images
            web.webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView, r: WebResourceRequest): Boolean {
                    // Le texte du lien sert à repérer une destination trompeuse.
                    view.requestFocusNodeHref(android.os.Handler(view.context.mainLooper) { onLink(r.url.toString(), it.data.getString("title").orEmpty()); true }.obtainMessage())
                    return true
                }
                override fun shouldInterceptRequest(view: WebView, r: WebResourceRequest): WebResourceResponse? =
                    if (r.url.scheme == "data" || (images && r.url.scheme == "https")) null else WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))
            }
            if (web.tag != page) { web.tag = page; web.loadDataWithBaseURL(null, page, "text/html", "utf-8", null) }
        },
    )
}
