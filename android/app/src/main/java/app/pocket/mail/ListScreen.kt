package app.pocket.mail

import android.app.DatePickerDialog
import android.app.TimePickerDialog
import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.LocalDateTime
import java.time.ZoneId
import kotlinx.coroutines.launch

fun tint(hex: String?): Color = runCatching { Color(android.graphics.Color.parseColor(hex)) }.getOrDefault(Color(0xFF2F6AF5))

@Composable
fun Logo(size: Int) = Box(Modifier.size(size.dp).clip(RoundedCornerShape((size * .23f).dp)).background(Color(0xFF2F6AF5)), Alignment.Center) {
    Image(painterResource(R.drawable.ic_mark), null, Modifier.size((size * 1.28f).dp))
}

@Composable
fun Welcome(s: State) = Column(
    Modifier.fillMaxSize().systemBarsPadding().padding(28.dp), Arrangement.spacedBy(18.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
) {
    Logo(76)
    Text("TOUS VOS MAILS,\nUNE SEULE POCHE", fontFamily = Display, fontSize = 30.sp, lineHeight = 31.sp, textAlign = TextAlign.Center)
    Text("Gmail, Outlook, Yahoo, iCloud, Orange, Free et toute boîte IMAP. Seuls les derniers mails sont gardés ici, chiffrés, puis effacés.", color = c.muted, textAlign = TextAlign.Center)
    Spacer(Modifier.height(4.dp))
    Btn("Ajouter un compte", Modifier.fillMaxWidth(), icon = Icons.plus) { s.open(Screen.AddAccount()) }
    Btn("Importer depuis mon PC", Modifier.fillMaxWidth(), Kind.Ghost, Icons.arrowsDownUp) { s.open(Screen.Settings) }
}

/** Actions sur un dossier, ouvertes par un appui long. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun FolderSheet(s: State, v: View, name: String, close: () -> Unit) = ModalBottomSheet(close, containerColor = c.raised) {
    val role = s.roleOf(v)
    @Composable fun act(icon: String, text: String, bad: Boolean = false, f: () -> Unit) = Line(icon, text, tint = if (bad) c.bad else c.text, onClick = { close(); f() })
    Column(Modifier.padding(12.dp, 0.dp, 12.dp, 24.dp)) {
        Title(name, Modifier.padding(12.dp, 4.dp, 12.dp, 12.dp), 17)
        if (role !in setOf("flagged", "drafts", "sent")) act(Icons.checks, "Tout marquer comme lu") { s.readAll(v, name) }
        if (role == "trash" || role == "junk") act(Icons.trash, "Vider", true) { s.emptyFolder(v, name) }
        if (v is View.Path && role == null) {
            act(Icons.pencil, "Renommer") { s.renameFolder(v, name) }
            act(Icons.trash, "Supprimer le dossier", true) { s.deleteFolder(v, name) }
        }
    }
}

/** Ordre des boîtes : la feuille reste ouverte tant qu'on déplace. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun OrderSheet(s: State, close: () -> Unit) = ModalBottomSheet(close, containerColor = c.raised) {
    Column(Modifier.verticalScroll(rememberScrollState()).padding(12.dp, 0.dp, 12.dp, 24.dp)) {
        Title("Ordre des boîtes", Modifier.padding(12.dp, 4.dp, 12.dp, 12.dp), 17)
        val all = s.config.accounts
        for ((i, a) in all.withIndex()) Row(Modifier.fillMaxWidth().padding(start = 12.dp), Arrangement.spacedBy(9.dp), Alignment.CenterVertically) {
            Box(Modifier.size(10.dp).clip(RoundedCornerShape(3.dp)).background(tint(a.color)))
            Text(a.title, Modifier.weight(1f), fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Tap(Icons.arrowUp, "Monter ${a.title}", i > 0, c.text) { s.moveAccount(a.id, -1) }
            Tap(Icons.arrowDown, "Descendre ${a.title}", i < all.lastIndex, c.text) { s.moveAccount(a.id, 1) }
        }
    }
}

/** Panneau des dossiers : il monte du bas, les boîtes courantes en tuiles, puis chaque compte. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Folders(s: State, close: () -> Unit, order: () -> Unit, options: (View, String) -> Unit) = ModalBottomSheet(
    close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = c.raised,
) {
    val tall = LocalWindowInfo.current.containerDpSize.height * .72f
    Column(Modifier.heightIn(max = tall).verticalScroll(rememberScrollState()).padding(12.dp, 0.dp, 12.dp, 16.dp)) {
        val tiles = ROLES.filterKeys { it != "all" }.map { (role, look) -> Triple(role, look.first, look.second) }
        val more = listOf(Triple("cleanup", "Ménage", Icons.broom), Triple("later", "En attente", Icons.clock), Triple("settings", "Réglages", Icons.gear))
        for (line in (tiles + more).chunked(4)) Row(Modifier.fillMaxWidth()) {
            for ((role, name, icon) in line) {
                val v = View.Role(role)
                Tile(icon, name, s.view == v, when (role) { "inbox" -> s.unread(role); "later" -> s.config.later.size; else -> 0 }, onLong = { if (role in ROLES) { close(); options(v, name) } }) {
                    close()
                    when (role) { "cleanup" -> s.open(Screen.Cleanup); "later" -> s.open(Screen.Later); "settings" -> s.open(Screen.Settings); else -> s.go(v) }
                }
            }
            repeat(4 - line.size) { Spacer(Modifier.weight(1f)) }
        }
        // Boîtes repliées, retrouvées au prochain lancement.
        val prefs = LocalContext.current.getSharedPreferences("ui", Context.MODE_PRIVATE)
        var closed by remember { mutableStateOf(prefs.getStringSet("closed", emptySet()).orEmpty().toSet()) }
        for (a in s.config.accounts) {
            val shut = a.id in closed
            Row(Modifier.padding(top = 10.dp).clip(radius).clickable(onClickLabel = if (shut) "Déplier" else "Replier") { closed = if (shut) closed - a.id else closed + a.id; prefs.edit().putStringSet("closed", closed).apply() }.padding(start = 12.dp), Arrangement.spacedBy(9.dp), Alignment.CenterVertically) {
                Box(Modifier.size(10.dp).clip(RoundedCornerShape(3.dp)).background(tint(a.color)))
                Text(a.title, Modifier.weight(1f), fontWeight = FontWeight.SemiBold, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (s.config.accounts.size > 1 && a == s.config.accounts.first()) Tap(Icons.arrowsDownUp, "Changer l’ordre des boîtes") { close(); order() }
                Ic(if (shut) Icons.caretRight else Icons.caretDown, if (shut) "Boîte repliée" else null, size = 14.dp, tint = c.dim)
                Tap(Icons.plus, "Nouveau dossier dans ${a.title}") { close(); s.newFolder(a.id) }
            }
            val off = s.offline[a.id]
            if (a.needsAuth || off?.code == "auth" || off?.code == "needs_reauth") Line(Icons.warning, "Reconnecter", tint = c.warn, onClick = { close(); s.open(Screen.AddAccount(a)) })
            else if (off != null) Help(off.message ?: "Hors ligne", Modifier.padding(horizontal = 12.dp))
            val order = ROLES.keys.toList()
            if (!shut) for (f in s.folders[a.id].orEmpty().filter { it.selectable }.sortedWith(compareBy({ order.indexOf(it.role).let { i -> if (i < 0) 99 else i } }, { it.segments.joinToString("/") }))) {
                val on = s.view == View.Path(a.id, f.path)
                Line(ROLES[f.role]?.second ?: Icons.folder, f.title, on, onClick = { close(); s.go(View.Path(a.id, f.path)) }, onLong = { close(); options(View.Path(a.id, f.path), f.title) }) { if (f.unread > 0 && f.role !in setOf("trash", "sent", "drafts")) Count(f.unread, on) }
            }
        }
    }
}

/** Noms courts : quatre tuiles tiennent sur la largeur d'un petit téléphone. */
private val SHORT = mapOf("Boîte de réception" to "Réception", "Indésirables" to "Spam")

@Composable
private fun RowScope.Tile(icon: String, name: String, on: Boolean, count: Int, onLong: () -> Unit, onClick: () -> Unit) = Box(Modifier.weight(1f).padding(3.dp)) {
    Column(
        Modifier.fillMaxWidth().height(76.dp).clip(radiusLarge).background(if (on) c.accent else c.high).combinedClickable(onLongClick = onLong, onClick = onClick).semantics { selected = on },
        Arrangement.spacedBy(6.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        Ic(icon, size = 25.dp, tint = if (on) Color.White else c.text)
        Text(SHORT[name] ?: name, color = if (on) Color.White else c.text, fontSize = 12.5.sp, fontWeight = FontWeight.Medium, maxLines = 1)
    }
    if (count > 0) Box(Modifier.align(Alignment.TopEnd).padding(6.dp)) { Count(count, !on) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ListScreen(s: State) {
    val scope = rememberCoroutineScope()
    val list = rememberLazyListState()
    val open = remember { mutableStateListOf<MsgRef>() }
    var folders by remember { mutableStateOf(false) }
    var ordering by remember { mutableStateOf(false) }
    var searching by remember { mutableStateOf(s.search.isNotEmpty()) }
    var moving by remember { mutableStateOf(false) }
    var options by remember { mutableStateOf<Pair<View, String>?>(null) }
    fun quitSearch() { searching = false; if (s.search.isNotEmpty()) { s.search = ""; s.refresh() } }

    BackHandler(s.view != View.Role("inbox")) { s.go(View.Role("inbox")) }
    BackHandler(s.filter != "all") { s.filter = "all"; s.refresh() }
    BackHandler(searching, ::quitSearch)
    BackHandler(s.picked.isNotEmpty()) { s.picked.clear() }

    val groups = remember(s.rows, s.config.settings.threads, s.search) { if (s.config.settings.threads && s.search.isBlank()) threads(s.rows) else s.rows.map { listOf(it) } }
    val nearEnd by remember { derivedStateOf { (list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) >= list.layoutInfo.totalItemsCount - 12 } }
    LaunchedEffect(nearEnd, s.next, s.loading) { if (nearEnd && s.next != null && !s.loading) s.more() }
    LaunchedEffect(s.view, s.filter) { list.scrollToItem(0) }
    LaunchedEffect(s.view) { if (s.search.isEmpty()) searching = false }

    Column(Modifier.fillMaxSize().background(c.bg).statusBarsPadding()) {
        Row(Modifier.fillMaxWidth().background(if (s.picked.isEmpty()) c.bg else c.soft).heightIn(min = 52.dp).padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            if (s.picked.isNotEmpty()) {
                Text("${s.picked.size} sélectionné${if (s.picked.size > 1) "s" else ""}", Modifier.weight(1f), fontWeight = FontWeight.SemiBold, fontSize = 17.sp)
                Tap(Icons.selectAll, "Tout sélectionner", tint = c.text) { s.selectAll() }
                Tap(Icons.x, "Annuler la sélection", tint = c.text) { s.picked.clear() }
            } else {
                // Toucher le titre remonte en haut de la liste.
                Title(s.title, Modifier.weight(1f).clickable(onClickLabel = "Revenir en haut") { scope.launch { list.animateScrollToItem(0) } }.padding(vertical = 10.dp))
                if (s.readable) Tap(Icons.checks, "Tout marquer comme lu", tint = c.text) { s.readAll(s.view, s.title) }
                if ((s.role == "trash" || s.role == "junk") && s.rows.isNotEmpty()) Tap(Icons.trash, "Vider le dossier", tint = c.bad) { s.emptyFolder(s.view, s.title) }
            }
        }
        HorizontalDivider(color = c.border)
        if (s.listError.isNotEmpty()) Box(Modifier.padding(12.dp)) { Note(Icons.warning, s.listError, bad = true) }
        PullToRefreshBox(s.loading && s.next == null, s::refresh, Modifier.weight(1f)) {
            LazyColumn(Modifier.fillMaxSize(), list, PaddingValues(bottom = 24.dp)) {
                if (groups.isEmpty() && !s.loading && s.listError.isEmpty()) item {
                    Column(Modifier.fillMaxWidth().padding(top = 90.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
                        Ic(Icons.check, tint = c.dim, size = 30.dp)
                        Text(if (s.search.isNotEmpty() || s.filter != "all") "Aucun message ne correspond." else "Rien ici. Profitez-en.", color = c.dim)
                    }
                }
                for (g in groups) {
                    val expanded = g.size > 1 && g[0].ref in open
                    items(if (expanded) g else g.take(1), key = { "${it.account}/${it.folder}/${it.uid}" }) { r ->
                        val head = r === g[0]
                        Mail(s, r, if (head && !expanded) g else listOf(r), if (head) g.size else 1, !head, expanded) { if (!open.remove(g[0].ref)) open.add(g[0].ref) }
                    }
                }
            }
        }
        when {
            s.picked.isNotEmpty() -> Selection(s) { moving = true }
            searching -> SearchBar(s, ::quitSearch)
            else -> Dock {
                DockItem(Icons.folder, "Dossiers") { folders = true }
                DockItem(Icons.search, "Rechercher") { searching = true }
                DockItem(Icons.envelope, "Non lus", on = s.filter == "unread") { s.filter = if (s.filter == "unread") "all" else "unread"; s.refresh() }
                DockItem(Icons.pencil, "Nouveau message", main = true, short = "Écrire") { s.write() }
            }
        }
    }
    if (ordering) OrderSheet(s) { ordering = false }
    if (folders) Folders(s, { folders = false }, { ordering = true }) { v, name -> options = v to name }
    if (moving) MoveSheet(s, s.selection) { moving = false }
    options?.let { (v, name) -> FolderSheet(s, v, name) { options = null } }
}

/** Champ de recherche juste au-dessus du clavier. */
@Composable
private fun SearchBar(s: State, quit: () -> Unit) {
    val focus = LocalFocusManager.current
    val field = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (s.search.isEmpty()) field.requestFocus() }
    Column(Modifier.fillMaxWidth().background(c.surface).imePadding().navigationBarsPadding()) {
        HorizontalDivider(color = c.border)
        OutlinedTextField(
            s.search, { s.search = it }, Modifier.fillMaxWidth().padding(10.dp, 8.dp).focusRequester(field).semantics { contentDescription = "Rechercher" },
            placeholder = { Text("Nom, mot, de:zoe, avec:pj…", color = c.dim, maxLines = 1) }, leadingIcon = { Ic(Icons.search, tint = c.dim, size = 22.dp) },
            trailingIcon = { Tap(Icons.x, "Quitter la recherche", tint = c.text) { focus.clearFocus(); quit() } },
            singleLine = true, shape = radiusLarge, keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search), keyboardActions = KeyboardActions { s.refresh(); focus.clearFocus() },
            colors = OutlinedTextFieldDefaults.colors(unfocusedBorderColor = c.strong, focusedBorderColor = c.accent),
        )
    }
}

@Composable
private fun Selection(s: State, move: () -> Unit) {
    val list = s.selection
    var menu by remember { mutableStateOf(false) }
    var later by remember { mutableStateOf(false) }
    val seen = list.all { it.seen }
    val flagged = list.all { it.flagged }
    Dock {
        if (s.role in setOf("archive", "junk", "trash")) DockItem(Icons.tray, "Remettre en réception", short = "Réception") { s.toRole(list, "inbox") }
        else DockItem(Icons.archive, "Archiver") { s.toRole(list, "archive") }
        DockItem(Icons.trash, "Supprimer", tint = c.bad) { s.trash(list) }
        DockItem(if (seen) Icons.envelope else Icons.envelopeOpen, if (seen) "Marquer non lus" else "Marquer lus", short = if (seen) "Non lu" else "Lu") { s.mark(list, "seen", !seen) }
        DockItem(Icons.folderMove, "Déplacer") { move() }
        DockItem(Icons.dots, "Plus d’actions", short = "Plus") { menu = true }
        Box {
            LaterMenu(later, { later = false }) { s.snooze(list, it) }
            DropdownMenu(menu, { menu = false }, containerColor = c.raised) {
                DropdownMenuItem({ Text("Me le rappeler plus tard…") }, { menu = false; later = true }, leadingIcon = { Ic(Icons.clock) })
                DropdownMenuItem({ Text(if (flagged) "Ne plus suivre" else "Suivre") }, { menu = false; s.mark(list, "flagged", !flagged) }, leadingIcon = { Ic(Icons.star) })
                DropdownMenuItem({ Text("Indésirable") }, { menu = false; s.toRole(list, "junk") }, leadingIcon = { Ic(Icons.spam) })
            }
        }
    }
}

@Composable
fun LaterMenu(open: Boolean, close: () -> Unit, pick: (Long) -> Unit) = DropdownMenu(open, close, containerColor = c.raised) {
    val context = LocalContext.current
    for ((name, at) in moments()) DropdownMenuItem({ Column { Text(name); Help(soonDate(at)) } }, { close(); pick(at) }, leadingIcon = { Ic(Icons.clock) })
    DropdownMenuItem({ Text("Choisir une date…") }, { close(); chooseDate(context, pick) }, leadingIcon = { Ic(Icons.pencil) })
}

/** Jour puis heure, avec les sélecteurs d'Android. */
private fun chooseDate(context: Context, pick: (Long) -> Unit) {
    val now = LocalDateTime.now().plusHours(1)
    val day = DatePickerDialog(context, { _, y, m, d ->
        TimePickerDialog(context, { _, h, min -> pick(LocalDateTime.of(y, m + 1, d, h, min).atZone(ZoneId.systemDefault()).toEpochSecond()) }, now.hour, 0, true).show()
    }, now.year, now.monthValue - 1, now.dayOfMonth)
    day.datePicker.minDate = System.currentTimeMillis() - 1000
    day.show()
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MoveSheet(s: State, rows: List<Row>, close: () -> Unit) = ModalBottomSheet(close, containerColor = c.raised) {
    val account = rows.map { it.account }.distinct().singleOrNull()
    LazyColumn(contentPadding = PaddingValues(12.dp, 0.dp, 12.dp, 24.dp)) {
        item { Title("Déplacer vers", Modifier.padding(12.dp, 4.dp, 12.dp, 12.dp), 17) }
        if (account == null) item { Help("Choisissez des messages d’un seul compte.", Modifier.padding(12.dp)) }
        else items(s.folders[account].orEmpty().filter { it.selectable && it.path != rows[0].folder }) { f ->
            Line(ROLES[f.role]?.second ?: Icons.folder, f.title, onClick = { close(); s.moveTo(rows, f) })
        }
    }
}

@Composable
private fun Mail(s: State, r: Row, members: List<Row>, count: Int, child: Boolean, expanded: Boolean, toggle: () -> Unit) {
    val scope = rememberCoroutineScope()
    val swipe = rememberSwipeToDismissBoxState(positionalThreshold = { it * .4f })
    fun open() { if (r.draft) s.resume(r) else s.open(Screen.Read(r)) }
    fun pick() { if (r.ref in s.picked) s.picked.removeAll(members.map { it.ref }.toSet()) else s.picked.addAll(members.map { it.ref }) }
    val picked = r.ref in s.picked
    val unread = members.any { !it.seen }
    SwipeToDismissBox(
        swipe, gesturesEnabled = s.picked.isEmpty(),
        onDismiss = { if (it == SwipeToDismissBoxValue.StartToEnd) s.toRole(members, "archive") else s.trash(members); scope.launch { swipe.reset() } },
        backgroundContent = {
            val end = swipe.dismissDirection == SwipeToDismissBoxValue.EndToStart
            Box(Modifier.fillMaxSize().background(if (end) c.bad.copy(alpha = .85f) else c.accent).padding(horizontal = 24.dp), if (end) Alignment.CenterEnd else Alignment.CenterStart) {
                Ic(if (end) Icons.trash else Icons.archive, tint = Color.White, size = 24.dp)
            }
        },
    ) {
        Column(Modifier.background(c.bg)) {
            Row(
                Modifier.fillMaxWidth().background(if (picked) c.accent.copy(alpha = .22f) else c.bg).height(IntrinsicSize.Min)
                    .combinedClickable(onLongClick = ::pick) { if (s.picked.isEmpty()) open() else pick() }
                    .semantics { customActions = listOf(CustomAccessibilityAction("Archiver") { s.toRole(members, "archive"); true }, CustomAccessibilityAction("Supprimer") { s.trash(members); true }) },
            ) {
                Box(Modifier.width(3.dp).fillMaxHeight().background(if (s.config.accounts.size > 1 && s.view is View.Role) tint(s.account(r.account)?.color).copy(alpha = .8f) else Color.Transparent))
                Column(Modifier.weight(1f).padding(if (child) 30.dp else 14.dp, 12.dp, 14.dp, 12.dp), Arrangement.spacedBy(3.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                        if (unread) Box(Modifier.size(8.dp).clip(CircleShape).background(c.accent).semantics { contentDescription = "Non lu" })
                        val who = if (s.role == "sent" || s.role == "drafts") r.to.joinToString { it.who }.ifEmpty { "Sans destinataire" } else r.from.who
                        Text(who, Modifier.weight(1f), fontSize = 16.sp, color = if (unread) c.text else c.muted, fontWeight = if (unread) FontWeight.Bold else FontWeight.Normal, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (count > 1) Row(
                            Modifier.clip(CircleShape).combinedClickable(onClickLabel = "Voir la conversation", onClick = toggle).background(c.high).padding(11.dp, 6.dp),
                            Arrangement.spacedBy(3.dp), Alignment.CenterVertically,
                        ) { Ic(if (expanded) Icons.caretDown else Icons.caretRight, size = 10.dp, tint = c.muted); Text("$count", color = c.muted, fontFamily = Mono, fontSize = 11.sp, lineHeight = 14.sp) }
                        Text(shortDate(r.date), color = if (unread) c.accentText else c.dim, fontFamily = Mono, fontSize = 11.5.sp)
                    }
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        r.tags.forEach { t -> Box(Modifier.size(9.dp).clip(RoundedCornerShape(3.dp)).background(tint(s.tag(t).color))) }
                        Text(r.title, Modifier.weight(1f), color = if (unread) c.text else c.muted, fontSize = 15.sp, fontWeight = if (unread) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (r.answered) Ic(Icons.reply, "Répondu", size = 14.dp, tint = c.dim)
                        if (r.hasAttachments) Ic(Icons.paperclip, "Pièce jointe", size = 14.dp, tint = c.dim)
                        if (r.flagged) Ic(Icons.starFill, "Suivi", size = 15.dp, tint = c.warn)
                    }
                }
            }
            HorizontalDivider(color = c.line)
        }
    }
}
