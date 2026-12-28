// Types et appels vers le cœur Rust (core/src/model.rs).
import { invoke } from '@tauri-apps/api/core'

export type Role = 'inbox' | 'flagged' | 'drafts' | 'sent' | 'archive' | 'junk' | 'trash' | 'all'
export type AuthKind = 'password' | 'google' | 'microsoft'
export interface Server { host: string, port: number, security: 'tls' | 'starttls' | 'none' }
export interface Account {
  id: string, email: string, name: string, label: string, color: string, username: string, auth: AuthKind
  imap: Server, smtp: Server, signature: string, signatureHtml: string, clientId: string, aliases: string[], roles: Record<string, string>
  enabled: boolean, needsAuth: boolean
}
export interface Settings {
  theme: 'system' | 'light' | 'dark', density: 'comfortable' | 'compact', layout: 'columns' | 'rows'
  threads: boolean, remoteImages: boolean, checkRevocation: boolean, trustedSenders: string[], markReadSecs: number, undoSendSecs: number
  notifications: boolean, saveBattery: boolean, closeToTray: boolean, googleClientId: string, microsoftClientId: string
  mcp: { enabled: boolean, organize: boolean, send: 'off' | 'drafts' | 'send', hiddenAccounts: string[] }
  tags: Tag[], templates: Template[], favorites: Source[], watched: Source[]
  keepDays: number, keepMb: number, cleanLinks: boolean, checkUpdates: boolean, sidebarWidth: number, listWidth: number
}
export interface Tag { id: string, name: string, color: string }
export interface Template { id: string, name: string, subject: string, html: string }
export interface Later { id: string, kind: 'snooze' | 'send', account: string, folder: string, messageId: string, at: number, title: string }
export interface Due { item: Later, row: Row | null, error: string | null }
export interface Moved { account: string, from: string, to: string, first: number, ids: string[] }
export interface Sender { from: Person, count: number, unread: number, size: number, last: number, isList: boolean, sample: MsgRef, messages: MsgRef[] }
export type Unsubscribed = { type: 'done' } | { type: 'open', url: string }
export type Pending = { type: 'compose' } | { type: 'mailto', url: string } | { type: 'open', message: MsgRef } | { type: 'failed', draft: Draft, files: Picked[], message: string }
export type Scheme = 'pgp' | 'smime'
export type Protect = 'none' | 'sign' | 'encrypt'
export type Trust = 'none' | 'verified' | 'known' | 'new' | 'changed' | 'expired' | 'mismatch' | 'unknown' | 'invalid' | 'purpose'
/** Autorité d'un certificat S/MIME ; `unchecked` avec OpenPGP. */
export type Authority = 'unchecked' | 'recognized' | 'unreachable' | 'unknown' | 'revoked'
export interface Seal { scheme: Scheme, encrypted: boolean, trust: Trust, signer: string[], fingerprint: string, issuer: string, authority: Authority, error: string | null }
export interface OwnKey { email: string, scheme: Scheme, fingerprint: string, issuer: string, expires: number | null }
export interface ContactKey extends OwnKey { verified: boolean }
export interface Possible { sign: boolean, encrypt: boolean, scheme: Scheme | null, missing: string[] }
export type RuleField = 'from' | 'to' | 'cc' | 'subject' | 'body' | 'size' | 'attachment' | 'list'
export type RuleOp = 'contains' | 'not_contains' | 'is' | 'starts_with' | 'ends_with' | 'regex' | 'above' | 'below'
export type RuleAction = { type: 'move' | 'tag' | 'forward', value: string } | { type: 'mark_read' | 'flag' | 'archive' | 'trash' | 'junk' }
export interface Rule {
  id: string, name: string, enabled: boolean, account: string | null, all: boolean
  conditions: { field: RuleField, op: RuleOp, value: string }[]
  actions: RuleAction[]
  stop: boolean
}
export interface Bootstrap { accounts: Account[], settings: Settings, rules: Rule[], later: Later[], version: string, executable: string, autostart: boolean }
export interface Folder { path: string, segments: string[], delimiter: string, role: Role | null, selectable: boolean, unread: number, total: number }
export interface Person { name: string, email: string }
export interface MsgRef { account: string, folder: string, uid: number }
export interface Source { account: string, folder: string }
export interface Row extends MsgRef {
  from: Person, to: Person[], cc: Person[], subject: string, date: number, size: number, messageId: string, references: string[]
  hasAttachments: boolean, isList: boolean, seen: boolean, flagged: boolean, answered: boolean, draft: boolean, receiptSent: boolean, tags: string[]
}
export interface Attachment { part: string, name: string, mime: string, size: number, inline: boolean }
export interface MessageView extends Row {
  replyTo: Person[], html: string | null, text: string, attachments: Attachment[], blockedImages: number
  unsubscribe: { url: string | null, mailto: string | null, oneClick: boolean } | null, dmarc: string | null
  bcc: Person[], lookalike: string | null, security: Seal | null, invite: Invite | null
  /** Adresse qui demande une confirmation de lecture. */
  receipt: string | null
}
/** Date telle qu'écrite dans l'invitation ; sans fuseau, c'est l'heure du lecteur. */
export interface When { local: string, zone: string | null }
export interface Invite { title: string, start: When, end: When | null, place: string, organizer: string, cancelled: boolean, repeats: boolean, part: string }
export interface Query {
  text?: string, from?: string, to?: string, subject?: string, body?: string, since?: string, before?: string
  unread?: boolean, flagged?: boolean, attachments?: boolean, tag?: string, regex?: string
  /** Cherche aussi dans les messages chiffrés, sur cet appareil. */
  sealed?: boolean
}
export interface Cursor { source: Source, before: number }
export interface Page { rows: Row[], next: Cursor[] | null, errors: { account: string, code: string, message: string }[] }
export interface Provider {
  name: string, imap: Server, smtp: Server, username: string, auth: AuthKind[], ready: AuthKind[], hint: string, helpUrl: string | null, certain: boolean
}
export interface Picked { id: string, name: string, size: number }
export interface Forwarded { message: MsgRef, part: string, name: string, mime: string }
export interface Draft {
  account: string, from: string, to: Person[], cc: Person[], bcc: Person[], subject: string, html: string
  inReplyTo: string | null, references: string[], forwarded: Forwarded[], replied: MsgRef | null, draft: MsgRef | null, protect: Protect, receipt: boolean
}
export interface Failure { code: string, message: string }
export type MailEvent =
  | { type: 'arrived', account: string, rows: Row[] }
  | { type: 'changed', account: string }
  | { type: 'problem', account: string, message: string }
  | { type: 'status', account: string, online: boolean, code: string | null, message: string | null }

export const errorText = (e: unknown): string =>
  typeof e === 'object' && e !== null && 'message' in e ? String(e.message) : String(e)

export const api = {
  bootstrap: () => invoke<Bootstrap>('bootstrap'),
  ready: () => invoke('ready'),
  setBusy: (busy: boolean) => invoke('set_busy', { busy }),
  setUnread: (count: number) => invoke('set_unread', { count }),
  setAutostart: (on: boolean) => invoke('set_autostart', { on }),
  discover: (email: string) => invoke<Provider>('discover', { email }),
  addPasswordAccount: (account: Account, password: string) => invoke<Account>('add_password_account', { account, password }),
  addOauthAccount: (account: Account) => invoke<Account>('add_oauth_account', { account }),
  updateAccount: (account: Account) => invoke('update_account', { account }),
  orderAccounts: (ids: string[]) => invoke('order_accounts', { ids }),
  removeAccount: (id: string) => invoke('remove_account', { id }),
  setSettings: (settings: Settings) => invoke('set_settings', { settings }),
  setGoogleSecret: (client: string, secret: string) => invoke('set_google_secret', { client, secret }),
  setRules: (rules: Rule[]) => invoke('set_rules', { rules }),
  runRules: (sources: Source[]) => invoke<{ moved: number, problems: string[] }>('run_rules', { sources }),
  tryRule: (rule: Rule) => invoke<Row[]>('try_rule', { rule }),
  folders: (account: string, fresh: boolean) => invoke<Folder[]>('folders', { account, fresh }),
  createFolder: (account: string, parent: string | null, name: string) => invoke<string>('create_folder', { account, parent, name }),
  renameFolder: (account: string, path: string, name: string) => invoke('rename_folder', { account, path, name }),
  deleteFolder: (account: string, path: string) => invoke('delete_folder', { account, path }),
  list: (sources: Source[], cursors: Cursor[] | null, query: Query, limit: number) => invoke<Page>('list', { sources, cursors, query, limit }),
  message: (message: MsgRef, showImages: boolean) => invoke<MessageView>('message', { message, showImages }),
  source: (message: MsgRef) => invoke<string>('source', { message }),
  mark: (messages: MsgRef[], flag: string, on: boolean) => invoke('mark', { messages, flag, on }),
  readAll: (sources: Source[]) => invoke<number>('read_all', { sources }),
  moveMessages: (messages: MsgRef[], folder: string) => invoke<Moved[]>('move_messages', { messages, folder }),
  moveToRole: (messages: MsgRef[], role: Role) => invoke<Moved[]>('move_to_role', { messages, role }),
  undoMove: (moved: Moved[]) => invoke<number>('undo_move', { moved }),
  transfer: (messages: MsgRef[], account: string, folder: string) => invoke('transfer', { messages, account, folder }),
  cached: (sources: Source[]) => invoke<Row[]>('cached', { sources }),
  conversation: (message: MsgRef) => invoke<Row[]>('conversation', { message }),
  row: (message: MsgRef) => invoke<Row>('row', { message }),
  senders: (sources: Source[]) => invoke<Sender[]>('senders', { sources }),
  unsubscribe: (message: MsgRef) => invoke<Unsubscribed>('unsubscribe', { message }),
  later: () => invoke<Later[]>('later'),
  snooze: (messages: MsgRef[], at: number) => invoke('snooze', { messages, at }),
  schedule: (draft: Draft, attachments: string[], at: number) => invoke<Later>('schedule', { draft, attachments, at }),
  cancelLater: (id: string) => invoke('cancel_later', { id }),
  takePending: () => invoke<Pending[]>('take_pending'),
  defaultApps: () => invoke('default_apps'),
  storeUsage: () => invoke<number>('store_usage'),
  clearStore: () => invoke('clear_store'),
  preview: (message: MsgRef, part: string) => invoke<ArrayBuffer>('preview', { message, part }),
  openAttachment: (message: MsgRef, part: string, name: string) => invoke('open_attachment', { message, part, name }),
  saveAll: (message: MsgRef) => invoke<number>('save_all', { message }),
  purge: (messages: MsgRef[]) => invoke('purge', { messages }),
  empty: (account: string, role: Role) => invoke<number>('empty', { account, role }),
  cleanHtml: (html: string) => invoke<string>('clean_html', { html }),
  suggest: (text: string) => invoke<Person[]>('suggest', { text }),
  saveAttachment: (message: MsgRef, part: string, name: string) => invoke<boolean>('save_attachment', { message, part, name }),
  saveMessage: (message: MsgRef, name: string) => invoke<boolean>('save_message', { message, name }),
  pickFiles: () => invoke<Picked[]>('pick_files'),
  addFile: async (file: File) => invoke<Picked>('add_file', new Uint8Array(await file.arrayBuffer()), { headers: { 'x-name': encodeURIComponent(file.name) } }),
  releaseFiles: (ids: string[]) => invoke('release_files', { ids }),
  send: (draft: Draft, attachments: string[]) => invoke<string>('send', { draft, attachments }),
  cancelSend: (id: string) => invoke<boolean>('cancel_send', { id }),
  saveDraft: (draft: Draft, attachments: string[]) => invoke<MsgRef>('save_draft', { draft, attachments }),
  exportAccounts: (password: string) => invoke<boolean>('export_accounts', { password }),
  mailExport: (account: string, password: string) => invoke<string | null>('mail_export', { account, password }),
  importAccounts: (password: string) => invoke<number | null>('import_accounts', { password }),
  ownKeys: () => invoke<OwnKey[]>('own_keys'),
  contactKeys: () => invoke<ContactKey[]>('contact_keys'),
  createKey: (email: string) => invoke<OwnKey>('create_key', { email }),
  importOwnKey: (email: string, password: string) => invoke<OwnKey | null>('import_own_key', { email, password }),
  exportOwnKey: (email: string, scheme: Scheme, password: string | null) => invoke<boolean>('export_own_key', { email, scheme, password }),
  removeOwnKey: (email: string, scheme: Scheme) => invoke('remove_own_key', { email, scheme }),
  importContactKey: () => invoke<string[]>('import_contact_key'),
  importAttachedKey: (message: MsgRef, part: string) => invoke<string[]>('import_attached_key', { message, part }),
  answerReceipt: (message: MsgRef, send: boolean) => invoke('answer_receipt', { message, send }),
  acceptKey: (message: MsgRef) => invoke('accept_key', { message }),
  verifyContactKey: (email: string, scheme: Scheme, on: boolean) => invoke('verify_contact_key', { email, scheme, on }),
  removeContactKey: (email: string, scheme: Scheme) => invoke('remove_contact_key', { email, scheme }),
  possible: (from: string, to: string[]) => invoke<Possible>('possible', { from, to }),
  checkUpdate: () => invoke<{ version: string, notes: string } | null>('check_update'),
  installUpdate: () => invoke('install_update'),
  openUrl: (url: string) => invoke('open_url', { url })
}
