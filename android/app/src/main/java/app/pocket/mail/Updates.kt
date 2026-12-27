package app.pocket.mail

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable

@Serializable data class Package(val url: String, val sha256: String)
@Serializable data class Update(val version: String, val notes: String = "", val `package`: Package)

/** Cherche une version plus récente et la propose ; rien ne s'installe sans accord. */
fun State.offerUpdate(context: Context, asked: Boolean = false) {
    if (!asked && !config.settings.checkUpdates) return
    scope.launchQuietly(if (asked) { e -> say(Notice(e, bad = true)) } else { _ -> }) {
        val u: Update? = api.ask<Update?>("check_update") { arg("current", BuildConfig.VERSION_NAME) }
        if (u == null) { if (asked) say(Notice("Pocket Mail est à jour.")) } else {
            ask = Ask("Version ${u.version} disponible", u.notes.ifBlank { "Une nouvelle version de Pocket Mail est prête." }, "Mettre à jour") {
                say(Notice("Téléchargement de la mise à jour…"), 60_000)
                run { install(context, api.raw("download_update") { arg("package", u.`package`) }) }
            }
        }
    }
}

/** Confie l'APK à Android, qui vérifie sa signature et demande confirmation. */
private suspend fun install(context: Context, apk: ByteArray) = withContext(Dispatchers.IO) {
    val installer = context.packageManager.packageInstaller
    val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply { setAppPackageName(context.packageName) }
    val id = installer.createSession(params)
    installer.openSession(id).use { s ->
        s.openWrite("apk", 0, apk.size.toLong()).use { out -> out.write(apk); s.fsync(out) }
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
        s.commit(PendingIntent.getBroadcast(context, id, Intent(context, UpdateStatus::class.java), flags).intentSender)
    }
}

/** Réponse d'Android à la demande d'installation. Récepteur interne, fermé aux autres applications. */
class UpdateStatus : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val state = (context.applicationContext as App).state
        when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                @Suppress("DEPRECATION")
                val confirm = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT) ?: return
                context.startActivity(confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            }
            PackageInstaller.STATUS_SUCCESS, PackageInstaller.STATUS_FAILURE_ABORTED -> state.notice = null
            PackageInstaller.STATUS_FAILURE_CONFLICT, PackageInstaller.STATUS_FAILURE_INCOMPATIBLE ->
                state.say(Notice("Cette version porte une autre signature. Exportez vos comptes, désinstallez Pocket Mail, puis installez la nouvelle version.", bad = true), 20_000)
            else -> state.say(Notice("Mise à jour impossible. ${intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE).orEmpty()}", bad = true))
        }
    }
}
