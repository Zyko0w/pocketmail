import type { Account, Cursor, Draft, Invite, MessageView, Page, Person, Query, Row, Seal, Tag, Trust, When } from './api'

const time = new Intl.DateTimeFormat('fr', { hour: '2-digit', minute: '2-digit' })
const day = new Intl.DateTimeFormat('fr', { day: 'numeric', month: 'short' })
const old = new Intl.DateTimeFormat('fr', { day: '2-digit', month: '2-digit', year: '2-digit' })
const full = new Intl.DateTimeFormat('fr', { dateStyle: 'full', timeStyle: 'short' })

export function shortDate (secs: number, now = new Date()): string {
  const d = new Date(secs * 1000)
  if (d.toDateString() === now.toDateString()) return time.format(d)
  return (d.getFullYear() === now.getFullYear() ? day : old).format(d)
}
export const fullDate = (secs: number): string => full.format(new Date(secs * 1000))

export function size (bytes: number): string {
  const units = ['o', 'Ko', 'Mo', 'Go']
  let i = 0
  while (bytes >= 1024 && i < 3) { bytes /= 1024; i++ }
  return `${bytes.toLocaleString('fr', { maximumFractionDigits: i > 1 ? 1 : 0 })}\u00a0${units[i]}`
}

export const who = (p: Person): string => p.name || p.email || 'Expéditeur inconnu'
export const full_address = (p: Person): string => p.name && p.name !== p.email ? `${p.name} <${p.email}>` : p.email

export function initials (p: Person): string {
  const words = who(p).replace(/[^\p{L}\p{N}\s]/gu, ' ').trim().split(/\s+/)
  return ((words[0]?.[0] ?? '?') + (words[1]?.[0] ?? '')).toUpperCase()
}

export const key = (m: { account: string, folder: string, uid: number }): string => `${m.account}\n${m.folder}\n${m.uid}`
export const ref = ({ account, folder, uid }: Row) => ({ account, folder, uid })

/** Suite d'une liste : un compte en panne en sort, les autres continuent. */
export function remaining (page: Pick<Page, 'next' | 'errors'>): Cursor[] | null {
  const left = page.next?.filter((c) => !page.errors.some((e) => e.account === c.source.account))
  return left?.length ? left : null
}

/** « jean dupont <j@x.fr>, a@b.c » → personnes. Les virgules entre guillemets sont conservées. */
export function parsePeople (text: string): Person[] {
  return (text.match(/(?:"[^"]*"|[^,;"])+/g) ?? []).map((s) => s.trim()).filter(Boolean).map((s) => {
    const m = /^(.*)<([^>]+)>$/.exec(s)
    return m ? { name: (m[1] ?? '').trim().replace(/^"|"$/g, ''), email: (m[2] ?? '').trim() } : { name: '', email: s }
  })
}
export const validEmail = (e: string): boolean => /^[^\s@<>]+@[^\s@<>]+\.[^\s@<>.]+$/.test(e)

const fold = (s: string): string => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** Recherche en une ligne : « de:zoe objet:"devis été" non:lu a:pj facture ». */
export function parseSearch (input: string, tags: Tag[] = []): Query {
  const q: Query = {}
  const words: string[] = []
  const keys: Record<string, keyof Query> = {
    de: 'from', from: 'from', à: 'to', a: 'to', to: 'to', objet: 'subject', sujet: 'subject', corps: 'body',
    depuis: 'since', avant: 'before', tag: 'tag', regex: 'regex'
  }
  for (const m of input.matchAll(/(?:([\p{L}]+):)?(?:"([^"]*)"|(\S+))/gu)) {
    const [whole, name, quoted, bare] = m
    const value = quoted ?? bare ?? ''
    const k = name?.toLowerCase()
    if (k === 'est' && /^non-?lu/.test(value)) q.unread = true
    else if (k === 'est' && value === 'suivi') q.flagged = true
    else if (k === 'avec' && /^(pj|pièce)/.test(value)) q.attachments = true
    else if (k && k in keys && value) Object.assign(q, { [keys[k] as string]: value })
    else words.push(name ? whole.replaceAll('"', '') : value)
  }
  // Une étiquette se cherche par son nom ; le serveur, lui, ne connaît que son mot-clé.
  if (q.tag) q.tag = tags.find((t) => fold(t.name) === fold(q.tag ?? ''))?.id ?? q.tag
  if (words.length) q.text = words.join(' ')
  return q
}

export type Sort = 'date' | 'oldest' | 'who' | 'subject' | 'size'
const order = new Intl.Collator('fr', { sensitivity: 'base', numeric: true })
/** « Re: Devis » se range à « Devis ». */
const bare = (s: string): string => s.replace(/^(?:\s*(?:re|tr|fwd?|aw)\s*:)+\s*/i, '').trim()

/** Trie les messages chargés ; à égalité, du plus récent au plus ancien. `sent` : trie par destinataire. */
export function sortRows (rows: Row[], sort: Sort, sent = false): Row[] {
  if (sort === 'date') return rows
  const name = (r: Row): string => who((sent ? r.to[0] : r.from) ?? { name: '', email: '' })
  const by: Record<Exclude<Sort, 'date'>, (a: Row, b: Row) => number> = {
    oldest: (a, b) => a.date - b.date,
    who: (a, b) => order.compare(name(a), name(b)),
    subject: (a, b) => order.compare(bare(a.subject), bare(b.subject)),
    size: (a, b) => b.size - a.size
  }
  return rows.toSorted((a, b) => by[sort](a, b) || b.date - a.date)
}

const SEALS: Record<Trust, [text: string, bad: boolean]> = {
  none: ['', false],
  verified: ['Signature vérifiée. Vous avez contrôlé la clé de cet expéditeur.', false],
  known: ['Signature valable, avec la même clé que d’habitude.', false],
  new: ['Signature valable. C’est la première fois que cette clé est vue pour cette adresse.', false],
  changed: ['Cet expéditeur utilise une nouvelle clé. Demandez-lui de vive voix si c’est normal : un imposteur ferait pareil.', true],
  expired: ['Signature faite avec une clé expirée, révoquée ou pas encore valable.', true],
  mismatch: ['Signé par quelqu’un d’autre que l’expéditeur affiché.', true],
  unknown: ['Signé, mais vous n’avez pas la clé pour vérifier.', false],
  invalid: ['Signature fausse : ce message a été modifié en route, ou son expéditeur est faux.', true],
  purpose: ['Signé avec un certificat qui n’est pas prévu pour le courrier.', true]
}

/** Ce que vaut la signature, s'il faut s'en méfier, et si l'on peut accepter la clé présentée. */
export function sealWords (s: Seal): { text: string, bad: boolean, accept: boolean } {
  if (s.error) return { text: s.error, bad: true, accept: false }
  const [text, bad] = SEALS[s.trust]
  const accept = s.trust === 'changed'
  const by = s.issuer ? ` (${s.issuer})` : ''
  const silent = s.authority === 'unreachable' ? ' Cette autorité n’a pas répondu : impossible de savoir si le certificat est annulé.' : ''
  if (s.authority === 'revoked') return { text: `Certificat annulé par l’autorité qui l’a délivré${by}. Ne vous fiez pas à ce message.`, bad: true, accept: false }
  if (s.authority === 'unknown' && s.trust === 'new') return { text: `Signature valable, mais certificat délivré par une autorité inconnue${by} : n’importe qui a pu le fabriquer. Contrôlez-le avec l’expéditeur avant de l’accepter.`, bad: true, accept: true }
  if (s.authority === 'recognized' || s.authority === 'unreachable') {
    if (s.trust === 'new') return { text: `Signature valable. Certificat délivré par une autorité reconnue${by}.${silent}`, bad: false, accept }
    if (s.trust === 'changed') return { text: `Cet expéditeur a un nouveau certificat, délivré par une autorité reconnue${by}. C’est courant quand l’ancien arrive à son terme.${silent}`, bad: false, accept }
  }
  return { text: text + silent, bad, accept }
}

/** Dates proposées pour « me le rappeler » et l'envoi programmé, toujours à venir. */
export function moments (now = new Date()): { name: string, at: Date }[] {
  const on = (days: number, hour: number): Date => new Date(now.getFullYear(), now.getMonth(), now.getDate() + days, hour)
  const toMonday = (8 - now.getDay()) % 7 || 7
  return [
    { name: 'Dans 3 heures', at: new Date(now.getTime() + 3 * 3_600_000) },
    { name: 'Ce soir', at: on(0, 18) },
    { name: 'Demain matin', at: on(1, 8) },
    { name: 'Lundi matin', at: on(toMonday, 8) },
    { name: 'Dans une semaine', at: on(7, 8) }
  ].filter((m, i, all) => m.at.getTime() > now.getTime() + 1_800_000 && all.findIndex((x) => x.at.getTime() === m.at.getTime()) === i)
}
export const soonDate = (secs: number): string =>
  new Intl.DateTimeFormat('fr', { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }).format(new Date(secs * 1000))

/** Empreinte lisible à voix haute : groupes de quatre. */
export const spell = (fingerprint: string): string => fingerprint.replace(/(.{4})(?=.)/g, '$1 ')

export interface Thread { id: string, rows: Row[] }

/** Regroupe les messages d'une même conversation en suivant Message-ID et References. */
export function threads (rows: Row[]): Thread[] {
  const parent = new Map<string, string>()
  const find = (x: string): string => {
    let r = x
    while (parent.get(r) !== undefined && parent.get(r) !== r) r = parent.get(r) as string
    while (x !== r) { const n = parent.get(x) ?? r; parent.set(x, r); x = n }
    return r
  }
  const idOf = (r: Row): string => r.messageId ? `${r.account}|${r.messageId}` : key(r)
  for (const r of rows) {
    const id = idOf(r)
    if (!parent.has(id)) parent.set(id, id)
    for (const ref of r.references) {
      const p = `${r.account}|${ref}`
      if (!parent.has(p)) parent.set(p, p)
      const [a, b] = [find(id), find(p)]
      if (a !== b) parent.set(a, b)
    }
  }
  const groups = new Map<string, Thread>()
  for (const r of rows) {
    const root = find(idOf(r))
    const g = groups.get(root)
    if (g) g.rows.push(r)
    else groups.set(root, { id: key(r), rows: [r] })
  }
  return [...groups.values()]
}

export const escapeHtml = (s: string): string =>
  s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c] ?? c)

export const emptyDraft = (account: string, from: string): Draft => ({
  account, from, to: [], cc: [], bcc: [], subject: '', html: '', inReplyTo: null, references: [], forwarded: [], replied: null, draft: null, protect: 'none', receipt: false
})

const prefixed = (prefix: string, subject: string): string =>
  new RegExp(`^${prefix}\\s*:`, 'i').test(subject) ? subject : `${prefix}: ${subject}`

export type ReplyMode = 'reply' | 'all' | 'forward'

/** Signature d'un compte, prête à insérer dans un message. */
export const signatureOf = (a: Pick<Account, 'signature' | 'signatureHtml'>): string =>
  a.signatureHtml || (a.signature ? `<p>${escapeHtml(a.signature).replaceAll('\n', '<br>')}</p>` : '')

/** Prépare une réponse ou un transfert. `signature` est en HTML. `mine` : adresses du compte, exclues des destinataires. */
export function replyDraft (m: MessageView, mode: ReplyMode, mine: string[], sign: string): Draft {
  const own = (p: Person): boolean => mine.some((x) => x.toLowerCase() === p.email.toLowerCase())
  const from = [...m.to, ...m.cc].find(own)?.email ?? mine[0] ?? ''
  const d = emptyDraft(m.account, from)
  // Répondre en clair à un message chiffré en révélerait le contenu cité.
  if (m.security?.encrypted) d.protect = 'encrypt'
  const body = m.html ?? `<p>${escapeHtml(m.text).replaceAll('\n', '<br>')}</p>`
  if (mode === 'forward') {
    d.subject = prefixed('Tr', m.subject)
    d.forwarded = m.attachments.filter((a) => !a.inline).map((a) => ({ message: ref(m), part: a.part, name: a.name, mime: a.mime }))
    d.html = `<p><br></p>${sign}<p>---------- Message transféré ----------<br>De : ${escapeHtml(full_address(m.from))}<br>Date : ${fullDate(m.date)}<br>Objet : ${escapeHtml(m.subject)}<br>À : ${escapeHtml(m.to.map(full_address).join(', '))}</p>${body}`
    return d
  }
  const reply = m.replyTo.length ? m.replyTo : [m.from]
  // Répondre à son propre message continue la conversation avec les mêmes destinataires.
  d.to = reply.every(own) ? m.to : reply
  if (mode === 'all') {
    const taken = new Set(d.to.map((p) => p.email.toLowerCase()))
    d.cc = [...m.to, ...m.cc].filter((p) => {
      const e = p.email.toLowerCase()
      return !own(p) && !taken.has(e) && taken.add(e)
    })
  }
  d.subject = prefixed('Re', m.subject)
  d.inReplyTo = m.messageId || null
  d.references = [...m.references, ...(m.messageId ? [m.messageId] : [])]
  d.replied = ref(m)
  d.html = `<p><br></p>${sign}<p>Le ${fullDate(m.date)}, ${escapeHtml(who(m.from))} a écrit :</p><blockquote>${body}</blockquote>`
  return d
}

/** Instant d'une date d'invitation, d'après son fuseau. */
export function instant (w: When): Date {
  const local = new Date(w.local.length === 10 ? `${w.local}T00:00:00` : w.local)
  if (!w.zone || w.local.length === 10) return local
  let zone: Intl.DateTimeFormat
  try { zone = new Intl.DateTimeFormat('sv', { timeZone: w.zone, dateStyle: 'short', timeStyle: 'medium' }) } catch { return local }
  const target = Date.parse(`${w.local}Z`)
  // Deux passes : la première peut tomber de l'autre côté d'un changement d'heure.
  let at = target
  for (let i = 0; i < 2; i++) at += target - Date.parse(`${zone.format(new Date(at)).replace(' ', 'T')}Z`)
  return new Date(at)
}

const longDay = new Intl.DateTimeFormat('fr', { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' })
const nextDay = (d: Date, n: number): Date => new Date(d.getFullYear(), d.getMonth(), d.getDate() + n)

export function inviteDates (i: Invite): string {
  const from = instant(i.start)
  // La fin d'une journée entière est exclue.
  const whole = i.start.local.length === 10
  const to = i.end ? whole ? nextDay(instant(i.end), -1) : instant(i.end) : null
  const same = !to || to.toDateString() === from.toDateString()
  if (whole) return same ? `${longDay.format(from)}, toute la journée` : `du ${longDay.format(from)} au ${longDay.format(to)}`
  if (same) return `${longDay.format(from)}, ${time.format(from)}${to && +to > +from ? ` – ${time.format(to)}` : ''}`
  return `du ${longDay.format(from)}, ${time.format(from)} au ${longDay.format(to)}, ${time.format(to)}`
}

/** Page de Google Agenda préremplie. */
export function googleEvent (i: Invite): string {
  const stamp = (d: Date): string => d.toISOString().replace(/[-:]|\.\d+/g, '')
  const whole = i.start.local.length === 10
  const from = instant(i.start)
  const to = i.end ? instant(i.end) : new Date(+from + 3_600_000)
  const dates = whole ? [i.start.local, i.end?.local ?? new Date(Date.parse(i.start.local) + 86_400_000).toISOString().slice(0, 10)].map((d) => d.slice(0, 10).replaceAll('-', '')) : [stamp(from), stamp(to)]
  return `https://calendar.google.com/calendar/render?${new URLSearchParams({ action: 'TEMPLATE', text: i.title || 'Rendez-vous', dates: dates.join('/'), location: i.place }).toString()}`
}
