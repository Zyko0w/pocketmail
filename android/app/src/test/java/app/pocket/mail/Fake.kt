package app.pocket.mail

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonPrimitive

/** Moteur factice : données fixes, et journal des commandes reçues. */
class Fake(private var config: Config = sample) : Engine {
    val calls = java.util.Collections.synchronizedList(mutableListOf<Pair<String, String>>())
    var fail: Failure? = null
    var googleReady = false
    var paged = false
    private val google get() = if (googleReady) listOf("google", "password") else listOf("password", "google")
    fun last(cmd: String) = calls.toList().lastOrNull { it.first == cmd }?.second

    private inline fun <reified T> ok(v: T) = byteArrayOf(0) + json.encodeToString(v).encodeToByteArray()

    override fun call(cmd: String, args: ByteArray, blob: ByteArray): ByteArray {
        val text = args.decodeToString()
        calls += cmd to text
        val a = json.decodeFromString<JsonObject>(text)
        fail?.takeIf { cmd !in setOf("bootstrap", "folders", "list") }?.let { return byteArrayOf(2) + json.encodeToString(it).encodeToByteArray() }
        return when (cmd) {
            "bootstrap" -> ok(config)
            "folders" -> ok(folders)
            // Deux pages, pour vérifier que « tout » ne s'arrête pas à ce qui est affiché.
            "list" -> rows.filter { r -> !text.contains("\"unread\":true") || !r.seen }.let { all ->
                if (!paged) ok(Page(all)) else if (text.contains("\"cursors\":")) ok(Page(all.drop(10))) else ok(Page(all.take(10), listOf(Cursor(Source("a", "INBOX"), 91))))
            }
            "read_all" -> ok(5)
            "move_to_role", "move" -> ok(listOf(Moved("a", "INBOX", "Archive", 5, listOf("x"))))
            "undo_move" -> ok(1)
            "schedule" -> ok(Later("l", "send", "a", 1_900_000_000, "Rendez-vous"))
            "unsubscribe" -> ok(Unsubscribed("done"))
            "senders" -> ok(listOf(
                Sender(Person("Lettre Design", "hello@lettre.design"), 312, 290, 41_000_000, NOW, true, MsgRef("a", "INBOX", 94), listOf(MsgRef("a", "INBOX", 94))),
                Sender(Person("SNCF Connect", "info@sncf.fr"), 87, 12, 9_000_000, NOW - 90_000, false, MsgRef("a", "INBOX", 99), listOf(MsgRef("a", "INBOX", 99))),
            ))
            "conversation" -> ok(listOf(rows[0], rows[0].copy(folder = "Sent", uid = 3, messageId = "m9", from = Person("Camille", "camille@gmail.com"), subject = "Maquettes : notre réponse")))
            "possible" -> ok(if (text.contains("inconnu")) Possible(true, false, missing = listOf("inconnu@x.fr")) else Possible(true, true))
            "own_keys" -> ok(listOf(Key("camille@gmail.com", "pgp", "0F1E2D3C4B5A69788796A5B4C3D2E1F000112233", "Camille")))
            "contact_keys" -> ok(listOf(Key("lea@client.fr", "pgp", "A1B2C3D4E5F60718293A4B5C6D7E8F9012345678", "Léa Robin", verified = true)))
            "cached" -> ok(emptyList<Row>())
            "message" -> ok(if (text.contains("\"uid\":95")) phishing else if (text.contains("\"uid\":99")) invited else message)
            "save_draft" -> ok(MsgRef("a", "Drafts", 7))
            "suggest" -> ok(listOf(Person("Inès Caron", "ines@studio-nord.fr")))
            "discover" -> ok(Provider(if (a["email"]!!.jsonPrimitive.content.endsWith("gmail.com")) "Gmail" else "Studio Nord", Server("imap.gmail.com"), Server("smtp.gmail.com", 465), "moi", google, hint = "Gmail demande un mot de passe d’application.", helpUrl = "https://myaccount.google.com/apppasswords", ready = if (googleReady) listOf("google") else emptyList()))
            "export" -> byteArrayOf(1, 9, 9)
            else -> ok<String?>(null)
        }
    }

    companion object {
        private const val NOW = 1_798_100_000L
        val sample = Config(
            listOf(Account("a", "camille@gmail.com", "Camille", "Perso", "#2f6af5", signature = "Camille"), Account("b", "c.martin@studio-nord.fr", "Camille", "Studio Nord", "#e59a2f")),
            Settings(theme = "dark", tags = listOf(Tag("\$label2", "Travail", "#e08a1e")), templates = listOf(Template("t", "Modèle", "", "<p>x</p>"))), listOf(Rule("r", "Ranger les factures", true)),
        )
        val folders = listOf(Folder("INBOX", listOf("INBOX"), "inbox", unread = 4), Folder("Archive", listOf("Archive"), "archive"), Folder("Drafts", listOf("Drafts"), "drafts"), Folder("Trash", listOf("Trash"), "trash"), Folder("Factures", listOf("Factures"), unread = 1), Folder("Voyages", listOf("Voyages")))
        private val lines = listOf(
            Triple(Person("Inès Caron", "ines@studio-nord.fr"), "Maquettes de la page d’accueil", "b"), Triple(Person("SNCF Connect", "info@sncf.fr"), "Votre billet Paris → Lyon du 28 décembre", "a"),
            Triple(Person("Hugo Petit", "hugo@studio-nord.fr"), "Re: Maquettes de la page d’accueil", "b"), Triple(Person("Free Mobile", "factures@free.fr"), "Votre facture de décembre est disponible", "a"),
            Triple(Person("Maman", "maman@orange.fr"), "Menu du réveillon", "a"), Triple(Person("Banque", "alerte@banque-secure.info"), "Votre compte sera suspendu", "a"),
            Triple(Person("Lettre Design", "hello@lettre.design"), "Dix interfaces à étudier cette semaine", "a"), Triple(Person("Léa Robin", "lea@client.fr"), "Devis signé", "b"),
        )
        val rows = List(24) { i ->
            val (from, subject, account) = lines[i % 8]
            Row(account, "INBOX", 100L - i, if (i < 8) from else Person("Atelier n° $i"), listOf(Person("Camille", "camille@gmail.com"), Person("Hugo Petit", "hugo@studio-nord.fr")), subject = if (i < 8) subject else "$subject ($i)", date = NOW - i * 7200, messageId = "m$i", references = if (i == 0) listOf("m2") else emptyList(), hasAttachments = i % 4 == 0, seen = i > 4, flagged = i == 4, answered = i == 7, tags = if (i == 0) listOf("\$label2") else emptyList())
        }
        val message = Message(security = Seal("pgp", encrypted = true, trust = "known", signer = listOf("ines@studio-nord.fr")), text = "Bonjour Camille,\n\nVoici les maquettes de la page d’accueil. La version B me semble la plus claire, surtout sur téléphone.\n\nOn en parle demain à 10 h ?\n\nInès", attachments = listOf(Attachment("2", "maquettes-v3.pdf", "application/pdf", 2_400_000)), dmarc = "pass")
        val invited = Message(text = "Bonjour,\n\nRendez-vous lundi.", invite = Invite("Point maquettes", When("2026-12-28T10:00:00", "Europe/Paris"), When("2026-12-28T11:00:00", "Europe/Paris"), "Salle 2", "Inès Caron", part = "p3"))
        val phishing = Message(text = "Cliquez vite.", blockedImages = 3, dmarc = "fail")
    }
}
