package app.pocket.mail

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.KSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.serializer

/** Erreur renvoyée par le cœur, avec un message déjà rédigé pour l'utilisateur. */
class MailException(val code: String, message: String) : Exception(message)

/** Le cœur Rust, commun avec l'application Windows. */
fun interface Engine {
    fun call(cmd: String, args: ByteArray, blob: ByteArray): ByteArray
}

object Core {
    init { System.loadLibrary("pocketmail") }

    @JvmStatic private external fun start(context: Any, config: String, host: Host): ByteArray

    @JvmStatic external fun call(cmd: String, args: ByteArray, blob: ByteArray): ByteArray

    fun open(context: Context, host: Host, config: File = File(context.noBackupFilesDir, "config.json")) {
        unpack(start(context.applicationContext, config.path, host))
    }
}

val json = Json { ignoreUnknownKeys = true; encodeDefaults = true; explicitNulls = false }

private const val ERROR: Byte = 2

fun unpack(reply: ByteArray): ByteArray {
    val body = reply.copyOfRange(1, reply.size)
    if (reply[0] != ERROR) return body
    val f = json.decodeFromString<Failure>(body.decodeToString())
    throw MailException(f.code, f.message)
}

/** Appels typés. Chaque appel bloque un fil d'arrière-plan, jamais l'interface. */
class Api(private val engine: Engine) {
    suspend fun raw(cmd: String, blob: ByteArray = ByteArray(0), args: JsonObjectBuilder.() -> Unit = {}): ByteArray =
        withContext(Dispatchers.IO) { unpack(engine.call(cmd, buildJsonObject(args).toString().encodeToByteArray(), blob)) }

    suspend fun <T> get(type: KSerializer<T>, cmd: String, blob: ByteArray = ByteArray(0), args: JsonObjectBuilder.() -> Unit = {}): T =
        json.decodeFromString(type, raw(cmd, blob, args).decodeToString())

    suspend inline fun <reified T> ask(cmd: String, blob: ByteArray = ByteArray(0), noinline args: JsonObjectBuilder.() -> Unit = {}): T =
        get(serializer<T>(), cmd, blob, args)
}

inline fun <reified T> JsonObjectBuilder.arg(name: String, value: T) {
    put(name, json.encodeToJsonElement(serializer<T>(), value))
}

/** Services rendus au cœur : coffre, navigateur, événements. Appelé depuis des fils de Rust. */
class Host(private val context: Context, private val vault: Secrets = Vault(context), private val onEvent: (String) -> Unit) {
    @Suppress("unused")
    fun ask(what: String, a: String, b: String): String? {
        when (what) {
            "get" -> return vault.get(a)
            "set" -> vault.set(a, b)
            "delete" -> vault.delete(a)
            "open" -> context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(a)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            "event" -> onEvent(a)
            "roots" -> return roots()
        }
        return null
    }
}

/** Autorités de certification du téléphone, une par ligne en base64. Celles que l'utilisateur a retirées n'y sont pas. */
fun roots(name: String = "AndroidCAStore"): String? = runCatching {
    val store = KeyStore.getInstance(name).apply { load(null) }
    store.aliases().asSequence().mapNotNull { store.getCertificate(it) }.joinToString("\n") { java.util.Base64.getEncoder().encodeToString(it.encoded) }
}.getOrNull()

interface Secrets {
    fun get(name: String): String?
    fun set(name: String, value: String)
    fun delete(name: String)
}

/** Mots de passe chiffrés en AES-GCM par une clé qui ne quitte jamais la puce de sécurité. */
class Vault(context: Context) : Secrets {
    private val prefs = context.getSharedPreferences("vault", Context.MODE_PRIVATE)

    @Synchronized
    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val spec = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply { init(spec) }.generateKey()
    }

    override fun set(name: String, value: String) {
        val c = Cipher.getInstance(MODE).apply { init(Cipher.ENCRYPT_MODE, key()); updateAAD(name.encodeToByteArray()) }
        val sealed = c.iv + c.doFinal(value.encodeToByteArray())
        check(prefs.edit().putString(name, Base64.encodeToString(sealed, Base64.NO_WRAP)).commit()) { "écriture impossible" }
    }

    override fun get(name: String): String? {
        val sealed = Base64.decode(prefs.getString(name, null) ?: return null, Base64.NO_WRAP)
        val c = Cipher.getInstance(MODE)
        c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, sealed, 0, IV))
        c.updateAAD(name.encodeToByteArray())
        return c.doFinal(sealed, IV, sealed.size - IV).decodeToString()
    }

    override fun delete(name: String) { prefs.edit().remove(name).commit() }

    private companion object {
        const val ALIAS = "pocketmail"
        const val MODE = "AES/GCM/NoPadding"
        const val IV = 12
    }
}
