package app.pocket.mail

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TextTest {
    private val me = Account(id = "a", email = "moi@x.fr", aliases = listOf("alias@x.fr"))
    private fun row(uid: Long, id: String = "", refs: List<String> = emptyList(), account: String = "a") =
        Row(account, "INBOX", uid, Person("Zoé", "zoe@x.fr"), listOf(Person(email = "alias@x.fr"), Person("Léo", "leo@x.fr")), messageId = id, references = refs, subject = "Devis")

    @Test fun adresses() {
        assertEquals(listOf(Person("Martin, Zoé", "z@x.fr"), Person(email = "a@b.c")), people("\"Martin, Zoé\" <z@x.fr>, a@b.c;"))
        assertTrue(validEmail("a.b+c@x-y.fr"))
        listOf("a", "a@b", "a@b.", "a b@c.fr", "").forEach { assertFalse(it, validEmail(it)) }
    }

    @Test fun recherche() {
        assertEquals(Query(text = "facture eau", from = "Zoé M", attachments = true, sealed = true), query("facture de:\"Zoé M\" avec:pj eau", "all"))
        assertEquals(Query(text = "http://x.fr", unread = true, sealed = true), query("http://x.fr est:non-lu", "all"))
        assertEquals(Query(flagged = true), query("", "flagged"))
    }

    @Test fun conversations() {
        val g = threads(listOf(row(5, "c", listOf("a", "b")), row(4), row(3, "b", listOf("a")), row(2), row(1, "a"), row(9, "a", account = "autre")))
        assertEquals(listOf(listOf(5L, 3L, 1L), listOf(4L), listOf(2L), listOf(9L)), g.map { t -> t.map { it.uid } })
    }

    @Test fun conversationsEnBoucle() {
        assertEquals(1, threads(listOf(row(1, "a", listOf("b", "a")), row(2, "b", listOf("a")))).size)
    }

    @Test fun liensTrompeurs() {
        assertEquals("banque.fr" to "pirate.io", deceptive("https://www.banque.fr/login", "https://pirate.io/x"))
        assertEquals("banque.fr" to "banque.fr.pirate.io", deceptive("banque.fr", "https://banque.fr.pirate.io"))
        assertNull(deceptive("banque.fr", "https://secure.banque.fr/x"))
        assertNull(deceptive("Cliquez ici", "https://pirate.io"))
    }

    @Test fun reponses() {
        val m = Message(html = "<b>corps</b>")
        val (all, quote) = reply(row(1, "id1", listOf("id0")), m, "all", me)
        assertEquals("alias@x.fr", all.from)
        assertEquals(listOf("zoe@x.fr"), all.to.map { it.email })
        assertEquals(listOf("leo@x.fr"), all.cc.map { it.email })
        assertEquals(listOf("id0", "id1"), all.references)
        assertEquals("Re: Devis", all.subject)
        assertTrue(quote.contains("<blockquote><b>corps</b></blockquote>"))
        val (fwd, text) = reply(row(1), Message(text = "<script>", attachments = listOf(Attachment("2", "a.pdf", "application/pdf", 3), Attachment("3", "logo", "image/png", 3, inline = true))), "forward", me)
        assertEquals(listOf("2"), fwd.forwarded.map { it.part })
        assertTrue(fwd.to.isEmpty() && text.contains("&lt;script&gt;") && !text.contains("<script>"))
    }

    @Test fun signatures() {
        fun words(trust: String, authority: String, error: String? = null) = sealWords(Seal("smime", trust = trust, issuer = "Autorité X", authority = authority, error = error)).let { it.bad to it.accept }
        assertEquals(false to false, words("new", "recognized"))
        assertEquals(true to true, words("new", "unknown"))
        assertEquals(false to true, words("changed", "recognized"))
        assertEquals(true to true, words("changed", "unknown"))
        for (t in listOf("invalid", "mismatch", "expired", "purpose")) assertEquals(t, true to false, words(t, "recognized"))
        assertEquals(true to false, words("verified", "recognized", "Illisible."))
    }

    @Test fun nomsDeFichiers() {
        assertEquals("_.._etc_passwd", safeName("../../etc/passwd"))
        assertEquals("facturefdp.exe", safeName("facture\u202efdp.exe"))
        assertEquals("fichier", safeName(" .. "))
    }

    @Test fun etiquetteParSonNom() = assertEquals("\$label4", query("tag:\"a faire\"", "all", listOf(Tag("\$label4", "À faire", ""))).tag)

    @Test fun datesToujoursAVenir() {
        val sunday = java.time.ZonedDateTime.of(2026, 12, 27, 22, 0, 0, 0, java.time.ZoneId.of("Europe/Paris"))
        assertEquals(listOf("Dans 3 heures", "Demain matin", "Dans une semaine"), moments(sunday).map { it.first })
    }
}
