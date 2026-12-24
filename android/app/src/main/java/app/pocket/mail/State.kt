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
    data class Write(val draft: Draft, val body: String = "", val quote: String = "", val files: kotlin.collections.List<Picked> = emptyList()) : Screen
    data class AddAccount(val existing: Account? = null) : Screen
    data object Settings : Screen
}

data class Picked(val id: String, val name: String, val size: Long)
data class Notice(val text: String, val bad: Boolean = false, val action: String? = null, val run: () -> Unit = {})
data class Ask(val title: String, val text: String, val ok: String, val danger: Boolean = false, val run: () -> Unit)

private const val PAGE = 50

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
    val role get() = when (val v = view) {
        is View.Role -> v.role
        is View.Path -> folders[v.account]?.find { it.path == v.path }?.role
    }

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

    fun loadFolders(id: String) {
        scope.launch {
            try {
                folders[id] = api.ask("folders") { arg("account", id); arg("fresh", true) }
            } catch (e: MailException) {
                offline[id] = Event("status", id, online = false, code = e.code, message = e.message)
            }
        }
    }

    private suspend fun sources(): kotlin.collections.List<Source> {
        val v = view
        if (v is View.Path) return listOf(Source(v.account, v.path))
        val role = (v as View.Role).role
        val active = config.accounts.filter { it.enabled }
        if (role == "inbox" || role == "flagged") return active.map { Source(it.id, "INBOX") }
        return active.mapNotNull { a ->
            val all = folders[a.id] ?: runCatching { api.ask<kotlin.collections.List<Folder>>("folders") { arg("account", a.id); arg("fresh", false) } }.getOrDefault(emptyList())
            (all.find { it.role == role } ?: all.find { role == "archive" && it.role == "all" })?.let { Source(a.id, it.path) }
        }
    }

    private fun query() = query(search, if (view == View.Role("flagged")) "flagged" else filter)

    fun refresh() {
        listing?.cancel()
        loading = true
        listError = ""
        listing = scope.launch {
            try {
                val from = sources()
                val q = query()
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

    fun more() {
        val from = next ?: return
        if (loading) return
        loading = true
        listing = run(onError = { next = null; loading = false }) {
            val page: Page = api.ask("list") { arg("sources", emptyList<Source>()); arg("cursors", from); arg("query", query()); arg("limit", PAGE) }
            rows = (rows + page.rows).distinctBy { it.ref }
            next = if (page.errors.isEmpty()) page.next else null
            loading = false
        }
    }

    private fun soon(key: String, f: () -> Unit) {
        later[key]?.cancel()
        later[key] = scope.launch { delay(600); f() }
    }

    fun onEvent(e: Event) {
        if (e.type == "status") { if (e.online) offline.remove(e.account) else offline[e.account] = e; return }
        soon(e.account) { loadFolders(e.account) }
        // Une liste déjà déroulée ou une sélection en cours n'est pas bousculée.
        if (rows.size <= PAGE && picked.isEmpty()) soon("list") { refresh() }
    }

    // ---- Actions ----

    fun mark(list: kotlin.collections.List<Row>, flag: String, on: Boolean) {
        val refs = list.map { it.ref }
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
            api.raw("mark") { arg("messages", refs); arg("flag", flag); arg("on", on) }
            list.map { it.account }.distinct().forEach { a -> soon(a) { loadFolders(a) } }
        }
    }

    private fun leave(list: kotlin.collections.List<Row>, done: String, act: suspend (kotlin.collections.List<MsgRef>) -> Unit) {
        val refs = list.map { it.ref }
        if (refs.isEmpty()) return
        rows = rows.filter { it.ref !in refs }
        picked.clear()
        if ((stack.last() as? Screen.Read)?.row?.ref in refs) back()
        run(onError = ::refresh) {
            act(refs)
            say(Notice(if (refs.size > 1) "${refs.size} messages ${done}s" else "Message $done"))
            list.map { it.account }.distinct().forEach { a -> soon(a) { loadFolders(a) } }
        }
        if (rows.size < 15) more()
    }

    fun toRole(list: kotlin.collections.List<Row>, role: String) {
        val done = mapOf("archive" to "archivé", "junk" to "signalé", "inbox" to "remis en réception", "trash" to "supprimé")
        leave(list, done.getValue(role)) { m -> api.raw("move_to_role") { arg("messages", m); arg("role", role) } }
    }

    private fun isTrash(r: Row) = folders[r.account]?.find { it.path == r.folder }?.role == "trash"

    fun trash(list: kotlin.collections.List<Row>) {
        val gone = list.filter(::isTrash)
        if (gone.isEmpty()) return toRole(list, "trash")
        ask = Ask("Effacer définitivement ?", "Cette action ne peut pas être annulée.", "Effacer", danger = true) {
            leave(gone, "effacé") { m -> api.raw("purge") { arg("messages", m) } }
        }
    }

    fun moveTo(list: kotlin.collections.List<Row>, folder: Folder) = leave(list, "déplacé") { m -> api.raw("move") { arg("messages", m); arg("folder", folder.path) } }

    fun emptyFolder(role: String) {
        ask = Ask("Vider « $title » ?", "Tous les messages de ce dossier seront effacés définitivement.", "Vider", danger = true) {
            val ids = (view as? View.Path)?.let { listOf(it.account) } ?: config.accounts.filter { it.enabled }.map { it.id }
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
        open(Screen.Write(Draft(a.id, a.email, to, subject = subject), signature(a)))
    }

    fun signature(a: Account) = if (a.signature.isBlank()) "" else "\n\n${a.signature}"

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
                val warning: String? = api.ask<String?>("send") { arg("draft", w.draft.copy(html = paragraphs(w.body) + w.quote)); arg("files", w.files.map { it.id }) }
                api.raw("release_files") { arg("ids", w.files.map { it.id }) }
                say(Notice(warning ?: "Message envoyé", bad = warning != null))
            } catch (e: MailException) {
                say(Notice("Non envoyé. ${e.message}", bad = true, action = "Rouvrir") { open(w) }, 60_000)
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

/** Attend le premier chargement des comptes (ouverture depuis un lien « mailto: »). */
fun CoroutineScope.launchWhenReady(s: State, f: () -> Unit): Job = launch { snapshotFlow { s.ready }.first { it }; f() }
