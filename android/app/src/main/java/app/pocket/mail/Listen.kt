package app.pocket.mail

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.provider.Settings
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Notifications immédiates : garde les connexions aux boîtes ouvertes, application fermée.
 * Aucun serveur intermédiaire. Android impose une notification
 * pendant ce temps, que seul l'utilisateur peut masquer.
 */
class Listen : Service() {
    private val app get() = application as App
    private var work: Job? = null

    /** Nouveau réseau : les connexions d'avant sont mortes, et des messages ont pu arriver entre-temps. */
    private val network = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            app.scope.launch {
                work?.cancel()
                work = launch {
                    delay(1500)
                    runCatching { app.api.raw("reset"); app.check() }
                }
            }
        }
    }

    override fun onBind(i: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        app.listening = true
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(network)
    }

    override fun onStartCommand(i: Intent?, flags: Int, id: Int): Int {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val n = Notification.Builder(this, App.WATCH).setSmallIcon(R.drawable.ic_notify).setColor(getColor(R.color.brand))
            .setContentTitle("Notifications immédiates").setContentText("Vous pouvez masquer ce message.").setContentIntent(open).setShowWhen(false)
            .addAction(Notification.Action.Builder(null, "Masquer", PendingIntent.getActivity(this, 1, hiding(this), PendingIntent.FLAG_IMMUTABLE)).build()).build()
        // Refusé depuis l'arrière-plan dans certains cas : la relève périodique continue seule.
        val shown = runCatching {
            if (Build.VERSION.SDK_INT >= 34) startForeground(2, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE) else startForeground(2, n)
        }.isSuccess
        if (!shown) { stopSelf(); return START_NOT_STICKY }
        return START_STICKY
    }

    override fun onDestroy() {
        super.onDestroy()
        app.listening = false
        work?.cancel()
        getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(network)
        if (!app.visible) app.scope.launch { runCatching { app.api.raw("watch") { arg("on", false) } } }
    }

    companion object {
        /** Démarre ou arrête le service selon les réglages. */
        fun follow(context: Context, config: Config) {
            val on = config.settings.run { notifications && !saveBattery } && config.accounts.any { it.enabled }
            // Déjà lancé : le relancer ferait revenir la notification que l'utilisateur a balayée.
            if (on && (context.applicationContext as? App)?.listening == true) return
            val i = Intent(context, Listen::class.java)
            runCatching { if (on) context.startForegroundService(i) else context.stopService(i) }
        }

        /** Page d'Android où couper cette notification, et elle seule. Le service continue sans elle. */
        fun hiding(context: Context) = Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            .putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName).putExtra(Settings.EXTRA_CHANNEL_ID, App.WATCH)

        fun hidden(context: Context) =
            context.getSystemService(NotificationManager::class.java).getNotificationChannel(App.WATCH)?.importance == NotificationManager.IMPORTANCE_NONE

        /** Une seule demande d'office ; ensuite, seulement si l'utilisateur revient sur ce réglage. */
        fun askBatteryOnce(context: Context) {
            val prefs = context.getSharedPreferences("asked", Context.MODE_PRIVATE)
            if (prefs.getBoolean("battery", false)) return
            prefs.edit().putBoolean("battery", true).apply()
            askBattery(context)
        }

        /** Sans cette exception, Android coupe le réseau quand le téléphone reste immobile. */
        fun askBattery(context: Context) {
            if (context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)) return
            runCatching { context.startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${context.packageName}"))) }
        }
    }
}

/** Redémarrage du téléphone ou mise à jour de l'application : la surveillance reprend. */
class Restart : BroadcastReceiver() {
    override fun onReceive(context: Context, i: Intent) {
        if (i.action != Intent.ACTION_BOOT_COMPLETED && i.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        val app = context.applicationContext as App
        val done = goAsync()
        app.scope.launch { try { runCatching { Listen.follow(app, app.api.ask("bootstrap")) } } finally { done.finish() } }
    }
}
