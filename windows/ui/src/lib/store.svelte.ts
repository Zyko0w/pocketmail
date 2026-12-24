// État de l'application. Les listes sont en `$state.raw` : remplacées, jamais mutées.
import { listen } from '@tauri-apps/api/event'
import { SvelteMap, SvelteSet } from 'svelte/reactivity'
import {
  api, errorText, type Account, type Cursor, type Draft, type Failure, type Folder, type MailEvent, type MsgRef, type Person,
  type Picked, type Role, type Row, type Rule, type Settings, type Source
} from './api'
import type { IconName } from './icons'
import { emptyDraft, escapeHtml, key, parseSearch, ref } from './format'

export type View = { kind: 'role', role: Role } | { kind: 'folder', account: string, path: string }
export interface Toast { id: number, text: string, bad?: boolean, action?: { label: string, run: () => void } }
export interface Ask { title: string, text?: string, ok: string, danger?: boolean, input?: string }
export interface Menu { x: number, y: number, items: { name: string, icon: IconName, danger?: boolean, run: () => unknown }[] }
export interface Compose { draft: Draft, files: Picked[] }

export const TAGS = [
  { id: '$label1', name: 'Important', color: 'var(--tag-1)' },
  { id: '$label2', name: 'Travail', color: 'var(--tag-2)' },
  { id: '$label3', name: 'Personnel', color: 'var(--tag-3)' },
  { id: '$label4', name: 'À faire', color: 'var(--tag-4)' },
  { id: '$label5', name: 'Plus tard', color: 'var(--tag-5)' }
]
export const tagOf = (id: string) => TAGS.find((t) => t.id === id) ?? { id, name: id, color: 'var(--text-muted)' }

export const ROLE_NAMES: Record<Role, string> = {
  inbox: 'Boîte de réception', flagged: 'Suivis', drafts: 'Brouillons', sent: 'Envoyés', archive: 'Archives',
  junk: 'Indésirables', trash: 'Corbeille', all: 'Tous les messages'
}
export const folderName = (f: Folder): string => f.role ? ROLE_NAMES[f.role] : f.segments.at(-1) ?? f.path

const PAGE = 60
/** Au-delà, une sélection devient lente et risquée : on s'arrête et on le dit. */
const MAX_PICKED = 2000

class Store {
  accounts = $state.raw<Account[]>([])
  settings = $state.raw<Settings | null>(null)
  rules = $state.raw<Rule[]>([])
  version = ''
  executable = ''
  autostart = $state(false)
  started = $state(false)

  screen = $state<'mail' | 'settings'>('mail')
  settingsTab = $state('accounts')
  view = $state.raw<View>({ kind: 'role', role: 'inbox' })
  folders = new SvelteMap<string, Folder[]>()
  status = new SvelteMap<string, { online: boolean, code: string | null, message: string | null }>()

  rows = $state.raw<Row[]>([])
  next = $state.raw<Cursor[] | null>(null)
  loading = $state(false)
  search = $state('')
  filter = $state<'all' | 'unread' | 'flagged'>('all')
  listError = $state('')

  open = $state.raw<Row | null>(null)
  picked = new SvelteSet<string>()
  compose = $state.raw<Compose | null>(null)
  adding = $state.raw<Account | true | null>(null)
  palette = $state<'command' | 'move' | null>(null)
  menu = $state.raw<Menu | null>(null)
  toasts = $state.raw<Toast[]>([])
  asking = $state.raw<(Ask & { done: (v: string | null) => void }) | null>(null)

  #ticket = 0
  #toast = 0
  #sent = new Map<string, Compose>()
  #timers = new Map<string, ReturnType<typeof setTimeout>>()

  /** Messages visés par une action : la sélection, sinon le message ouvert. */
  targets = $derived.by(() => {
    if (this.picked.size) return this.rows.filter((r) => this.picked.has(key(r)))
    return this.open ? [this.open] : []
  })

  inbox = $derived.by(() => this.accounts.reduce((n, a) => n + this.unread(a.id, 'inbox'), 0))

  title = $derived.by(() => {
    const v = this.view
    if (v.kind === 'role') return ROLE_NAMES[v.role]
    const f = this.folders.get(v.account)?.find((f) => f.path === v.path)
    return f ? folderName(f) : 'Dossier'
  })

  account (id: string): Account | undefined { return this.accounts.find((a) => a.id === id) }
  unread (id: string, role: Role): number { return this.folders.get(id)?.find((f) => f.role === role)?.unread ?? 0 }

  async start (): Promise<void> {
    await this.reload()
    this.started = true
    await listen<MailEvent>('mail', (e) => this.#onMail(e.payload))
    await listen<{ id: string, warning: string | null, error: Failure | null }>('sent', (e) => this.#onSent(e.payload))
    await listen('compose', () => this.write())
    await api.ready()
    // Au retour de veille, les connexions sont mortes sans que rien ne l'ait signalé.
    let last = Date.now()
    setInterval(() => {
      if (Date.now() - last > 90_000) this.run(async () => { await api.reconnect(); await this.refresh() })
      last = Date.now()
    }, 20_000)
    setInterval(() => this.accounts.forEach((a) => this.loadFolders(a.id)), 180_000)
  }

  async reload (): Promise<void> {
    const b = await api.bootstrap()
    this.accounts = b.accounts
    this.settings = b.settings
    this.rules = b.rules
    this.version = b.version
    this.executable = b.executable
    this.autostart = b.autostart
    for (const id of this.folders.keys()) if (!this.account(id)) this.folders.delete(id)
    void this.refresh()
    await Promise.all(this.accounts.filter((a) => a.enabled).map((a) => this.loadFolders(a.id)))
    if (this.view.kind === 'folder' && !this.account(this.view.account)) this.go({ kind: 'role', role: 'inbox' })
  }

  async loadFolders (id: string): Promise<void> {
    try {
      this.folders.set(id, await api.folders(id, true))
      void api.setUnread(this.inbox)
    } catch (e) {
      this.status.set(id, { online: false, code: (e as Failure).code ?? null, message: errorText(e) })
    }
  }

  // ---- Notifications ----

  toast (text: string, opts: { bad?: boolean, action?: Toast['action'], ms?: number } = {}): number {
    const id = ++this.#toast
    this.toasts = [...this.toasts.slice(-3), { id, text, bad: opts.bad, action: opts.action }]
    setTimeout(() => this.dismiss(id), opts.ms ?? (opts.bad ? 8000 : 3500))
    return id
  }

  dismiss (id: number): void { this.toasts = this.toasts.filter((t) => t.id !== id) }

  /** Exécute et signale l'erreur ; renvoie `true` en cas de succès. */
  async run (f: () => Promise<unknown>): Promise<boolean> {
    try { await f(); return true } catch (e) { this.toast(errorText(e), { bad: true }); return false }
  }

  /** Question à l'utilisateur ; `null` s'il annule. (`confirm()` ne bloque pas dans Tauri.) */
  ask (q: Ask): Promise<string | null> {
    this.asking?.done(null)
    return new Promise((resolve) => {
      this.asking = { ...q, done: (v) => { this.asking = null; resolve(v) } }
    })
  }

  // ---- Liste ----

  go (view: View): void {
    this.view = view
    this.screen = 'mail'
    this.search = ''
    this.filter = 'all'
    this.open = null
    this.rows = []
    void this.refresh()
  }

  async sources (v = this.view): Promise<Source[]> {
    if (v.kind === 'folder') return [{ account: v.account, folder: v.path }]
    const active = this.accounts.filter((a) => a.enabled)
    // « Suivis » n'existe pas partout : on le recompose à partir des boîtes de réception.
    if (v.role === 'inbox' || v.role === 'flagged') return active.map((a) => ({ account: a.id, folder: 'INBOX' }))
    const all = await Promise.all(active.map(async (a) => {
      const list = this.folders.get(a.id) ?? await api.folders(a.id, false).catch(() => [])
      const f = list.find((f) => f.role === v.role) ?? (v.role === 'archive' ? list.find((f) => f.role === 'all') : undefined)
      return f ? [{ account: a.id, folder: f.path }] : []
    }))
    return all.flat()
  }

  #query () {
    const q = parseSearch(this.search)
    if (this.filter === 'unread') q.unread = true
    if (this.filter === 'flagged' || (this.view.kind === 'role' && this.view.role === 'flagged')) q.flagged = true
    return q
  }

  async refresh (): Promise<void> {
    const ticket = ++this.#ticket
    this.loading = true
    this.listError = ''
    try {
      const page = await api.list(await this.sources(), null, this.#query(), PAGE)
      if (ticket !== this.#ticket) return
      this.rows = page.rows
      this.next = page.next
      const alive = new Set(page.rows.map(key))
      for (const k of this.picked) if (!alive.has(k)) this.picked.delete(k)
      this.listError = page.errors.map((e) => `${this.account(e.account)?.email ?? 'Compte'} : ${e.message}`).join('\n')
    } catch (e) {
      if (ticket === this.#ticket) this.listError = errorText(e)
    } finally {
      if (ticket === this.#ticket) this.loading = false
    }
  }

  async more (limit = PAGE): Promise<void> {
    if (this.loading || !this.next) return
    const ticket = this.#ticket
    this.loading = true
    try {
      const page = await api.list([], this.next, this.#query(), limit)
      if (ticket !== this.#ticket) return
      const seen = new Set(this.rows.map(key))
      this.rows = [...this.rows, ...page.rows.filter((r) => !seen.has(key(r)))]
      this.next = page.errors.length ? null : page.next
    } catch (e) {
      this.next = null
      this.toast(errorText(e), { bad: true })
    } finally {
      if (ticket === this.#ticket) this.loading = false
    }
  }

  /** Sélectionne toute la liste, y compris les messages pas encore chargés. */
  async selectAll (): Promise<void> {
    const ticket = this.#ticket
    const known = new Set<string>()
    const pick = (): void => { for (const k of this.rows.map(key)) if (!known.has(k)) { known.add(k); this.picked.add(k) } }
    pick()
    while (this.next && this.rows.length < MAX_PICKED) {
      if (this.loading) await new Promise((resolve) => setTimeout(resolve, 50))
      else await this.more(200)
      // Sélection annulée, action lancée ou dossier changé entre-temps.
      if (ticket !== this.#ticket || !this.picked.size) return
      pick()
    }
    if (this.next) this.toast(`Les ${this.picked.size} messages les plus récents sont sélectionnés.`)
  }

  /** Regroupe les rafales d'événements en un seul rafraîchissement. */
  #later (id: string, f: () => void, ms = 600): void {
    clearTimeout(this.#timers.get(id))
    this.#timers.set(id, setTimeout(f, ms))
  }

  #touches (account: string): boolean {
    return this.view.kind === 'role' || this.view.account === account
  }

  #onMail (e: MailEvent): void {
    if (e.type === 'status') {
      this.status.set(e.account, e)
      return
    }
    this.#later(`f${e.account}`, () => void this.loadFolders(e.account))
    // Une liste déroulée ou une sélection en cours n'est pas bousculée par un nouveau message.
    if (this.#touches(e.account) && this.rows.length <= PAGE) this.#later('list', () => { if (!this.picked.size) void this.refresh() })
  }

  // ---- Actions ----

  #patch (list: Row[], f: (r: Row) => Row): void {
    const ids = new Set(list.map(key))
    this.rows = this.rows.map((r) => ids.has(key(r)) ? f(r) : r)
    if (this.open && ids.has(key(this.open))) this.open = f(this.open)
  }

  async mark (list: Row[], flag: string, on: boolean): Promise<void> {
    if (!list.length) return
    const before = this.rows
    this.#patch(list, (r) => {
      if (flag === 'seen') return { ...r, seen: on }
      if (flag === 'flagged') return { ...r, flagged: on }
      return { ...r, tags: on ? [...r.tags.filter((t) => t !== flag), flag] : r.tags.filter((t) => t !== flag) }
    })
    if (!await this.run(() => api.mark(list.map(ref), flag, on))) this.rows = before
    for (const a of new Set(list.map((r) => r.account))) this.#later(`f${a}`, () => void this.loadFolders(a))
  }

  viewRole (v = this.view): Role | null {
    return v.kind === 'role' ? v.role : this.folders.get(v.account)?.find((f) => f.path === v.path)?.role ?? null
  }

  unreadIn (v: View): number {
    if (v.kind === 'role') return this.accounts.reduce((n, a) => n + this.unread(a.id, v.role), 0)
    return this.folders.get(v.account)?.find((f) => f.path === v.path)?.unread ?? 0
  }

  async readAll (v: View, name: string): Promise<void> {
    if (await this.ask({ title: 'Tout marquer comme lu ?', text: `Tous les messages de « ${name} », même ceux qui ne sont pas affichés.`, ok: 'Marquer comme lus' }) === null) return
    await this.run(async () => {
      const from = await this.sources(v)
      const n = await api.readAll(from)
      this.#patch(this.rows.filter((r) => from.some((s) => s.account === r.account && s.folder === r.folder)), (r) => ({ ...r, seen: true }))
      this.toast(n > 1 ? `${n} messages marqués comme lus` : n ? 'Message marqué comme lu' : 'Tout était déjà lu')
      for (const s of from) void this.loadFolders(s.account)
    })
  }

  async empty (v: View, name: string): Promise<void> {
    const role = this.viewRole(v)
    if ((role !== 'trash' && role !== 'junk') || await this.ask({ title: `Vider « ${name} » ?`, text: 'Tous les messages de ce dossier seront effacés définitivement.', ok: 'Vider', danger: true }) === null) return
    const ids = v.kind === 'folder' ? [v.account] : this.accounts.filter((a) => a.enabled).map((a) => a.id)
    await this.run(async () => { for (const id of ids) await api.empty(id, role) })
    this.open = null
    await this.refresh()
    for (const id of ids) void this.loadFolders(id)
  }

  /** Retire tout de suite de la liste, puis agit ; en cas d'échec, la liste est rechargée. */
  async #leave (list: Row[], done: string, act: (refs: MsgRef[]) => Promise<unknown>): Promise<void> {
    if (!list.length) return
    const ids = new Set(list.map(key))
    const at = this.rows.findIndex((r) => ids.has(key(r)))
    const wasOpen = this.open && ids.has(key(this.open))
    this.rows = this.rows.filter((r) => !ids.has(key(r)))
    this.picked.clear()
    // Enchaîner sur le message suivant, comme dans tout client de bureau.
    if (wasOpen) this.open = this.rows[Math.min(at, this.rows.length - 1)] ?? null
    if (await this.run(() => act(list.map(ref)))) this.toast(list.length > 1 ? `${list.length} messages ${done}s` : `Message ${done}`)
    else void this.refresh()
    for (const a of new Set(list.map((r) => r.account))) this.#later(`f${a}`, () => void this.loadFolders(a))
    if (this.rows.length < 20 && this.next) void this.more()
  }

  #roleOf (r: Row): Role | null { return this.folders.get(r.account)?.find((f) => f.path === r.folder)?.role ?? null }

  toRole (list: Row[], role: 'archive' | 'junk' | 'inbox'): Promise<void> {
    const done = { archive: 'archivé', junk: 'signalé', inbox: 'remis en réception' }[role]
    return this.#leave(list, done, (m) => api.moveToRole(m, role))
  }

  async trash (list: Row[]): Promise<void> {
    if (!list.length) return
    const inTrash = list.filter((r) => this.#roleOf(r) === 'trash')
    if (!inTrash.length) return this.#leave(list, 'supprimé', (m) => api.moveToRole(m, 'trash'))
    const what = inTrash.length > 1 ? `ces ${inTrash.length} messages` : 'ce message'
    if (await this.ask({ title: `Effacer ${what} ?`, text: 'Cette action est définitive.', ok: 'Effacer', danger: true }) === null) return
    return this.#leave(inTrash, 'effacé', (m) => api.purge(m))
  }

  moveTo (list: Row[], account: string, path: string): Promise<void> | undefined {
    if (list.some((r) => r.account !== account)) {
      this.toast('Un message ne se déplace que dans son propre compte.', { bad: true })
      return
    }
    return this.#leave(list, 'déplacé', (m) => api.moveMessages(m, path))
  }

  async saveSettings (patch: Partial<Settings>): Promise<void> {
    if (!this.settings) return
    const before = this.settings
    this.settings = { ...before, ...patch }
    if (!await this.run(() => api.setSettings($state.snapshot(this.settings) as Settings))) this.settings = before
  }

  // ---- Rédaction ----

  write (to: Person[] = [], subject = ''): void {
    const v = this.view
    const a = (v.kind === 'folder' ? this.account(v.account) : undefined) ?? this.accounts[0]
    if (!a) { this.adding = true; return }
    const d = emptyDraft(a.id, a.email)
    const sign = a.signature ? `<p>${escapeHtml(a.signature).replaceAll('\n', '<br>')}</p>` : ''
    this.edit({ draft: { ...d, to, subject, html: `<p><br></p>${sign}` }, files: [] })
  }

  edit (c: Compose): void {
    if (this.compose) { this.toast('Terminez ou enregistrez d’abord le message en cours.', { bad: true }); return }
    this.compose = c
    void api.setBusy(true)
  }

  closeCompose (): void {
    this.compose = null
    void api.setBusy(false)
  }

  async send (c: Compose): Promise<boolean> {
    return await this.run(async () => {
      const id = await api.send(c.draft, c.files.map((f) => f.id))
      this.closeCompose()
      const secs = this.settings?.undoSendSecs ?? 0
      this.#sent.set(id, c)
      if (!secs) return
      this.toast('Envoi en cours…', {
        ms: secs * 1000,
        action: {
          label: 'Annuler',
          run: () => void this.run(async () => {
            if (!await api.cancelSend(id)) return this.toast('Trop tard, le message est parti.', { bad: true })
            this.#sent.delete(id)
            this.edit(c)
          })
        }
      })
    })
  }

  #onSent (o: { id: string, warning: string | null, error: Failure | null }): void {
    const c = this.#sent.get(o.id)
    this.#sent.delete(o.id)
    if (o.error) {
      this.toast(`Non envoyé. ${o.error.message}`, { bad: true, ms: 60_000, action: c && { label: 'Rouvrir', run: () => this.edit(c) } })
      return
    }
    if (c) {
      void api.releaseFiles(c.files.map((f) => f.id))
      if (c.draft.replied) {
        const k = key(c.draft.replied)
        this.rows = this.rows.map((r) => key(r) === k ? { ...r, answered: true } : r)
      }
    }
    this.toast(o.warning ?? 'Message envoyé', { bad: !!o.warning })
  }
}

export const store = new Store()
