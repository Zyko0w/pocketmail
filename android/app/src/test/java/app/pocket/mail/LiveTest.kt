package app.pocket.mail

import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config as Robo
import org.robolectric.shadows.ShadowLooper

/** Kotlin, JNI et cœur Rust réels, face à Dovecot. Lancé si `POCKETMAIL_LIVE=1` (voir core/tests/dovecot.sh). */
@RunWith(RobolectricTestRunner::class)
@Robo(sdk = [36], application = android.app.Application::class)
class LiveTest {
    @get:Rule val tmp = TemporaryFolder()

    private class Memory : Secrets {
        val map = java.util.concurrent.ConcurrentHashMap<String, String>()
        override fun get(name: String) = map[name]
        override fun set(name: String, value: String) { map[name] = value }
        override fun delete(name: String) { map.remove(name) }
    }

    private val outbox = CopyOnWriteArrayList<String>()
    private fun smtp(): Int {
        val l = ServerSocket(0)
        thread(isDaemon = true) {
            while (true) l.accept().let { c ->
                thread(isDaemon = true) {
                    val r = c.getInputStream().bufferedReader(); val w = c.getOutputStream()
                    fun say(t: String) { w.write("$t\r\n".toByteArray()); w.flush() }
                    say("220 test")
                    while (true) {
                        val line = r.readLine()?.uppercase() ?: break
                        when {
                            line.startsWith("EHLO") -> say("250-test\r\n250 AUTH PLAIN LOGIN")
                            line.startsWith("AUTH") -> say("235 ok")
                            line.startsWith("DATA") -> { say("354 go"); outbox += generateSequence { r.readLine() }.takeWhile { it != "." }.joinToString("\n"); say("250 ok") }
                            else -> say("250 ok")
                        }
                    }
                }
            }
        }
        return l.localPort
    }

    /** Dépose un message par une autre connexion, comme le ferait le serveur de réception. */
    private fun deliver(subject: String) = java.net.Socket("127.0.0.1", 11143).use { c ->
        val lines = c.getInputStream().bufferedReader()
        fun say(t: String) { c.getOutputStream().apply { write(t.toByteArray()); flush() } }
        fun await(start: String) { while (true) { val l = checkNotNull(lines.readLine()); if (l.startsWith(start)) return } }
        val raw = "From: Zoe <zoe@x.fr>\r\nTo: bob@test.fr\r\nSubject: $subject\r\nMessage-ID: <${System.nanoTime()}@x.fr>\r\n\r\ncorps\r\n"
        say("a LOGIN bob@test.fr secret-b\r\n"); await("a OK")
        say("b APPEND INBOX {${raw.length}}\r\n"); await("+")
        say("$raw\r\n"); await("b OK")
    }

    private fun until(what: () -> Boolean) {
        val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(20)
        while (!what()) { check(System.nanoTime() < end) { "délai dépassé" }; ShadowLooper.idleMainLooper(); Thread.sleep(10) }
    }

    @Test fun parcoursComplet() {
        assumeTrue(System.getenv("POCKETMAIL_LIVE") != null)
        val vault = Memory()
        val events = CopyOnWriteArrayList<Event>()
        val config = tmp.newFile("config.json").apply { delete() }
        Core.open(RuntimeEnvironment.getApplication(), Host(RuntimeEnvironment.getApplication(), vault) { events += json.decodeFromString<Event>(it) }, config)
        val api = Api(Core::call)
        val port = smtp()
        val bob = Account(email = "bob@test.fr", name = "Bob", username = "bob@test.fr", imap = Server("127.0.0.1", 11143, "starttls"), smtp = Server("127.0.0.1", port, "none"))

        val refused = assertThrows(MailException::class.java) { runBlocking { api.raw("add_password_account") { arg("account", bob); arg("password", "faux") } } }
        assertEquals("auth", refused.code)
        val a = runBlocking { api.ask<Account>("add_password_account") { arg("account", bob); arg("password", "secret-b") } }
        assertTrue(vault.map.values.any { it.contains("secret-b") })
        assertFalse(config.readText().contains("secret-b"))

        val s = State(api, CoroutineScope(SupervisorJob() + Dispatchers.Main))
        s.reload()
        until { s.ready && !s.loading && s.folders[a.id] != null }
        assertEquals("", s.listError)

        // Brouillon avec pièce jointe binaire, relu à l'identique.
        val data = ByteArray(300_000) { (it * 31).toByte() }
        val mark = "Kotlin été ${System.nanoTime()}"
        val draft = Draft(a.id, a.email, listOf(Person("Zoé", "zoe@x.fr")), subject = mark, html = paragraphs("Bonjour <b>"))
        val saved = runBlocking {
            val id: String = api.ask("add_file", data) { arg("name", "données.bin"); arg("mime", "application/octet-stream") }
            api.ask<MsgRef>("save_draft") { arg("draft", draft); arg("files", listOf(id)) }
        }
        val m = runBlocking { api.ask<Message>("message") { arg("message", saved); arg("images", false) } }
        assertTrue(m.text, m.text.contains("Bonjour <b>"))
        assertArrayEquals(data, runBlocking { api.raw("attachment") { arg("message", saved); arg("part", m.attachments.single().part) } })

        // Surveillance : un message reçu est annoncé, pas celui que l'on remet soi-même en réception.
        runBlocking { api.raw("watch") { arg("on", true) } }
        until { events.any { it.type == "status" && it.online } }
        runBlocking { api.raw("mark") { arg("messages", listOf(saved)); arg("flag", "seen"); arg("on", false) } }
        runBlocking { api.raw("move") { arg("messages", listOf(saved)); arg("folder", "INBOX") } }
        deliver("Reçu $mark".filter { it.code < 128 })
        until { events.any { e -> e.rows.any { it.subject.startsWith("Reu Kotlin") } } }
        assertTrue(events.none { e -> e.rows.any { it.subject == mark } })
        s.refresh()
        until { !s.loading && s.rows.any { it.subject == mark } }
        val row = s.rows.first { it.subject == mark }
        s.mark(listOf(row), "flagged", true)
        until { runBlocking { api.ask<Page>("list") { arg("sources", listOf(Source(a.id, "INBOX"))); arg("query", Query(flagged = true)); arg("limit", 9) } }.rows.any { it.uid == row.uid } }
        s.toRole(listOf(row), "trash")
        until { s.notice?.text == "Message supprimé" }

        // Envoi réel, puis export et import.
        s.settings { it.copy(undoSendSecs = 0) }
        s.send(Screen.Write(draft, "Corps"))
        until { s.notice?.text == "Message envoyé" }
        assertTrue(outbox.last().contains("zoe@x.fr"))
        val export = runBlocking { api.raw("export") { arg("password", "un long mot de passe") } }
        assertFalse(export.decodeToString().contains("bob"))
        runBlocking { api.raw("remove_account") { arg("id", a.id) } }
        assertTrue(vault.map.values.none { it.contains("secret-b") })
        assertThrows(MailException::class.java) { runBlocking { api.raw("import", export) { arg("password", "mauvais mot de passe") } } }
        assertEquals(1, runBlocking { api.ask<Int>("import", export) { arg("password", "un long mot de passe") } })
        assertTrue(vault.map.values.any { it.contains("secret-b") })
        runBlocking { api.raw("watch") { arg("on", false) } }
    }
}
