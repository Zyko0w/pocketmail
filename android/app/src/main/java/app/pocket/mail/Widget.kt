package app.pocket.mail

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.widget.RemoteViews
import android.widget.RemoteViewsService
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.encodeToString

private const val MAX = 25

/** Widget de l'écran d'accueil : les derniers messages non lus de toutes les boîtes. */
class MailWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        for (id in ids) manager.updateAppWidget(id, frame(context, id))
    }

    private fun frame(context: Context, id: Int): RemoteViews {
        val app = Intent(context, MainActivity::class.java)
        val fixed = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        // Chaque ligne y ajoute son message : cette intention doit rester modifiable.
        val open = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT else PendingIntent.FLAG_UPDATE_CURRENT
        return RemoteViews(context.packageName, R.layout.widget).apply {
            setRemoteAdapter(R.id.list, Intent(context, WidgetRows::class.java).setData(Uri.parse("widget:$id")))
            setEmptyView(R.id.list, R.id.empty)
            setOnClickPendingIntent(R.id.title, PendingIntent.getActivity(context, 10, app, fixed))
            setOnClickPendingIntent(R.id.empty, PendingIntent.getActivity(context, 10, app, fixed))
            setOnClickPendingIntent(R.id.write, PendingIntent.getActivity(context, 11, Intent(app).setAction(Intent.ACTION_SENDTO).setData(Uri.parse("mailto:")), fixed))
            setPendingIntentTemplate(R.id.list, PendingIntent.getActivity(context, 12, Intent(app).setAction("widget"), open))
        }
    }

    companion object {
        private fun ids(context: Context) = AppWidgetManager.getInstance(context).getAppWidgetIds(ComponentName(context, MailWidget::class.java))
        fun used(context: Context) = ids(context).isNotEmpty()
        fun refresh(context: Context) { ids(context).takeIf { it.isNotEmpty() }?.let { AppWidgetManager.getInstance(context).notifyAppWidgetViewDataChanged(it, R.id.list) } }

        fun offer(context: Context) = AppWidgetManager.getInstance(context).run { isRequestPinAppWidgetSupported && requestPinAppWidget(ComponentName(context, MailWidget::class.java), null, null) }

        /** Derniers messages connus, sans réseau ; il n'est sollicité que si l'appareil ne garde rien. */
        suspend fun unread(api: Api): Pair<Config, List<Row>> {
            val config: Config = api.ask("bootstrap")
            val from = config.accounts.filter { it.enabled }.map { Source(it.id, "INBOX") }
            if (from.isEmpty()) return config to emptyList()
            val known = runCatching { api.ask<List<Row>?>("cached") { arg("sources", from) } }.getOrNull().orEmpty()
            val rows = known.ifEmpty { api.ask<Page>("list") { arg("sources", from); arg("limit", MAX) }.rows }
            return config to rows.filter { !it.seen }.take(MAX)
        }
    }
}

class WidgetRows : RemoteViewsService() {
    override fun onGetViewFactory(i: Intent): RemoteViewsFactory = Rows(applicationContext, (application as App).api)
}

class Rows(private val context: Context, private val api: Api) : RemoteViewsService.RemoteViewsFactory {
    private var config = Config()
    private var rows = emptyList<Row>()

    /** Appelé hors du fil principal ; en cas d'échec, l'affichage précédent reste. */
    override fun onDataSetChanged() { runCatching { runBlocking { MailWidget.unread(api) } }.onSuccess { (c, r) -> config = c; rows = r } }

    override fun getViewAt(i: Int): RemoteViews? {
        val r = rows.getOrNull(i) ?: return null
        return RemoteViews(context.packageName, R.layout.widget_row).apply {
            setTextViewText(R.id.who, r.from.who)
            setTextViewText(R.id.date, shortDate(r.date))
            setTextViewText(R.id.subject, r.title)
            val color = runCatching { android.graphics.Color.parseColor(config.accounts.find { it.id == r.account }?.color) }.getOrDefault(context.getColor(R.color.brand))
            setInt(R.id.bar, "setColorFilter", color)
            setOnClickFillInIntent(R.id.row, Intent().putExtra(App.OPEN, json.encodeToString(r)))
        }
    }

    override fun onCreate() = Unit
    override fun onDestroy() = Unit
    override fun getCount() = rows.size
    override fun getLoadingView(): RemoteViews? = null
    override fun getViewTypeCount() = 1
    override fun getItemId(i: Int) = rows.getOrNull(i)?.run { account.hashCode() * 31L + uid } ?: 0
    override fun hasStableIds() = true
}
