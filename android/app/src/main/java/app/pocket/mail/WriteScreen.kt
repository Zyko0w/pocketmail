package app.pocket.mail

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LocalTextStyle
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
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

private const val MAX_FILE = 25L shl 20

suspend fun write(context: Context, uri: Uri, data: ByteArray) = withContext(Dispatchers.IO) {
    checkNotNull(context.contentResolver.openOutputStream(uri, "wt")) { "Emplacement inaccessible." }.use { it.write(data) }
}

/** Lit au plus 25 Mo : un fichier trop gros ne doit pas saturer la mémoire. */
suspend fun read(context: Context, uri: Uri): ByteArray = withContext(Dispatchers.IO) {
    checkNotNull(context.contentResolver.openInputStream(uri)) { "Fichier illisible." }.use { input ->
        val out = java.io.ByteArrayOutputStream()
        val buffer = ByteArray(64 shl 10)
        while (true) {
            val n = input.read(buffer)
            if (n < 0) break
            out.write(buffer, 0, n)
            check(out.size() <= MAX_FILE) { "Ce fichier dépasse 25 Mo." }
        }
        out.toByteArray()
    }
}

/** Reprend un brouillon enregistré sur le serveur. */
fun State.resume(r: Row) {
    run {
        val m: Message = api.ask("message") { arg("message", r.ref); arg("images", false) }
        val files = m.attachments.filter { !it.inline }.map { Forwarded(r.ref, it.part, it.name, it.mime) }
        open(Screen.Write(Draft(r.account, r.from.email, r.to, r.cc, m.bcc, subject = r.subject, inReplyTo = m.references.lastOrNull(), references = m.references, forwarded = files, draft = r.ref), m.text))
    }
}

@Composable
fun WriteScreen(s: State, start: Screen.Write) {
    val context = LocalContext.current
    var d by remember { mutableStateOf(start.draft) }
    var body by remember { mutableStateOf(TextFieldValue(start.body, TextRange.Zero)) }
    var files by remember { mutableStateOf(start.files) }
    var copies by remember { mutableStateOf(start.draft.cc.isNotEmpty() || start.draft.bcc.isNotEmpty()) }
    val typing = remember { mutableStateOf(mapOf<String, String>()) }
    var dirty by remember { mutableStateOf(false) }
    var saved by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var senders by remember { mutableStateOf(false) }

    fun current(): Screen.Write {
        val t = typing.value
        val full = d.copy(to = d.to + people(t["À"].orEmpty()), cc = d.cc + people(t["Cc"].orEmpty()), bcc = d.bcc + people(t["Cci"].orEmpty()))
        return Screen.Write(full, body.text, start.quote, files)
    }
    suspend fun save() {
        val w = current()
        dirty = false
        try {
            val at: MsgRef = s.api.ask("save_draft") { arg("draft", w.draft.copy(html = paragraphs(w.body) + w.quote)); arg("files", w.files.map { it.id }) }
            d = d.copy(draft = at)
            saved = "Brouillon enregistré"
        } catch (e: MailException) { dirty = true; saved = "Non enregistré"; throw e }
    }
    fun close() {
        if (busy) return
        busy = true
        s.run(onError = { busy = false }) {
            if (dirty) save()
            if (files.isNotEmpty()) s.api.raw("release_files") { arg("ids", files.map { it.id }) }
            s.back()
        }
    }
    fun send() {
        val w = current()
        val all = w.draft.to + w.draft.cc + w.draft.bcc
        val wrong = all.find { !validEmail(it.email) }
        if (all.isEmpty()) return s.say(Notice("Ajoutez au moins un destinataire.", bad = true))
        if (wrong != null) return s.say(Notice("Adresse incorrecte : ${wrong.email}", bad = true))
        val forgot = files.isEmpty() && w.draft.forwarded.isEmpty() && Regex("pi[èe]ces? jointes?|ci-joint", RegexOption.IGNORE_CASE).containsMatchIn(w.body)
        if (forgot) s.ask = Ask("Pièce jointe oubliée ?", "Vous parlez d’une pièce jointe, mais il n’y en a pas.", "Envoyer quand même") { s.send(w) }
        else if (w.draft.subject.isBlank()) s.ask = Ask("Envoyer sans objet ?", "Le message n’a pas d’objet.", "Envoyer") { s.send(w) }
        else s.send(w)
    }
    BackHandler { close() }
    LaunchedEffect(body.text, d.copy(draft = null), files) {
        if (!dirty) return@LaunchedEffect
        delay(8000)
        if (!busy) runCatching { save() }
    }
    val pick = rememberLauncherForActivityResult(OpenMultipleDocuments()) { uris ->
        s.run {
            for (uri in uris) {
                val name = withContext(Dispatchers.IO) { context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null } } ?: "fichier"
                val data = read(context, uri)
                check(files.sumOf { it.size } + data.size <= MAX_FILE) { "Les pièces jointes dépassent 25 Mo au total." }
                val id: String = s.api.ask("add_file", data) { arg("name", name); arg("mime", context.contentResolver.getType(uri) ?: "application/octet-stream") }
                files = files + Picked(id, name, data.size.toLong())
                dirty = true
            }
        }
    }

    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().imePadding()) {
        Row(Modifier.heightIn(min = 52.dp).padding(start = 4.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Tap(Icons.x, "Fermer et garder le brouillon", tint = c.text) { close() }
            Column(Modifier.weight(1f)) { Title(if (start.draft.replied != null) "Répondre" else "Message", size = 17); if (saved.isNotEmpty()) Help(saved) }
        }
        HorizontalDivider(color = c.border)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
            val from = s.config.accounts.filter { it.enabled }.flatMap { a -> (listOf(a.email) + a.aliases).map { a to it } }
            if (from.size > 1) Box {
                Row(Modifier.fillMaxWidth().clickable(enabled = d.draft == null) { senders = true }.padding(16.dp, 13.dp)) { Label("De"); Text(d.from, Modifier.weight(1f)); Ic(Icons.caretDown, size = 14.dp, tint = c.dim) }
                DropdownMenu(senders, { senders = false }, containerColor = c.raised) { for ((a, e) in from) DropdownMenuItem({ Text(e) }, { senders = false; d = d.copy(account = a.id, from = e) }) }
            }
            HorizontalDivider(color = c.line)
            fun typed(k: String): (String) -> Unit = { typing.value = typing.value + (k to it); dirty = true }
            People(s, "À", d.to, typing.value["À"].orEmpty(), typed("À")) { d = d.copy(to = it); dirty = true }
            if (copies) {
                People(s, "Cc", d.cc, typing.value["Cc"].orEmpty(), typed("Cc")) { d = d.copy(cc = it); dirty = true }
                People(s, "Cci", d.bcc, typing.value["Cci"].orEmpty(), typed("Cci")) { d = d.copy(bcc = it); dirty = true }
            }
            Row(Modifier.padding(16.dp, 13.dp), verticalAlignment = Alignment.CenterVertically) {
                Label("Objet")
                Plain(TextFieldValue(d.subject, TextRange(d.subject.length)), "Objet", Modifier.weight(1f), single = true) { d = d.copy(subject = it.text); dirty = true }
                if (!copies) Text("Cc Cci", Modifier.clip(radius).clickable { copies = true }.padding(8.dp, 4.dp), color = c.muted, fontSize = 13.sp)
            }
            HorizontalDivider(color = c.line)
            Plain(body, "Message", Modifier.fillMaxWidth().padding(16.dp).heightIn(min = 180.dp)) { if (it.text != body.text) dirty = true; body = it }
            Column(Modifier.padding(horizontal = 16.dp), Arrangement.spacedBy(8.dp)) {
                for (f in files) Chip(f.name, size(f.size)) { files = files - f; dirty = true; s.run { s.api.raw("release_files") { arg("ids", listOf(f.id)) } } }
                for (f in d.forwarded) Chip(f.name, "") { d = d.copy(forwarded = d.forwarded - f); dirty = true }
                if (start.quote.isNotEmpty()) Help("Le message d’origine est joint à la suite du vôtre.", Modifier.padding(bottom = 20.dp))
            }
        }
        // Collée au clavier : envoyer et joindre restent sous le pouce pendant la frappe.
        HorizontalDivider(color = c.border)
        Row(Modifier.fillMaxWidth().background(c.surface).padding(12.dp, 8.dp), Arrangement.spacedBy(10.dp)) {
            Btn("Joindre", Modifier.weight(1f), Kind.Ghost, Icons.paperclip) { pick.launch(arrayOf("*/*")) }
            Btn("Envoyer", Modifier.weight(1.6f), icon = Icons.paperPlane, enabled = !busy) { send() }
        }
    }
}

@Composable private fun Label(text: String) = Text(text, Modifier.width(52.dp), color = c.dim, fontSize = 14.sp)

@Composable
private fun Plain(value: TextFieldValue, label: String, modifier: Modifier, single: Boolean = false, onChange: (TextFieldValue) -> Unit) {
    var held by remember { mutableStateOf(value) }
    // Garde la position du curseur quand seul le texte vient du parent.
    val shown = if (held.text == value.text) held else value
    BasicTextField(
        shown, { held = it; onChange(it) }, modifier.semantics { contentDescription = label }, textStyle = LocalTextStyle.current.copy(color = c.text), singleLine = single,
        cursorBrush = SolidColor(c.accentText), keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences, imeAction = if (single) ImeAction.Next else ImeAction.Default),
    )
}

@Composable
private fun Chip(name: String, note: String, onRemove: () -> Unit) = Row(
    Modifier.fillMaxWidth().clip(radius).border(1.dp, c.border, radius).padding(start = 12.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
) {
    Ic(Icons.paperclip, size = 16.dp, tint = c.muted)
    Text(name, Modifier.weight(1f), fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    Text(note, color = c.dim, fontFamily = Mono, fontSize = 11.sp)
    Tap(Icons.x, "Retirer $name", onClick = onRemove)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun People(s: State, label: String, list: List<Person>, text: String, onText: (String) -> Unit, onChange: (List<Person>) -> Unit) {
    var hints by remember { mutableStateOf(emptyList<Person>()) }
    fun add(p: List<Person>) { onText(""); hints = emptyList(); onChange((list + p).distinctBy { it.email.lowercase() }) }
    LaunchedEffect(text) { hints = if (text.trim().length > 1) runCatching { s.api.ask<List<Person>>("suggest") { arg("text", text.trim()) } }.getOrDefault(emptyList()).filter { it !in list }.take(4) else emptyList() }
    FlowRow(Modifier.fillMaxWidth().padding(16.dp, 9.dp), Arrangement.spacedBy(6.dp), Arrangement.spacedBy(6.dp), itemVerticalAlignment = Alignment.CenterVertically) {
        Label(label)
        for (p in list) Row(
            Modifier.clip(CircleShape).background(if (validEmail(p.email)) c.soft else c.badSoft).clickable(onClickLabel = "Retirer") { onChange(list - p) }.padding(12.dp, 5.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically,
        ) { Text(p.who, Modifier.widthIn(max = 200.dp), fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis); Ic(Icons.x, size = 11.dp, tint = c.muted) }
        BasicTextField(
            text, { if (it.endsWith(",") || it.endsWith(";")) add(people(it)) else onText(it) },
            Modifier.weight(1f).widthIn(min = 120.dp).padding(vertical = 5.dp).onFocusChanged { if (!it.isFocused && validEmail(text.trim())) add(people(text)) }.semantics { contentDescription = label },
            textStyle = LocalTextStyle.current.copy(color = c.text), singleLine = true, cursorBrush = SolidColor(c.accentText),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email, imeAction = ImeAction.Next), keyboardActions = KeyboardActions { if (text.isBlank()) defaultKeyboardAction(ImeAction.Next) else add(people(text)) },
        )
    }
    for (p in hints) Column(Modifier.fillMaxWidth().background(c.surface).clickable { add(listOf(p)) }.padding(68.dp, 9.dp, 16.dp, 9.dp)) { Text(p.who, fontSize = 14.sp); Help(p.email) }
    HorizontalDivider(color = c.line)
}
