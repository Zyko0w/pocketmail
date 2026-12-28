package app.pocket.mail

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.app.Notification
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.IBinder
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

class App : Application() {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val tops by lazy { getSharedPreferences("tops", Context.MODE_PRIVATE) }
    var visible = false
    /** Le service des notifications immédiates tourne. */
    var listening = false
    private var redraw: Job? = null
    val api = Api { cmd, args, blob -> engine.call(cmd, args, blob) }
    val state by lazy { State(api, scope, ::remember) }

    /** Le cœur démarre au premier appel, hors du fil principal. */
    private val engine: Engine by lazy {
        Core.open(this, Host(this) { text ->
            val e = json.decodeFromString<Event>(text)
            scope.launch { if (visible || e.type == "status") state.onEvent(e) else runCatching { unseen(e) } }
        })
        Engine(Core::call)
    }

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannels(
            listOf(
                NotificationChannel(CHANNEL, "Nouveaux messages", NotificationManager.IMPORTANCE_DEFAULT),
                NotificationChannel(QUIET, "Travail en cours", NotificationManager.IMPORTANCE_LOW),
                NotificationChannel(WATCH, "Surveillance des boîtes", NotificationManager.IMPORTANCE_MIN),
            ),
        )
        val job = JobInfo.Builder(1, ComponentName(this, CheckMail::class.java))
            .setPeriodic(15 * 60_000L).setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY).setPersisted(true).build()
        val jobs = getSystemService(JobScheduler::class.java)
        if (jobs.getPendingJob(1) == null) jobs.schedule(job)
    }

    private fun remember(account: String, uid: Long) = tops.edit().putLong(account, uid).apply()

    /** Relève en arrière-plan : une connexion brève par compte, puis plus rien. */
    suspend fun check() {
        val config: Config = api.ask("bootstrap")
        // Échéances passées : la relève périodique peut les servir avec un quart d'heure de retard.
        if (config.later.isNotEmpty()) runCatching {
            for (d in api.ask<List<Due>>("run_due")) {
                val a = config.accounts.find { it.id == d.item.account } ?: continue
                if (d.error != null) tell(d.item.id.hashCode(), a, if (d.item.kind == "send") "Envoi programmé impossible" else "Rappel impossible", "${d.item.title}. ${d.error}", null)
                else if (d.row != null) tell(d.item.id.hashCode(), a, "Rappel", d.row.title, d.row)
            }
        }
        for (a in config.accounts.filter { it.enabled && !it.needsAuth }) runCatching {
            if (!tops.contains(a.id)) {
                val page: Page = api.ask("list") { arg("sources", listOf(Source(a.id, "INBOX"))); arg("limit", 1) }
                remember(a.id, page.rows.maxOfOrNull { it.uid } ?: 0)
                return@runCatching
            }
            // Un numéro ne vaut que pour une version de la boîte, gardée à côté.
            val version = "${a.id}/version"
            val fresh = mutableListOf<Row>()
            do {
                val new: Arrivals = api.ask("arrivals") { arg("account", a.id); arg("after", tops.getLong(a.id, 0)); arg("validity", tops.getLong(version, 0)) }
                tops.edit().putLong(a.id, new.top).putLong(version, new.validity).apply()
                fresh += new.rows.filter { !it.seen }
                if (config.settings.notifications && !visible && new.rows.isNotEmpty()) notify(a, fresh)
            } while (new.more)
        }
        if (MailWidget.used(this)) runCatching { widget(config) }
        // Des connexions neuves à chaque relève : le réseau mobile en coupe parfois sans prévenir.
        if (!visible) if (listening) api.raw("watch") { arg("on", true) } else api.raw("reset")
    }

    /** Événement reçu application fermée, par le service des notifications immédiates. */
    private suspend fun unseen(e: Event) {
        if (e.type != "arrived" && e.type != "changed") return
        val config: Config = api.ask("bootstrap")
        val a = config.accounts.find { it.id == e.account } ?: return
        if (e.rows.isNotEmpty()) {
            remember(a.id, maxOf(tops.getLong(a.id, 0), e.rows.maxOf { it.uid }))
            if (config.settings.notifications) notify(a, e.rows)
        }
        if (!MailWidget.used(this)) return
        redraw?.cancel()
        redraw = scope.launch { delay(3000); runCatching { widget(config) } }
    }

    /** Remet à jour la liste connue, puis le widget qui s'en sert. */
    private suspend fun widget(config: Config) {
        val from = config.accounts.filter { it.enabled && !it.needsAuth }.map { Source(it.id, "INBOX") }
        if (from.isNotEmpty()) api.raw("list") { arg("sources", from); arg("limit", 40) }
        MailWidget.refresh(this)
    }

    private fun notify(a: Account, rows: List<Row>) {
        if (rows.isEmpty()) return
        if (rows.size == 1) return tell(a.id.hashCode(), a, rows[0].from.who, rows[0].title, rows[0])
        val open = opening(a.id.hashCode(), null)
        val style = Notification.InboxStyle().setSummaryText(a.title)
        rows.take(6).forEach { style.addLine("${it.from.who} : ${it.title}") }
        val n = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notify).setColor(getColor(R.color.brand))
            .setContentTitle("${rows.size} nouveaux messages")
            .setContentText(rows.take(3).joinToString { it.from.who })
            .setStyle(style).setContentIntent(open).setAutoCancel(true).setNumber(rows.size)
            // Écran verrouillé : ni expéditeur ni objet.
            .setVisibility(Notification.VISIBILITY_PRIVATE).build()
        getSystemService(NotificationManager::class.java).notify(a.id.hashCode(), n)
    }

    /** Toucher la notification ouvre ce message, sinon la liste. */
    private fun opening(id: Int, row: Row?): PendingIntent {
        val i = Intent(this, MainActivity::class.java)
        if (row != null) i.putExtras(ticket(this, row))
        return PendingIntent.getActivity(this, id, i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private fun tell(id: Int, a: Account, title: String, text: String, row: Row?) {
        val n = Notification.Builder(this, CHANNEL).setSmallIcon(R.drawable.ic_notify).setColor(getColor(R.color.brand))
            .setContentTitle(title).setContentText(text).setSubText(a.title).setContentIntent(opening(id, row)).setAutoCancel(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE).build()
        getSystemService(NotificationManager::class.java).notify(id, n)
    }

    companion object {
        private const val OPEN = "message"
        private const val SEAL = "seal"

        /** Secret propre à cette installation. */
        @Synchronized
        private fun seal(context: Context): String {
            val prefs = context.getSharedPreferences("seal", Context.MODE_PRIVATE)
            return prefs.getString(SEAL, null) ?: java.util.UUID.randomUUID().toString().also { prefs.edit().putString(SEAL, it).commit() }
        }

        /** Message à ouvrir, glissé dans nos notifications et notre widget. */
        fun ticket(context: Context, row: Row) = Bundle().apply { putString(OPEN, json.encodeToString(row)); putString(SEAL, seal(context)) }

        /**
         * L'activité est ouverte à toutes les applications (liens « mailto: ») : sans le secret, l'une d'elles
         * pourrait faire afficher un expéditeur et un objet de son invention.
         */
        fun redeem(context: Context, i: Intent): Row? {
            val text = i.getStringExtra(OPEN) ?: return null
            val ok = i.getStringExtra(SEAL) == seal(context)
            i.removeExtra(OPEN); i.removeExtra(SEAL)
            return if (ok) runCatching { json.decodeFromString<Row>(text) }.getOrNull() else null
        }
        private const val CHANNEL = "mails"
        const val QUIET = "work"
        const val WATCH = "watch"
    }
}

class CheckMail : JobService() {
    private var work: Job? = null

    override fun onStartJob(p: JobParameters): Boolean {
        val app = application as App
        work = app.scope.launch {
            runCatching { app.check() }
            jobFinished(p, false)
        }
        return true
    }

    override fun onStopJob(p: JobParameters): Boolean { work?.cancel(); return true }
}

/**
 * Service bref avec notification : sans lui, Android peut geler l'application pendant une connexion
 * dans le navigateur ou la fin d'un envoi.
 */
class Hold : Service() {
    override fun onBind(i: Intent?): IBinder? = null

    override fun onStartCommand(i: Intent?, flags: Int, id: Int): Int {
        val text = i?.getStringExtra("text")
        if (text == null) { stopSelf(); return START_NOT_STICKY }
        val n = Notification.Builder(this, App.QUIET).setSmallIcon(R.drawable.ic_notify).setColor(getColor(R.color.brand)).setContentTitle(text).build()
        // Refusé si l'application n'est déjà plus visible : le travail continue alors sans garantie.
        runCatching { startForeground(1, n) }.onFailure { stopSelf() }
        return START_NOT_STICKY
    }

    override fun onTimeout(id: Int) = stopSelf()

    companion object {
        suspend fun <T> during(context: Context, text: String, f: suspend () -> T): T {
            val service = Intent(context, Hold::class.java).putExtra("text", text)
            runCatching { context.startService(service) }
            try { return f() } finally { context.stopService(service) }
        }
    }
}
