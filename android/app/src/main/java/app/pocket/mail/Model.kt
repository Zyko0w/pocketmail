package app.pocket.mail

import kotlinx.serialization.Serializable

// Miroir de core/src/model.rs.

@Serializable data class Failure(val code: String, val message: String)
@Serializable data class Server(val host: String = "", val port: Int = 993, val security: String = "tls")

@Serializable data class Account(
    val id: String = "", val email: String = "", val name: String = "", val label: String = "", val color: String = "",
    val username: String = "", val auth: String = "password", val imap: Server = Server(), val smtp: Server = Server(port = 465),
    val signature: String = "", val signatureHtml: String = "", val clientId: String = "", val aliases: List<String> = emptyList(), val roles: Map<String, String> = emptyMap(),
    val enabled: Boolean = true, val needsAuth: Boolean = false,
) { val title get() = label.ifBlank { email } }

@Serializable data class Mcp(
    val enabled: Boolean = false, val organize: Boolean = false, val send: String = "off", val hiddenAccounts: List<String> = emptyList(),
)

@Serializable data class Tag(val id: String, val name: String, val color: String)
@Serializable data class Template(val id: String, val name: String, val subject: String = "", val html: String)

/** Réglages complets : ceux qui ne servent qu'au PC sont relus et renvoyés tels quels. */
@Serializable data class Settings(
    val theme: String = "system", val density: String = "comfortable", val layout: String = "columns", val threads: Boolean = true,
    val remoteImages: Boolean = false, val checkRevocation: Boolean = false, val trustedSenders: List<String> = emptyList(), val markReadSecs: Int = 1, val undoSendSecs: Int = 10,
    val notifications: Boolean = true, val saveBattery: Boolean = false, val closeToTray: Boolean = true, val googleClientId: String = "", val microsoftClientId: String = "",
    val mcp: Mcp = Mcp(), val tags: List<Tag> = emptyList(), val templates: List<Template> = emptyList(),
    val favorites: List<Source> = emptyList(), val watched: List<Source> = emptyList(), val keepDays: Int = 7, val keepMb: Int = 200,
    val cleanLinks: Boolean = true, val checkUpdates: Boolean = true, val sidebarWidth: Int = 240, val listWidth: Int = 400,
)

/** Clé de chiffrement, à soi ou à un correspondant. */
@Serializable data class Key(val email: String, val scheme: String, val fingerprint: String, val issuer: String = "", val expires: Long? = null, val verified: Boolean = false)
@Serializable data class Possible(val sign: Boolean = false, val encrypt: Boolean = false, val scheme: String? = null, val missing: List<String> = emptyList())
@Serializable data class Seal(
    val scheme: String, val encrypted: Boolean = false, val trust: String = "none", val signer: List<String> = emptyList(), val fingerprint: String = "",
    val issuer: String = "", val authority: String = "unchecked", val error: String? = null,
)
@Serializable data class Sender(
    val from: Person, val count: Int, val unread: Int = 0, val size: Long = 0, val last: Long = 0, val isList: Boolean = false, val sample: MsgRef,
    val messages: List<MsgRef> = emptyList(),
)

/** Rappel ou envoi programmé. */
@Serializable data class Later(val id: String, val kind: String, val account: String, val at: Long, val title: String = "")
@Serializable data class Due(val item: Later, val row: Row? = null, val error: String? = null)
@Serializable data class Moved(val account: String, val from: String, val to: String, val first: Long, val ids: List<String>)
@Serializable data class Unsubscribed(val type: String, val url: String? = null)

@Serializable data class Condition(val field: String, val op: String, val value: String)
@Serializable data class RuleAction(val type: String, val value: String? = null)
@Serializable data class Rule(
    val id: String, val name: String, val enabled: Boolean, val account: String? = null, val all: Boolean = true,
    val conditions: List<Condition> = emptyList(), val actions: List<RuleAction> = emptyList(), val stop: Boolean = false,
)

@Serializable data class Config(
    val accounts: List<Account> = emptyList(), val settings: Settings = Settings(), val rules: List<Rule> = emptyList(),
    val later: List<Later> = emptyList(),
)

@Serializable data class Folder(
    val path: String, val segments: List<String>, val role: String? = null, val selectable: Boolean = true, val unread: Int = 0, val total: Int = 0,
) { val title get() = ROLES[role]?.first ?: segments.lastOrNull() ?: path }

@Serializable data class Person(val name: String = "", val email: String = "") {
    val who get() = name.ifBlank { email.ifBlank { "Expéditeur inconnu" } }
    val full get() = if (name.isBlank()) email else "$name <$email>"
}

@Serializable data class MsgRef(val account: String, val folder: String, val uid: Long)
@Serializable data class Source(val account: String, val folder: String)

@Serializable data class Row(
    val account: String, val folder: String, val uid: Long, val from: Person = Person(), val to: List<Person> = emptyList(),
    val cc: List<Person> = emptyList(), val subject: String = "", val date: Long = 0, val messageId: String = "",
    val references: List<String> = emptyList(), val hasAttachments: Boolean = false, val seen: Boolean = false, val flagged: Boolean = false,
    val answered: Boolean = false, val draft: Boolean = false, val tags: List<String> = emptyList(),
) {
    val ref get() = MsgRef(account, folder, uid)
    val title get() = subject.ifBlank { "(sans objet)" }
}

@Serializable data class Attachment(val part: String, val name: String, val mime: String, val size: Long, val inline: Boolean = false)
@Serializable data class Unsubscribe(val url: String? = null, val mailto: String? = null)

@Serializable data class Message(
    val references: List<String> = emptyList(), val messageId: String = "", val replyTo: List<Person> = emptyList(), val html: String? = null,
    val text: String = "", val attachments: List<Attachment> = emptyList(), val blockedImages: Int = 0, val unsubscribe: Unsubscribe? = null,
    val dmarc: String? = null, val bcc: List<Person> = emptyList(), val lookalike: String? = null, val security: Seal? = null, val seen: Boolean = false, val invite: Invite? = null,
    /** Objet véritable ; dans la liste, celui d'un message chiffré n'est qu'un remplaçant. */
    val subject: String = "", val receipt: String? = null,
)

/** Date telle qu'écrite dans l'invitation ; sans fuseau, c'est l'heure du lecteur. */
@Serializable data class When(val local: String, val zone: String? = null)
@Serializable data class Invite(
    val title: String = "", val start: When, val end: When? = null, val place: String = "", val organizer: String = "",
    val cancelled: Boolean = false, val repeats: Boolean = false, val part: String = "",
)

@Serializable data class Query(
    val text: String = "", val from: String = "", val to: String = "", val subject: String = "", val unread: Boolean = false,
    val flagged: Boolean = false, val attachments: Boolean = false, val tag: String = "", val sealed: Boolean = false,
)
@Serializable data class Cursor(val source: Source, val before: Long)
@Serializable data class SourceError(val account: String, val code: String, val message: String)
@Serializable data class Page(val rows: List<Row>, val next: List<Cursor>? = null, val errors: List<SourceError> = emptyList()) {
    /** Suite de la liste : un compte en panne en sort, les autres continuent. */
    val rest get() = next?.filter { c -> errors.none { it.account == c.source.account } }?.ifEmpty { null }
}
@Serializable data class Arrivals(val top: Long, val validity: Long = 0, val more: Boolean = false, val rows: List<Row>, val problems: List<String> = emptyList())
@Serializable data class Provider(
    val name: String, val imap: Server, val smtp: Server, val username: String, val auth: List<String>, val ready: List<String> = emptyList(), val hint: String = "",
    val helpUrl: String? = null, val certain: Boolean = true,
)
@Serializable data class Forwarded(val message: MsgRef, val part: String, val name: String, val mime: String)
@Serializable data class Draft(
    val account: String, val from: String, val to: List<Person> = emptyList(), val cc: List<Person> = emptyList(), val bcc: List<Person> = emptyList(),
    val subject: String = "", val html: String = "", val inReplyTo: String? = null, val references: List<String> = emptyList(),
    val forwarded: List<Forwarded> = emptyList(), val replied: MsgRef? = null, val draft: MsgRef? = null,
    /** `none`, `sign` ou `encrypt` (qui signe aussi). */
    val protect: String = "none", val receipt: Boolean = false,
)
@Serializable data class Event(
    val type: String, val account: String, val rows: List<Row> = emptyList(), val online: Boolean = true, val code: String? = null, val message: String? = null,
)

/** Nom et icône des dossiers spéciaux, dans l'ordre d'affichage. */
val ROLES = linkedMapOf(
    "inbox" to ("Boîte de réception" to Icons.tray), "flagged" to ("Suivis" to Icons.star), "drafts" to ("Brouillons" to Icons.file),
    "sent" to ("Envoyés" to Icons.paperPlane), "archive" to ("Archives" to Icons.archive), "all" to ("Tous les messages" to Icons.envelope),
    "junk" to ("Indésirables" to Icons.spam), "trash" to ("Corbeille" to Icons.trash),
)
