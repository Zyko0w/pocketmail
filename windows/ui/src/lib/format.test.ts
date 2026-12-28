import { describe, expect, it } from 'vitest'
import type { MessageView, Row, Seal } from './api'
import { googleEvent, instant, inviteDates, moments, parsePeople, parseSearch, remaining, replyDraft, sealWords, sortRows, threads, signatureOf, validEmail } from './format'

const row = (uid: number, messageId: string, references: string[] = []): Row => ({
  account: 'a', folder: 'INBOX', uid, messageId, references, from: { name: 'Zoé', email: 'zoe@x.fr' }, to: [], cc: [],
  subject: 'Devis', date: 0, size: 0, hasAttachments: false, isList: false, seen: false, flagged: false, answered: false, draft: false, receiptSent: false, tags: []
})
const view = (over: Partial<MessageView> = {}): MessageView => ({
  ...row(1, 'm1', ['m0']), to: [{ name: '', email: 'Moi@x.fr' }, { name: 'Léo', email: 'leo@x.fr' }], replyTo: [], html: null,
  text: '<b>salut</b>', attachments: [{ part: '2', name: 'a.pdf', mime: 'application/pdf', size: 1, inline: false }], blockedImages: 0, unsubscribe: null, dmarc: null, bcc: [], lookalike: null, security: null, invite: null, receipt: null, ...over
})

describe('suite de la liste', () => {
  const cursor = (account: string) => ({ source: { account, folder: 'INBOX' }, before: 9 })
  const error = { account: 'a', code: 'timeout', message: 'x' }
  it('continue avec les autres comptes quand un seul est en panne', () => {
    expect(remaining({ next: [cursor('a'), cursor('b')], errors: [error] })).toEqual([cursor('b')])
    expect(remaining({ next: [cursor('a')], errors: [] })).toEqual([cursor('a')])
  })
  it("s'arrête quand il ne reste que le compte en panne", () => {
    expect(remaining({ next: [cursor('a')], errors: [error] })).toBeNull()
    expect(remaining({ next: null, errors: [] })).toBeNull()
  })
})

describe('conversations', () => {
  it('relie des réponses dont le message commun est absent', () => {
    expect(threads([row(3, 'c', ['x']), row(2, 'b', ['x']), row(1, 'z')]).map((t) => t.rows.length)).toEqual([2, 1])
  })
  it('ne regroupe pas les messages sans identifiant', () => {
    expect(threads([row(1, ''), row(2, '')])).toHaveLength(2)
  })
  it('supporte une référence circulaire', () => {
    expect(threads([row(1, 'a', ['b']), row(2, 'b', ['a'])])).toHaveLength(1)
  })
})

describe('recherche', () => {
  it('comprend les filtres et garde le texte libre', () => {
    expect(parseSearch('de:zoe objet:"devis été" est:non-lu avec:pj facture mai'))
      .toEqual({ from: 'zoe', subject: 'devis été', unread: true, attachments: true, text: 'facture mai' })
  })
  it('traduit le nom d’une étiquette en mot-clé', () => {
    const tags = [{ id: '$label4', name: 'À faire', color: '' }]
    expect([parseSearch('tag:"a faire"', tags).tag, parseSearch('tag:perso', tags).tag]).toEqual(['$label4', 'perso'])
  })
  it('laisse intact un mot avec deux-points inconnus', () => {
    expect(parseSearch('http://x.fr')).toEqual({ text: 'http://x.fr' })
  })
})

describe('adresses', () => {
  it('sépare les noms contenant une virgule', () => {
    expect(parsePeople('"Dupont, Jean" <j@x.fr>; a@b.c')).toEqual([{ name: 'Dupont, Jean', email: 'j@x.fr' }, { name: '', email: 'a@b.c' }])
  })
  it('refuse une adresse incomplète', () => {
    expect(['a@b', 'a b@c.fr', '@c.fr'].some(validEmail)).toBe(false)
  })
})

describe('dates proposées', () => {
  it('ne propose ni le passé ni deux fois la même', () => {
    const night = new Date(2026, 11, 27, 22, 0) // dimanche soir
    const list = moments(night)
    expect(list.map((m) => m.name)).toEqual(['Dans 3 heures', 'Demain matin', 'Dans une semaine'])
    expect(list.every((m) => m.at > night)).toBe(true)
  })
})

describe('signatures', () => {
  const words = (trust: Seal['trust'], authority: Seal['authority'], error: string | null = null): ReturnType<typeof sealWords> =>
    sealWords({ scheme: 'smime', encrypted: false, trust, signer: [], fingerprint: '', issuer: 'Autorité X', authority, error })
  it('distingue une autorité reconnue d’une inconnue', () => {
    expect(words('new', 'recognized')).toMatchObject({ bad: false, accept: false })
    expect(words('new', 'unknown')).toMatchObject({ bad: true, accept: true })
    expect(words('new', 'unknown').text).toContain('Autorité X')
    expect(words('changed', 'recognized')).toMatchObject({ bad: false, accept: true })
    expect(words('changed', 'unknown')).toMatchObject({ bad: true, accept: true })
  })
  it('n’adoucit jamais une mauvaise signature', () => {
    for (const trust of ['invalid', 'mismatch', 'expired', 'purpose'] as const) expect(words(trust, 'recognized')).toMatchObject({ bad: true, accept: false })
    expect(words('expired', 'revoked').text).toContain('annulé')
    expect(words('verified', 'recognized', 'Illisible.')).toEqual({ text: 'Illisible.', bad: true, accept: false })
  })
})

describe('tri', () => {
  const r = (uid: number, name: string, subject: string, bytes = 0): Row => ({ ...view(), uid, from: { name, email: '' }, subject, date: uid, size: bytes })
  const rows = [r(3, 'Zoé', 'Re: devis', 5), r(2, 'Éric', 'Congés', 9), r(1, 'alain', 'Devis', 1)]
  const uids = (...a: Parameters<typeof sortRows>): number[] => sortRows(...a).map((x) => x.uid)
  it('ignore accents, majuscules et « Re: »', () => {
    expect([uids(rows, 'who'), uids(rows, 'subject'), uids(rows, 'size'), uids(rows, 'oldest')]).toEqual([[1, 2, 3], [2, 3, 1], [2, 3, 1], [1, 2, 3]])
    expect(sortRows(rows, 'date')).toBe(rows)
  })
})

describe('réponses', () => {
  it('répond à tous sans s’inclure', () => {
    const d = replyDraft(view(), 'all', ['moi@x.fr'], '')
    expect([d.to.map((p) => p.email), d.cc.map((p) => p.email), d.references]).toEqual([['zoe@x.fr'], ['leo@x.fr'], ['m0', 'm1']])
  })
  it('garde le chiffrement en répondant à un message chiffré', () => {
    const seal = { scheme: 'pgp' as const, encrypted: true, trust: 'known' as const, signer: [], fingerprint: '', issuer: '', authority: 'unchecked' as const, error: null }
    expect((['reply', 'all', 'forward'] as const).map((k) => replyDraft(view({ security: seal }), k, ['moi@x.fr'], '').protect)).toEqual(['encrypt', 'encrypt', 'encrypt'])
    expect(replyDraft(view(), 'reply', ['moi@x.fr'], '').protect).toBe('none')
  })
  it('échappe le texte cité', () => {
    expect(replyDraft(view(), 'reply', ['moi@x.fr'], '').html).toContain('&lt;b&gt;salut')
  })
  it('joint les fichiers au transfert seulement', () => {
    expect([replyDraft(view(), 'forward', [], '').forwarded.length, replyDraft(view(), 'reply', [], '').forwarded.length]).toEqual([1, 0])
  })
})

describe('invitations', () => {
  const invite = { title: 'Point & suite', start: { local: '2026-12-28T10:00:00', zone: 'Europe/Paris' }, end: { local: '2026-12-28T11:30:00', zone: 'Europe/Paris' }, place: 'Salle 2', organizer: '', cancelled: false, repeats: false, part: 'p1' }
  it('convertit les fuseaux, heure d’été comprise', () => {
    expect(instant(invite.start).toISOString()).toBe('2026-12-28T09:00:00.000Z')
    expect(instant({ local: '2026-07-01T10:00:00', zone: 'Europe/Paris' }).toISOString()).toBe('2026-07-01T08:00:00.000Z')
    expect(instant({ local: '2026-07-01T10:00:00', zone: 'America/New_York' }).toISOString()).toBe('2026-07-01T14:00:00.000Z')
    expect(instant({ local: '2026-03-29T03:30:00', zone: 'Europe/Paris' }).toISOString()).toBe('2026-03-29T01:30:00.000Z')
    expect(+instant({ local: '2026-07-01T10:00:00', zone: 'Nulle/Part' })).toBe(+new Date('2026-07-01T10:00:00'))
  })
  it('prépare la page de Google Agenda', () => {
    expect(googleEvent(invite)).toContain('text=Point+%26+suite&dates=20261228T090000Z%2F20261228T103000Z')
    expect(googleEvent({ ...invite, start: { local: '2027-01-01', zone: null }, end: null })).toContain('dates=20270101%2F20270102')
  })
  it('écrit une journée entière sur plusieurs jours', () => {
    expect(inviteDates({ ...invite, start: { local: '2027-01-01', zone: null }, end: { local: '2027-01-02', zone: null } })).toBe('vendredi 1 janvier 2027, toute la journée')
    expect(inviteDates({ ...invite, start: { local: '2027-01-01', zone: null }, end: { local: '2027-01-04', zone: null } })).toBe('du vendredi 1 janvier 2027 au dimanche 3 janvier 2027')
  })
})

describe('signatures', () => {
  it('préfère la mise en forme et échappe le texte simple', () => {
    expect(signatureOf({ signature: 'A <b>\nB', signatureHtml: '' })).toBe('<p>A &lt;b&gt;<br>B</p>')
    expect(signatureOf({ signature: 'A', signatureHtml: '<b>A</b>' })).toBe('<b>A</b>')
  })
})
