// Données fictives pour développer l'interface dans un navigateur. Exclu de l'application.
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks'
import type { Account, Folder, MsgRef, Query, Role, Row, Settings, Source } from './api'

const server = (host: string, port: number) => ({ host, port, security: 'tls' as const })
const account = (id: string, email: string, label: string, color: string): Account => ({
  id, email, name: 'Camille Martin', label, color, username: email, auth: 'password', imap: server(`imap.${email.split('@')[1]}`, 993),
  smtp: server(`smtp.${email.split('@')[1]}`, 465), signature: 'Camille', aliases: [], roles: {}, enabled: true, needsAuth: false
})
const accounts = [account('a', 'camille@gmail.com', 'Perso', '#2f6af5'), account('b', 'c.martin@studio-nord.fr', 'Studio Nord', '#e59a2f')]
const settings: Settings = {
  theme: (new URLSearchParams(location.search).get('theme') ?? 'dark') as Settings['theme'], density: 'comfortable', layout: 'columns', threads: true,
  remoteImages: false, trustedSenders: [], markReadSecs: 1, undoSendSecs: 10, notifications: true, closeToTray: true, googleClientId: '', microsoftClientId: '',
  mcp: { enabled: true, organize: true, send: 'drafts', hiddenAccounts: [] }
}
const roles: [Role | null, string][] = [['inbox', 'INBOX'], ['drafts', 'Drafts'], ['sent', 'Sent'], ['archive', 'Archive'], ['junk', 'Junk'], ['trash', 'Trash'], [null, 'Factures'], [null, 'Voyages']]

const lines: [string, string, string, string][] = [
  ['Inès Caron', 'ines@studio-nord.fr', 'Maquettes de la page d’accueil', 'b'], ['SNCF Connect', 'info@sncf.fr', 'Votre billet Paris → Lyon du 28 décembre', 'a'],
  ['Hugo Petit', 'hugo@studio-nord.fr', 'Re: Maquettes de la page d’accueil', 'b'], ['Free Mobile', 'factures@free.fr', 'Votre facture de décembre est disponible', 'a'],
  ['Maman', 'maman@orange.fr', 'Menu du réveillon', 'a'], ['Banque', 'alerte@banque-secure.info', 'Votre compte sera suspendu', 'a'],
  ['Lettre Design', 'hello@lettre.design', 'Dix interfaces à étudier cette semaine', 'a'], ['Léa Robin', 'lea@client.fr', 'Devis signé', 'b']
]
const rows: Row[] = Array.from({ length: 240 }, (_, i) => {
  const [name, email, subject, a] = lines[i % lines.length] as [string, string, string, string]
  const n = 240 - i
  return {
    account: a, folder: 'INBOX', uid: n, from: { name, email }, to: [{ name: 'Camille Martin', email: accounts.find((x) => x.id === a)?.email ?? '' }], cc: [],
    subject: i < lines.length ? subject : `${subject} (${n})`, date: Date.now() / 1000 - i * 5200, size: 18_000, messageId: `m${i}`, references: i === 0 ? ['m2'] : [],
    hasAttachments: i % 4 === 0, isList: i % 8 === 6, seen: i > 4 && i % 7 !== 0, flagged: i === 4, answered: i === 7, draft: false, tags: i === 0 ? ['$label2'] : i === 7 ? ['$label3'] : []
  }
})
const html = `<p>Bonjour Camille,</p><p>Voici la <b>nouvelle version</b> des maquettes. J’ai simplifié l’en-tête et réduit le nombre d’étapes de l’inscription.</p><ul><li>Accueil : une seule action principale</li><li>Tarifs : trois offres au lieu de cinq</li></ul><p>Tu peux tout voir ici : <a href="https://exemple.fr/maquettes">exemple.fr/maquettes</a></p><p>À demain,<br>Inès</p>`

export function installDemo (): void {
  mockWindows('main')
  const is = (m: MsgRef) => (r: Row): boolean => r.account === m.account && r.uid === m.uid
  const handlers: Record<string, (a: any) => unknown> = {
    bootstrap: () => ({ accounts: location.search.includes('vide') ? [] : accounts, settings, rules: [], version: '0.1.0', executable: 'C:\\Users\\Camille\\AppData\\Local\\Pocket Mail\\pocketmail.exe', autostart: false }),
    folders: ({ account }: { account: string }): Folder[] => roles.map(([role, path]) => ({ path, segments: [path], delimiter: '/', role, selectable: true, total: 9, unread: path === 'INBOX' ? rows.filter((r) => r.account === account && !r.seen).length : 0 })),
    list: ({ sources, cursors, query, limit }: { sources: Source[], cursors: { before: number }[] | null, query: Query, limit: number }) => {
      const start = cursors?.[0]?.before ?? 0
      const src = cursors ? accounts.map((a) => ({ account: a.id, folder: 'INBOX' })) : sources
      const all = rows.filter((r) => src.some((s) => s.account === r.account && s.folder === r.folder) && (!query.unread || !r.seen) && (!query.flagged || r.flagged) && (!query.text || `${r.subject} ${r.from.name}`.toLowerCase().includes(query.text.toLowerCase())))
      return { rows: all.slice(start, start + limit), next: start + limit < all.length ? [{ source: src[0], before: start + limit }] : null, errors: [] }
    },
    message: ({ message }: { message: MsgRef }) => {
      const r = rows.find(is(message)) as Row
      const bank = r.from.name === 'Banque'
      return { ...r, replyTo: [], html: bank ? '<p>Cliquez : <a href="https://voleur.example/x">www.banque.fr</a></p>' : html, text: '', blockedImages: r.isList ? 3 : 0, unsubscribe: r.isList ? { url: 'https://lettre.design/x', mailto: null } : null, dmarc: bank ? 'fail' : 'pass',
        attachments: r.hasAttachments ? [{ part: '2', name: 'maquettes-v3.pdf', mime: 'application/pdf', size: 2_400_000, inline: false }] : [] }
    },
    mark: ({ messages, flag, on }: { messages: MsgRef[], flag: string, on: boolean }) => { for (const m of messages) { const r = rows.find(is(m)); if (r && flag === 'seen') r.seen = on; if (r && flag === 'flagged') r.flagged = on } },
    read_all: ({ sources }: { sources: Source[] }) => rows.filter((r) => !r.seen && sources.some((s) => s.account === r.account && s.folder === r.folder)).map((r) => { r.seen = true }).length,
    move_to_role: ({ messages }: { messages: MsgRef[] }) => { for (const m of messages) rows.splice(rows.findIndex(is(m)), 1) },
    move_messages: ({ messages, folder }: { messages: MsgRef[], folder: string }) => { for (const m of messages) (rows.find(is(m)) as Row).folder = folder },
    clean_html: ({ html }: { html: string }) => html, suggest: () => [{ name: 'Inès Caron', email: 'ines@studio-nord.fr' }], set_settings: () => null, set_rules: () => null,
    save_draft: () => ({ account: 'a', folder: 'Drafts', uid: 1 }), send: () => 'x1', cancel_send: () => true,
    discover: ({ email }: { email: string }) => ({ name: 'Gmail', imap: server('imap.gmail.com', 993), smtp: server('smtp.gmail.com', 465), username: email, auth: ['google', 'password'], ready: ['google'], hint: 'Activez la validation en deux étapes, puis créez un mot de passe d’application.', helpUrl: 'https://myaccount.google.com/apppasswords', certain: true })
  }
  mockIPC((cmd, args) => (handlers[cmd] ?? (() => null))(args), { shouldMockEvents: true })
}
