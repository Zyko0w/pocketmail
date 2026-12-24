// Types et appels vers le cœur Rust (core/src/model.rs).
import { invoke } from '@tauri-apps/api/core'

export type Role = 'inbox' | 'flagged' | 'drafts' | 'sent' | 'archive' | 'junk' | 'trash' | 'all'
export type AuthKind = 'password' | 'google' | 'microsoft'
export interface Server { host: string, port: number, security: 'tls' | 'starttls' | 'none' }
export interface Account {
  id: string, email: string, name: string, label: string, color: string, username: string, auth: AuthKind
  imap: Server, smtp: Server, signature: string, aliases: string[], roles: Record<string, string>
  enabled: boolean, needsAuth: boolean
}
export interface Settings {
  theme: 'system' | 'light' | 'dark', density: 'comfortable' | 'compact', layout: 'columns' | 'rows'
  threads: boolean, remoteImages: boolean, trustedSenders: string[], markReadSecs: number, undoSendSecs: number
  notifications: boolean, closeToTray: boolean, googleClientId: string, microsoftClientId: string
  mcp: { enabled: boolean, organize: boolean, send: 'off' | 'drafts' | 'send', hiddenAccounts: string[] }
}
export type RuleOp = 'contains' | 'not_contains' | 'is' | 'starts_with' | 'ends_with' | 'regex'
export type RuleAction = { type: 'move' | 'tag', value: string } | { type: 'mark_read' | 'flag' | 'archive' | 'trash' | 'junk' }
export interface Rule {
  id: string, name: string, enabled: boolean, account: string | null, all: boolean
  conditions: { field: 'from' | 'to' | 'subject', op: RuleOp, value: string }[]
  actions: RuleAction[]
}
export interface Bootstrap { accounts: Account[], settings: Settings, rules: Rule[], version: string, executable: string, autostart: boolean }
export interface Folder { path: string, segments: string[], delimiter: string, role: Role | null, selectable: boolean, unread: number, total: number }
export interface Person { name: string, email: string }
export interface MsgRef { account: string, folder: string, uid: number }
export interface Source { account: string, folder: string }
export interface Row extends MsgRef {
  from: Person, to: Person[], cc: Person[], subject: string, date: number, size: number, messageId: string, references: string[]
  hasAttachments: boolean, isList: boolean, seen: boolean, flagged: boolean, answered: boolean, draft: boolean, tags: string[]
}
export interface Attachment { part: string, name: string, mime: string, size: number, inline: boolean }
export interface MessageView extends Row {
  replyTo: Person[], html: string | null, text: string, attachments: Attachment[], blockedImages: number
  unsubscribe: { url: string | null, mailto: string | null } | null, dmarc: string | null
}
export interface Query {
  text?: string, from?: string, to?: string, subject?: string, body?: string, since?: string, before?: string
  unread?: boolean, flagged?: boolean, attachments?: boolean, tag?: string, regex?: string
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
  inReplyTo: string | null, references: string[], forwarded: Forwarded[], replied: MsgRef | null, draft: MsgRef | null
}
export interface Failure { code: string, message: string }
export type MailEvent =
  | { type: 'arrived', account: string, rows: Row[] }
  | { type: 'changed', account: string }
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
  removeAccount: (id: string) => invoke('remove_account', { id }),
  reconnect: () => invoke('reconnect'),
  setSettings: (settings: Settings) => invoke('set_settings', { settings }),
  setGoogleSecret: (secret: string) => invoke('set_google_secret', { secret }),
  setRules: (rules: Rule[]) => invoke('set_rules', { rules }),
  runRules: (sources: Source[]) => invoke<number>('run_rules', { sources }),
  folders: (account: string, fresh: boolean) => invoke<Folder[]>('folders', { account, fresh }),
  createFolder: (account: string, parent: string | null, name: string) => invoke<string>('create_folder', { account, parent, name }),
  renameFolder: (account: string, path: string, name: string) => invoke('rename_folder', { account, path, name }),
  deleteFolder: (account: string, path: string) => invoke('delete_folder', { account, path }),
  list: (sources: Source[], cursors: Cursor[] | null, query: Query, limit: number) => invoke<Page>('list', { sources, cursors, query, limit }),
  message: (message: MsgRef, showImages: boolean) => invoke<MessageView>('message', { message, showImages }),
  source: (message: MsgRef) => invoke<string>('source', { message }),
  mark: (messages: MsgRef[], flag: string, on: boolean) => invoke('mark', { messages, flag, on }),
  readAll: (sources: Source[]) => invoke<number>('read_all', { sources }),
  moveMessages: (messages: MsgRef[], folder: string) => invoke('move_messages', { messages, folder }),
  moveToRole: (messages: MsgRef[], role: Role) => invoke('move_to_role', { messages, role }),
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
  openUrl: (url: string) => invoke('open_url', { url })
}
