package app.pocket.mail

import android.annotation.SuppressLint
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
import androidx.compose.foundation.layout.navigationBarsPadding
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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import java.io.ByteArrayInputStream
import kotlinx.coroutines.delay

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
    val allowed = images || s.config.settings.remoteImages || s.config.settings.trustedSenders.any { it.equals(row.from.email, true) }

    LaunchedEffect(row.ref, images) {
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

    fun browse(url: String) {
        if (Uri.parse(url).scheme?.lowercase() !in setOf("http", "https")) return
        s.run {
            val clean = if (s.config.settings.cleanLinks) s.api.ask<String?>("clean_url") { arg("url", url) } ?: url else url
            context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(clean)).addCategory(Intent.CATEGORY_BROWSABLE))
        }
    }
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
        s.open(Screen.Write(draft, s.signature(account), quote))
    }

    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        Row(Modifier.heightIn(min = 60.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Tap(Icons.back, "Retour", tint = c.text) { s.back() }
            Spacer(Modifier.weight(1f))
            val role = s.folders[row.account]?.find { it.path == row.folder }?.role
            if (role in setOf("archive", "junk", "trash")) Tap(Icons.tray, "Remettre en réception", tint = c.text) { s.toRole(listOf(row), "inbox") }
            else Tap(Icons.archive, "Archiver", tint = c.text) { s.toRole(listOf(row), "archive") }
            Tap(Icons.trash, "Supprimer", tint = c.text) { s.trash(listOf(row)) }
            Tap(if (row.flagged) Icons.starFill else Icons.star, if (row.flagged) "Ne plus suivre" else "Suivre", tint = if (row.flagged) c.warn else c.text) { s.mark(listOf(row), "flagged", !row.flagged) }
            Box {
                Tap(Icons.dots, "Plus d’actions", tint = c.text) { menu = true }
                LaterMenu(later, { later = false }) { s.snooze(listOf(row), it) }
                DropdownMenu(menu, { menu = false }, containerColor = c.raised) {
                    DropdownMenuItem({ Text("Me le rappeler plus tard…") }, { menu = false; later = true }, leadingIcon = { Ic(Icons.clock) })
                    DropdownMenuItem({ Text("Déplacer…") }, { menu = false; moving = true }, leadingIcon = { Ic(Icons.folderMove) })
                    DropdownMenuItem({ Text("Marquer non lu") }, { menu = false; s.back(); s.mark(listOf(row), "seen", false) }, leadingIcon = { Ic(Icons.envelope) })
                    DropdownMenuItem({ Text("Indésirable") }, { menu = false; s.toRole(listOf(row), "junk") }, leadingIcon = { Ic(Icons.spam) })
                    HorizontalDivider(color = c.border)
                    for (t in s.config.settings.tags) DropdownMenuItem({ Text(t.name) }, { menu = false; s.mark(listOf(row), t.id, t.id !in row.tags) }, leadingIcon = { Ic(Icons.tag, tint = tint(t.color)) }, trailingIcon = if (t.id in row.tags) ({ Ic(Icons.check) }) else null)
                }
            }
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
                if (msg.lookalike != null) Note(Icons.warning, "Attention, ce n’est peut-être pas votre contact habituel. Vous écrivez d’ordinaire à ${msg.lookalike} ; ce mail vient de ${row.from.email}.", bad = true)
                if (msg.blockedImages > 0 && !allowed) Note(Icons.image, "Images distantes bloquées : elles indiquent à l’expéditeur que vous avez lu ce mail.") {
                    Row {
                        TextButton({ images = true }) { Text("Afficher", color = c.accentText) }
                        TextButton({ s.settings { it.copy(trustedSenders = it.trustedSenders + row.from.email) }; images = true }) { Text("Toujours", color = c.accentText) }
                    }
                }
                if (msg.unsubscribe != null) Note(Icons.envelope, "Liste de diffusion.") { TextButton({ leaveList() }) { Text("Se désabonner", color = c.accentText) } }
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
                if (html == null) SelectionContainer { Text(msg.text, lineHeight = 23.sp) }
                else Body(html, allowed, c.dark, ::link)
            }
        }
        HorizontalDivider(color = c.border)
        Row(Modifier.navigationBarsPadding().padding(12.dp, 10.dp), Arrangement.spacedBy(8.dp)) {
            Btn("Répondre", Modifier.weight(1f), icon = Icons.reply, enabled = m != null) { answer("reply") }
            if (row.to.size + row.cc.size > 1) Btn("À tous", kind = Kind.Ghost, enabled = m != null) { answer("all") }
            Btn("Transférer", kind = Kind.Ghost, enabled = m != null) { answer("forward") }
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
