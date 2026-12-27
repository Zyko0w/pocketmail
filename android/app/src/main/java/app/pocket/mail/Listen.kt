package app.pocket.mail

import android.app.Notification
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
import android.provider.Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Notifications immédiates (option) : garde les connexions aux boîtes ouvertes, application fermée.
 * Aucun serveur intermédiaire. Android impose une notification visible pendant ce temps.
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
            .setContentTitle("Notifications immédiates").setContentText("Pocket Mail surveille vos boîtes.").setContentIntent(open).setShowWhen(false).build()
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
            val on = config.settings.run { notifications && instant } && config.accounts.any { it.enabled }
            val i = Intent(context, Listen::class.java)
            runCatching { if (on) context.startForegroundService(i) else context.stopService(i) }
        }

        /** Sans cette exception, Android coupe le réseau quand le téléphone reste immobile. */
        fun askBattery(context: Context) {
            if (context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)) return
            runCatching { context.startActivity(Intent(ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${context.packageName}"))) }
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
