package app.pocket.mail

import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

sealed interface View {
    data class Role(val role: String) : View
    data class Path(val account: String, val path: String) : View
}

sealed interface Screen {
    data object List : Screen
    data class Read(val row: Row) : Screen
    /** `sign` : signature mise en forme, ajoutée après le texte saisi. */
    data class Write(
        val draft: Draft, val body: String = "", val quote: String = "", val files: kotlin.collections.List<Picked> = emptyList(), val sign: String = "",
    ) : Screen { val html get() = paragraphs(body) + sign + quote }
    data class AddAccount(val existing: Account? = null) : Screen
    data object Settings : Screen
    data object Cleanup : Screen
    data object Later : Screen
    data object Keys : Screen
}

data class Picked(val id: String, val name: String, val size: Long)
data class Notice(val text: String, val bad: Boolean = false, val action: String? = null, val run: () -> Unit = {})
/** Question à l'utilisateur ; avec `input`, la réponse saisie est passée à `run`. */
data class Ask(val title: String, val text: String, val ok: String, val danger: Boolean = false, val input: String? = null, val run: (String) -> Unit)

private const val PAGE = 50

/** Au-delà, une sélection devient lente et risquée : on s'arrête et on le dit. */
private const val MAX_PICKED = 2000

/** État de toute l'application. Modifié uniquement depuis le fil principal. */
class State(val api: Api, val scope: CoroutineScope, private val onTop: (String, Long) -> Unit = { _, _ -> }) {
    var ready by mutableStateOf(false)
    var config by mutableStateOf(Config())
    val folders = mutableStateMapOf<String, kotlin.collections.List<Folder>>()
    val offline = mutableStateMapOf<String, Event>()

    val stack = mutableStateListOf<Screen>(Screen.List)
    var view by mutableStateOf<View>(View.Role("inbox"))
    var rows by mutableStateOf(emptyList<Row>())
    var next by mutableStateOf<kotlin.collections.List<Cursor>?>(null)
    var loading by mutableStateOf(false)
    var search by mutableStateOf("")
    var filter by mutableStateOf("all")
    var listError by mutableStateOf("")
    val picked = mutableStateListOf<MsgRef>()
    val selection by derivedStateOf { val p = picked.toSet(); rows.filter { it.ref in p } }
    var notice by mutableStateOf<Notice?>(null)
    var ask by mutableStateOf<Ask?>(null)

    private var listing: Job? = null
    private var hush: Job? = null
    private var pending: Pair<Job, suspend () -> Unit>? = null

    /** Envoi en cours, à laisser finir même si l'application passe en arrière-plan. */
    var sending: Job? = null
        private set
    private val later = HashMap<String, Job>()

    val title by derivedStateOf {
        when (val v = view) {
            is View.Role -> ROLES[v.role]?.first ?: ""
            is View.Path -> folders[v.account]?.find { it.path == v.path }?.title ?: "Dossier"
        }
    }
    val role get() = roleOf(view)
    fun roleOf(v: View) = when (v) {
        is View.Role -> v.role
        is View.Path -> folders[v.account]?.find { it.path == v.path }?.role
    }
    fun unreadIn(v: View) = when (v) {
        is View.Role -> unread(v.role)
        is View.Path -> folders[v.account]?.find { it.path == v.path }?.unread ?: 0
    }

    /** Seulement quand la liste montre le dossier entier : sinon « tout » serait trompeur. */
    val readable get() = search.isBlank() && filter != "flagged" && role !in setOf("flagged", "drafts", "sent") && (unreadIn(view) > 0 || rows.any { !it.seen })

    fun account(id: String) = config.accounts.find { it.id == id }
    fun unread(role: String) = folders.values.sumOf { l -> l.find { it.role == role }?.unread ?: 0 }

    // ---- Navigation ----

    fun open(s: Screen) { stack.add(s) }
    fun back() { if (stack.size > 1) stack.removeAt(stack.lastIndex) }

    fun go(v: View) {
        view = v; search = ""; filter = "all"; rows = emptyList(); next = null; picked.clear()
        while (stack.size > 1) back()
        refresh()
    }

    // ---- Messages à l'utilisateur ----

    fun say(n: Notice, ms: Long = if (n.bad) 7000 else 3000) {
        notice = n
        hush?.cancel()
        hush = scope.launch { delay(ms); if (notice === n) notice = null }
    }

    /** Lance un travail et affiche l'erreur éventuelle. */
    fun run(onError: () -> Unit = {}, f: suspend () -> Unit): Job = scope.launch {
        try { f() } catch (e: CancellationException) { throw e } catch (e: Exception) {
            onError()
            say(Notice(e.message ?: "Erreur inconnue", bad = true))
        }
    }

    // ---- Chargement ----

    fun reload(): Job = run {
        config = api.ask("bootstrap")
        ready = true
        folders.keys.filter { account(it) == null }.forEach { folders.remove(it) }
        config.accounts.filter { it.enabled }.forEach { loadFolders(it.id) }
        refresh()
    }

    /** Monte (-1) ou descend (+1) un compte dans la liste. */
    fun moveAccount(id: String, by: Int) {
        val before = config.accounts
        val from = before.indexOfFirst { it.id == id }
        if (from < 0 || from + by !in before.indices) return
        val next = before.toMutableList().apply { add(from + by, removeAt(from)) }
        config = config.copy(accounts = next)
        run({ config = config.copy(accounts = before) }) { api.raw("order_accounts") { arg("ids", next.map { it.id }) } }
    }

    fun loadFolders(id: String) {
        scope.launch {
            try {
                folders[id] = api.ask("folders") { arg("account", id); arg("fresh", true) }
            } catch (e: MailException) {
                offline[id] = Event("status", id, online = false, code = e.code, message = e.message)
            }
        }
    }

    private suspend fun sources(v: View = view): kotlin.collections.List<Source> {
        if (v is View.Path) return listOf(Source(v.account, v.path))
        val role = (v as View.Role).role
        val active = config.accounts.filter { it.enabled }
        if (role == "inbox" || role == "flagged") return active.map { Source(it.id, "INBOX") }
        return active.mapNotNull { a ->
            val all = folders[a.id] ?: runCatching { api.ask<kotlin.collections.List<Folder>>("folders") { arg("account", a.id); arg("fresh", false) } }.getOrDefault(emptyList())
            (all.find { it.role == role } ?: all.find { role == "archive" && it.role == "all" })?.let { Source(a.id, it.path) }
        }
    }

    private fun query() = query(search, if (view == View.Role("flagged")) "flagged" else filter, config.settings.tags)

    /** Une recherche couvre tout le compte ; sur Gmail, « Tous les messages » suffit. */
    private fun everywhere() = config.accounts.filter { it.enabled && (view as? View.Path)?.account in setOf(null, it.id) }.flatMap { a ->
        val all = folders[a.id].orEmpty()
        (all.filter { it.role == "all" }.ifEmpty { all.filter { it.selectable && it.role !in setOf("trash", "junk", "drafts", "flagged") }.sortedBy { it.role == null }.take(40) })
            .map { Source(a.id, it.path) }
    }.ifEmpty { config.accounts.filter { it.enabled }.map { Source(it.id, "INBOX") } }

    fun refresh() {
        listing?.cancel()
        loading = true
        listError = ""
        listing = scope.launch {
            try {
                val q = query()
                val from = if (search.isBlank()) sources() else everywhere()
                // Affichage immédiat de ce qui est déjà connu, puis mise à jour par le serveur.
                if (rows.isEmpty() && q == Query()) {
                    val known = runCatching { api.ask<kotlin.collections.List<Row>?>("cached") { arg("sources", from) } }.getOrNull()
                    if (!known.isNullOrEmpty()) rows = known.take(PAGE)
                }
                val page: Page = api.ask("list") { arg("sources", from); arg("query", q); arg("limit", PAGE) }
                rows = page.rows
                next = page.next
                picked.retainAll(rows.map { it.ref }.toSet())
                listError = page.errors.joinToString("\n") { "${account(it.account)?.title} : ${it.message}" }
                // Repère des notifications : ce qui est affiché n'est plus nouveau.
                if (q == Query()) rows.filter { it.folder == "INBOX" }.groupBy { it.account }.forEach { (a, r) -> onTop(a, r.maxOf { it.uid }) }
            } catch (e: MailException) { listError = e.message ?: "" }
            loading = false
        }
    }

    fun more(limit: Int = PAGE) {
        val from = next ?: return
        if (loading) return
        loading = true
        listing = run(onError = { next = null; loading = false }) {
            val page: Page = api.ask("list") { arg("sources", emptyList<Source>()); arg("cursors", from); arg("query", query()); arg("limit", limit) }
            rows = (rows + page.rows).distinctBy { it.ref }
            next = page.rest
            if (page.errors.isNotEmpty()) listError = page.errors.joinToString("\n") { "${account(it.account)?.title} : ${it.message}" }
            loading = false
        }
    }

    /** Sélectionne toute la liste, y compris les messages pas encore chargés. */
    fun selectAll(): Job = scope.launch {
        val from = view to filter to search
        val known = HashSet<MsgRef>(picked)
        fun pick() { picked.addAll(rows.map { it.ref }.filter(known::add)) }
        pick()
        while (next != null && rows.size < MAX_PICKED) {
            more(200)
            listing?.join()
            // Sélection annulée, action lancée ou dossier changé entre-temps.
            if (picked.isEmpty() || from != view to filter to search) return@launch
            pick()
        }
        if (next != null) say(Notice("Les ${picked.size} messages les plus récents sont sélectionnés."))
    }

    private fun soon(key: String, f: () -> Unit) {
        later[key]?.cancel()
        later[key] = scope.launch { delay(600); f() }
    }

    fun onEvent(e: Event) {
        if (e.type == "problem") { say(Notice(e.message.orEmpty(), bad = true)); return }
        if (e.type == "status") { if (e.online) offline.remove(e.account) else offline[e.account] = e; return }
        soon(e.account) { loadFolders(e.account) }
        // Une liste déjà déroulée ou une sélection en cours n'est pas bousculée.
        if (rows.size <= PAGE) soon("list") { if (picked.isEmpty()) refresh() }
    }

    // ---- Actions ----

    fun mark(list: kotlin.collections.List<Row>, flag: String, on: Boolean, quiet: Boolean = false) {
        val refs = list.mapTo(LinkedHashSet()) { it.ref }
        val before = rows
        fun change(r: Row) = when {
            r.ref !in refs -> r
            flag == "seen" -> r.copy(seen = on)
            flag == "flagged" -> r.copy(flagged = on)
            else -> r.copy(tags = if (on) r.tags + flag else r.tags - flag)
        }
        rows = rows.map(::change)
        stack.replaceAll { if (it is Screen.Read) Screen.Read(change(it.row)) else it }
        picked.clear()
        run(onError = { rows = before }) {
            try { api.raw("mark") { arg("messages", refs.toList()); arg("flag", flag); arg("on", on) } }
            // Hors ligne, relire un mail gardé ne doit pas afficher d'erreur.
            catch (e: MailException) { if (!quiet) throw e; rows = before; return@run }
            list.map { it.account }.distinct().forEach { a -> soon(a) { loadFolders(a) } }
        }
    }

    private fun leave(list: kotlin.collections.List<Row>, done: String, plural: String = done + "s", act: suspend (kotlin.collections.List<MsgRef>) -> kotlin.collections.List<Moved>) {
        val refs = list.mapTo(LinkedHashSet()) { it.ref }
        if (refs.isEmpty()) return
        rows = rows.filter { it.ref !in refs }
        picked.clear()
        if ((stack.last() as? Screen.Read)?.row?.ref in refs) back()
        run(onError = ::refresh) {
            val moved = act(refs.toList())
            val text = if (refs.size > 1) "${refs.size} messages $plural" else "Message $done"
            if (moved.any { it.ids.isNotEmpty() }) say(Notice(text, action = "Annuler") { undo(moved) }, 7000) else say(Notice(text))
            list.map { it.account }.distinct().forEach { a -> soon(a) { loadFolders(a) } }
        }
        if (rows.size < 15) more()
    }

    fun undo(moved: kotlin.collections.List<Moved>) = run(onError = ::refresh) {
        val n: Int = api.ask("undo_move") { arg("moved", moved) }
        say(Notice(if (n > 1) "$n messages remis à leur place" else if (n == 1) "Message remis à sa place" else "Rien à remettre", bad = n == 0))
        refresh()
    }

    /** Met de côté ; le mail revient en réception à la date choisie. */
    fun snooze(list: kotlin.collections.List<Row>, at: Long) = leave(list, "mis de côté", "mis de côté") { m ->
        api.raw("snooze") { arg("messages", m); arg("at", at) }
        config = config.copy(later = api.ask<Config>("bootstrap").later)
        emptyList()
    }

    fun cancelLater(l: Later) = run {
        api.raw("cancel_later") { arg("id", l.id) }
        config = config.copy(later = config.later - l)
        say(Notice(if (l.kind == "send") "Envoi annulé, le message reste en brouillon" else "Message remis en réception"))
        refresh()
    }

    /** Rappels et envois arrivés à échéance pendant que l'application est ouverte. */
    suspend fun due() {
        if (config.later.isEmpty()) return
        val done: kotlin.collections.List<Due> = api.ask<kotlin.collections.List<Due>?>("run_due").orEmpty()
        if (done.isEmpty()) return
        config = config.copy(later = api.ask<Config>("bootstrap").later)
        for (d in done) say(Notice((d.error?.let { "Échec : $it " } ?: if (d.item.kind == "send") "Envoyé : " else "Rappel : ") + d.item.title, bad = d.error != null), 7000)
        refresh()
    }

    fun tag(id: String) = config.settings.tags.find { it.id == id } ?: Tag(id, id, "#808080")

    fun toRole(list: kotlin.collections.List<Row>, role: String) {
        val done = mapOf("archive" to "archivé", "junk" to "signalé", "inbox" to "remis en réception", "trash" to "supprimé")
        val name = done.getValue(role)
        leave(list, name, if (role == "inbox") name else name + "s") { m -> api.ask<kotlin.collections.List<Moved>?>("move_to_role") { arg("messages", m); arg("role", role) }.orEmpty() }
    }

    private fun isTrash(r: Row) = folders[r.account]?.find { it.path == r.folder }?.role == "trash"

    fun trash(list: kotlin.collections.List<Row>) {
        val gone = list.filter(::isTrash)
        if (gone.isEmpty()) return toRole(list, "trash")
        ask = Ask("Effacer définitivement ?", "Cette action ne peut pas être annulée.", "Effacer", danger = true) {
            leave(gone, "effacé") { m -> api.raw("purge") { arg("messages", m) }; emptyList() }
        }
    }

    fun moveTo(list: kotlin.collections.List<Row>, folder: Folder) = leave(list, "déplacé") { m -> api.ask<kotlin.collections.List<Moved>?>("move") { arg("messages", m); arg("folder", folder.path) }.orEmpty() }

    fun readAll(v: View, name: String) {
        ask = Ask("Tout marquer comme lu ?", "Tous les messages de « $name », même ceux qui ne sont pas affichés.", "Marquer comme lus") {
            run {
                val from = sources(v)
                val n: Int = api.ask("read_all") { arg("sources", from) }
                rows = rows.map { if (Source(it.account, it.folder) in from) it.copy(seen = true) else it }
                say(Notice(if (n > 1) "$n messages marqués comme lus" else if (n == 1) "Message marqué comme lu" else "Tout était déjà lu"))
                from.forEach { loadFolders(it.account) }
            }
        }
    }

    fun newFolder(account: String) {
        ask = Ask("Nouveau dossier", account(account)?.title.orEmpty(), "Créer", input = "") { name ->
            run { api.raw("create_folder") { arg("account", account); arg("name", name) }; loadFolders(account) }
        }
    }

    fun renameFolder(v: View.Path, name: String) {
        ask = Ask("Renommer le dossier", "", "Renommer", input = name) { new ->
            if (new != name) changeFolder(v) { api.raw("rename_folder") { arg("account", v.account); arg("path", v.path); arg("name", new) } }
        }
    }

    fun deleteFolder(v: View.Path, name: String) {
        ask = Ask("Supprimer « $name » ?", "Seul un dossier vide peut être supprimé.", "Supprimer", danger = true) {
            changeFolder(v) { api.raw("delete_folder") { arg("account", v.account); arg("path", v.path) } }
        }
    }

    /** Le dossier affiché change de nom ou disparaît : retour à la boîte de réception. */
    private fun changeFolder(v: View.Path, act: suspend () -> Unit) = run {
        act()
        if (view == v) go(View.Role("inbox"))
        loadFolders(v.account)
    }

    fun emptyFolder(v: View, name: String) {
        val role = roleOf(v) ?: return
        ask = Ask("Vider « $name » ?", "Tous les messages de ce dossier seront effacés définitivement.", "Vider", danger = true) {
            val ids = (v as? View.Path)?.let { listOf(it.account) } ?: config.accounts.filter { it.enabled }.map { it.id }
            run {
                ids.forEach { api.raw("empty") { arg("account", it); arg("role", role) } }
                refresh()
                ids.forEach(::loadFolders)
            }
        }
    }

    fun settings(change: (Settings) -> Settings) {
        val before = config
        config = config.copy(settings = change(config.settings))
        run(onError = { config = before }) { api.raw("set_settings") { arg("settings", config.settings) } }
    }

    fun rules(rules: kotlin.collections.List<Rule>) {
        val before = config
        config = config.copy(rules = rules)
        run(onError = { config = before }) { api.raw("set_rules") { arg("rules", rules) } }
    }

    // ---- Rédaction ----

    fun write(to: kotlin.collections.List<Person> = emptyList(), subject: String = "") {
        val a = (view as? View.Path)?.let { account(it.account) } ?: config.accounts.firstOrNull() ?: return open(Screen.AddAccount())
        open(Screen.Write(Draft(a.id, a.email, to, subject = subject), signature(a), sign = a.signatureHtml))
    }

    /** Dépose le message sur le serveur ; il partira à la date choisie. */
    fun schedule(w: Screen.Write, at: Long, onError: () -> Unit) = run(onError) {
        api.raw("schedule") { arg("draft", w.draft.copy(html = w.html)); arg("files", w.files.map { it.id }); arg("at", at) }
        back()
        if (w.files.isNotEmpty()) api.raw("release_files") { arg("ids", w.files.map { it.id }) }
        config = config.copy(later = api.ask<Config>("bootstrap").later)
        say(Notice("Départ prévu ${soonDate(at)}", action = "Voir") { open(Screen.Later) }, 6000)
    }

    /** Signature en texte simple, modifiable dans le message ; mise en forme, elle s'ajoute à la fin. */
    fun signature(a: Account) = if (a.signature.isBlank() || a.signatureHtml.isNotEmpty()) "" else "\n\n${a.signature}"

    /** L'envoi attend quelques secondes ; quitter l'application le déclenche aussitôt. */
    fun send(w: Screen.Write) {
        back()
        val secs = config.settings.undoSendSecs
        lateinit var job: Job
        val go: suspend () -> Unit = {
            pending = null
            sending = currentCoroutineContext()[Job]
            notice = null
            try {
                val warning: String? = api.ask<String?>("send") { arg("draft", w.draft.copy(html = w.html)); arg("files", w.files.map { it.id }) }
                api.raw("release_files") { arg("ids", w.files.map { it.id }) }
                say(Notice(warning ?: "Message envoyé", bad = warning != null))
            } catch (e: MailException) {
                // Copie dans les brouillons : Android peut fermer l'application avant qu'on y revienne.
                val kept = runCatching { api.ask<MsgRef>("save_draft") { arg("draft", w.draft.copy(html = w.html)); arg("files", w.files.map { it.id }) } }.getOrNull()
                val again = if (kept == null) w else w.copy(draft = w.draft.copy(draft = kept))
                say(Notice("Non envoyé. ${e.message}${if (kept == null) "" else " Une copie est dans vos brouillons."}", bad = true, action = "Rouvrir") { open(again) }, 60_000)
            }
        }
        job = scope.launch { delay(secs * 1000L); go() }
        pending = job to go
        if (secs > 0) say(Notice("Envoi en cours…", action = "Annuler") { job.cancel(); pending = null; open(w) }, secs * 1000L)
    }

    fun flush() {
        val (job, go) = pending ?: return
        pending = null
        job.cancel()
        sending = scope.launch { go() }
    }
}

/** Travail facultatif : son échec est confié à `onError`, qui peut l'ignorer. */
fun CoroutineScope.launchQuietly(onError: (String) -> Unit, f: suspend () -> Unit): Job = launch {
    try { f() } catch (e: CancellationException) { throw e } catch (e: Exception) { onError(e.message ?: "Erreur inconnue") }
}

/** Attend le premier chargement des comptes (ouverture depuis un lien « mailto: »). */
fun CoroutineScope.launchWhenReady(s: State, f: () -> Unit): Job = launch { snapshotFlow { s.ready }.first { it }; f() }
