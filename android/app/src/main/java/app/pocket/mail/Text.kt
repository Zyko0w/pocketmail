package app.pocket.mail

import java.net.URI
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Locale

private fun at(secs: Long) = Instant.ofEpochSecond(secs).atZone(ZoneId.systemDefault())
private fun pattern(p: String) = DateTimeFormatter.ofPattern(p, Locale.FRENCH)

fun shortDate(secs: Long, today: LocalDate = LocalDate.now()): String {
    val d = at(secs)
    return d.format(pattern(if (d.toLocalDate() == today) "HH:mm" else if (d.year == today.year) "d MMM" else "dd/MM/yy"))
}

fun fullDate(secs: Long): String = at(secs).format(DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT).withLocale(Locale.FRENCH))

fun size(bytes: Long): String = when {
    bytes < 1024 -> "$bytes o"
    bytes < 1024 * 1024 -> "${bytes / 1024} Ko"
    else -> String.format(Locale.FRENCH, "%.1f Mo", bytes / 1048576.0)
}

private val EMAIL = Regex("[^\\s@<>]+@[^\\s@<>]+\\.[^\\s@<>.]+")
fun validEmail(s: String) = EMAIL.matches(s)

/** « Jean <j@x.fr>, a@b.c » ; une virgule entre guillemets fait partie du nom. */
fun people(text: String): List<Person> = Regex("(?:\"[^\"]*\"|[^,;\"])+").findAll(text).map { it.value.trim() }.filter { it.isNotEmpty() }.map {
    val m = Regex("(.*)<([^>]+)>").matchEntire(it)
    if (m == null) Person(email = it) else Person(m.groupValues[1].trim().trim('"'), m.groupValues[2].trim())
}.toList()

fun escape(s: String) = s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("\"", "&quot;")
fun paragraphs(s: String) = "<p>" + escape(s).replace("\n", "<br>") + "</p>"

private fun fold(s: String) = java.text.Normalizer.normalize(s, java.text.Normalizer.Form.NFD).replace(Regex("\\p{M}+"), "").lowercase()

/** Dates proposées pour « me le rappeler », toujours à venir. */
fun moments(now: java.time.ZonedDateTime = java.time.ZonedDateTime.now()): List<Pair<String, Long>> {
    val day = now.toLocalDate()
    fun on(d: LocalDate, hour: Int) = d.atTime(hour, 0).atZone(now.zone).toEpochSecond()
    val monday = day.with(java.time.temporal.TemporalAdjusters.next(java.time.DayOfWeek.MONDAY))
    return listOf(
        "Dans 3 heures" to now.plusHours(3).toEpochSecond(), "Ce soir" to on(day, 18), "Demain matin" to on(day.plusDays(1), 8),
        "Lundi matin" to on(monday, 8), "Dans une semaine" to on(day.plusWeeks(1), 8),
    ).filter { it.second > now.toEpochSecond() + 1800 }.distinctBy { it.second }
}
fun soonDate(secs: Long): String = at(secs).format(pattern("EEE d MMM, HH:mm"))

/** Filtres courts en plus du texte : « de:zoe avec:pj est:non-lu ». */
fun query(text: String, filter: String, tags: List<Tag> = emptyList()): Query {
    var q = Query(unread = filter == "unread", flagged = filter == "flagged")
    val words = Regex("(?:(\\p{L}+):)?(?:\"([^\"]*)\"|(\\S+))").findAll(text).mapNotNull { m ->
        val value = m.groupValues[2].ifEmpty { m.groupValues[3] }
        when (m.groupValues[1].lowercase()) {
            "de" -> q = q.copy(from = value)
            "a", "à" -> q = q.copy(to = value)
            "objet" -> q = q.copy(subject = value)
            "tag" -> q = q.copy(tag = tags.find { fold(it.name) == fold(value) }?.id ?: value)
            "avec" -> q = q.copy(attachments = true)
            "est" -> q = if (value == "suivi") q.copy(flagged = true) else q.copy(unread = true)
            "" -> return@mapNotNull value
            else -> return@mapNotNull m.value
        }
        null
    }.toList()
    val all = words.joinToString(" ")
    // Le serveur ne peut pas lire les messages chiffrés : la recherche s'y fait sur le téléphone.
    return q.copy(text = all, sealed = all.isNotBlank() || q.subject.isNotBlank())
}

private val SEALS = mapOf(
    "verified" to ("Signature vérifiée. Vous avez contrôlé la clé de cet expéditeur." to false),
    "known" to ("Signature valable, avec la même clé que d’habitude." to false),
    "new" to ("Signature valable. C’est la première fois que cette clé est vue pour cette adresse." to false),
    "changed" to ("Cet expéditeur utilise une nouvelle clé. Demandez-lui de vive voix si c’est normal : un imposteur ferait pareil." to true),
    "expired" to ("Signature faite avec une clé expirée, révoquée ou pas encore valable." to true),
    "mismatch" to ("Signé par quelqu’un d’autre que l’expéditeur affiché." to true),
    "unknown" to ("Signé, mais vous n’avez pas la clé pour vérifier." to false),
    "invalid" to ("Signature fausse : ce message a été modifié en route, ou son expéditeur est faux." to true),
    "purpose" to ("Signé avec un certificat qui n’est pas prévu pour le courrier." to true),
)

/** Ce que vaut la signature, s'il faut s'en méfier, et si l'on peut accepter la clé présentée. */
data class SealWords(val text: String, val bad: Boolean, val accept: Boolean = false)

fun sealWords(s: Seal): SealWords {
    if (s.error != null) return SealWords(s.error, true)
    val (text, bad) = SEALS[s.trust] ?: ("" to false)
    val by = if (s.issuer.isBlank()) "" else " (${s.issuer})"
    return when {
        s.authority == "revoked" -> SealWords("Certificat annulé par l’autorité qui l’a délivré$by. Ne vous fiez pas à ce message.", true)
        s.authority == "unknown" && s.trust == "new" -> SealWords("Signature valable, mais certificat délivré par une autorité inconnue$by : n’importe qui a pu le fabriquer. Contrôlez-le avec l’expéditeur avant de l’accepter.", true, accept = true)
        s.authority == "recognized" && s.trust == "new" -> SealWords("Signature valable. Certificat délivré par une autorité reconnue$by.", false)
        s.authority == "recognized" && s.trust == "changed" -> SealWords("Cet expéditeur a un nouveau certificat, délivré par une autorité reconnue$by. C’est courant quand l’ancien arrive à son terme.", false, accept = true)
        else -> SealWords(text, bad, accept = s.trust == "changed")
    }
}

/** Regroupe les messages d'une conversation (Message-ID et References), sans changer l'ordre. */
fun threads(rows: List<Row>): List<List<Row>> {
    val parent = HashMap<String, String>()
    fun find(x: String): String {
        var r = x
        while (true) { val p = parent[r] ?: return r; if (p == r) return r; r = p }
    }
    fun id(r: Row) = if (r.messageId.isBlank()) "${r.account}|${r.folder}|${r.uid}" else "${r.account}|${r.messageId}"
    for (r in rows) for (ref in r.references) {
        val a = find(id(r)); val b = find("${r.account}|$ref")
        if (a != b) parent[a] = b
    }
    return rows.groupBy { find(id(it)) }.values.toList()
}

private val SITE = Regex("^(?:https?://)?([\\w-]+(?:\\.[\\w-]+)+)", RegexOption.IGNORE_CASE)

/** Site affiché et site réel, si le lien ment sur sa destination. */
fun deceptive(shown: String, href: String): Pair<String, String>? {
    val a = SITE.find(shown.trim())?.groupValues?.get(1)?.lowercase()?.removePrefix("www.") ?: return null
    val b = runCatching { URI(href).host }.getOrNull()?.lowercase()?.removePrefix("www.") ?: return a to href.take(80)
    return if (a == b || b.endsWith(".$a")) null else a to b
}

/** Réponse (`reply`), réponse à tous (`all`) ou transfert (`forward`). Le texte cité est à part. */
fun reply(row: Row, m: Message, mode: String, me: Account): Pair<Draft, String> {
    val mine = (me.aliases + me.email).map { it.lowercase() }
    fun own(p: Person) = p.email.lowercase() in mine
    val from = (row.to + row.cc).firstOrNull(::own)?.email ?: me.email
    val body = m.html ?: paragraphs(m.text)
    // Répondre en clair à un message chiffré en révélerait le contenu cité.
    val protect = if (m.security?.encrypted == true) "encrypt" else "none"
    fun prefixed(p: String) = if (row.subject.startsWith("$p:", true) || row.subject.startsWith("$p :", true)) row.subject else "$p: ${row.subject}"
    if (mode == "forward") {
        val head = "---------- Message transféré ----------\nDe : ${row.from.full}\nDate : ${fullDate(row.date)}\nObjet : ${row.subject}\nÀ : ${row.to.joinToString { it.full }}"
        val files = m.attachments.filter { !it.inline }.map { Forwarded(row.ref, it.part, it.name, it.mime) }
        return Draft(me.id, from, subject = prefixed("Tr"), forwarded = files, protect = protect) to paragraphs(head) + body
    }
    val target = m.replyTo.ifEmpty { listOf(row.from) }
    val to = if (target.all(::own)) row.to else target
    val taken = to.map { it.email.lowercase() }
    val cc = if (mode == "all") (row.to + row.cc).filter { !own(it) && it.email.lowercase() !in taken }.distinctBy { it.email.lowercase() } else emptyList()
    val draft = Draft(
        me.id, from, to, cc, subject = prefixed("Re"), inReplyTo = row.messageId.ifBlank { null },
        references = row.references + listOf(row.messageId).filter { it.isNotBlank() }, replied = row.ref, protect = protect,
    )
    return draft to paragraphs("Le ${fullDate(row.date)}, ${row.from.who} a écrit :") + "<blockquote>$body</blockquote>"
}

/** Instant d'une date d'invitation. Un fuseau inconnu vaut celui du téléphone. */
fun instant(w: When): java.time.ZonedDateTime {
    if (w.local.length == 10) return LocalDate.parse(w.local).atStartOfDay(ZoneId.systemDefault())
    val zone = w.zone?.let { runCatching { ZoneId.of(it) }.getOrNull() } ?: ZoneId.systemDefault()
    return java.time.LocalDateTime.parse(w.local).atZone(zone).withZoneSameInstant(ZoneId.systemDefault())
}

fun inviteDates(i: Invite): String = runCatching {
    val day = pattern("EEEE d MMMM yyyy")
    val hour = pattern("HH:mm")
    val whole = i.start.local.length == 10
    val from = instant(i.start)
    // La fin d'une journée entière est exclue.
    val to = i.end?.let { instant(it).minusDays(if (whole) 1 else 0) }
    val same = to == null || to.toLocalDate() == from.toLocalDate()
    when {
        whole && same -> "${from.format(day)}, toute la journée"
        whole -> "du ${from.format(day)} au ${to!!.format(day)}"
        same -> "${from.format(day)}, ${from.format(hour)}" + if (to != null && to > from) " – ${to.format(hour)}" else ""
        else -> "du ${from.format(day)}, ${from.format(hour)} au ${to!!.format(day)}, ${to.format(hour)}"
    }
}.getOrDefault("Date illisible")

/** Ouvre l'agenda du téléphone, événement prérempli : aucune permission nécessaire. */
fun eventIntent(i: Invite): android.content.Intent {
    val whole = i.start.local.length == 10
    // Pour l'agenda, une journée entière va de minuit à minuit en temps universel.
    fun ms(w: When) = if (whole) LocalDate.parse(w.local.take(10)).atStartOfDay(java.time.ZoneOffset.UTC).toInstant().toEpochMilli() else instant(w).toInstant().toEpochMilli()
    return android.content.Intent(android.content.Intent.ACTION_INSERT, android.provider.CalendarContract.Events.CONTENT_URI)
        .putExtra(android.provider.CalendarContract.EXTRA_EVENT_BEGIN_TIME, ms(i.start))
        .putExtra(android.provider.CalendarContract.EXTRA_EVENT_END_TIME, i.end?.let(::ms) ?: (ms(i.start) + if (whole) 86_400_000 else 3_600_000))
        .putExtra(android.provider.CalendarContract.EXTRA_EVENT_ALL_DAY, whole)
        .putExtra(android.provider.CalendarContract.Events.TITLE, i.title)
        .putExtra(android.provider.CalendarContract.Events.EVENT_LOCATION, i.place)
}
