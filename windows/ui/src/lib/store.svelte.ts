// État de l'application. Les listes sont en `$state.raw` : remplacées, jamais mutées.
import { listen } from '@tauri-apps/api/event'
import { SvelteMap, SvelteSet } from 'svelte/reactivity'
import {
  api, errorText, type Account, type Cursor, type Draft, type Due, type Failure, type Folder, type Later, type MailEvent, type Moved,
  type MsgRef, type Page, type Pending, type Person, type Picked, type Role, type Row, type Rule, type Settings, type Source, type Tag
} from './api'
import type { IconName } from './icons'
import { emptyDraft, escapeHtml, key, moments, parsePeople, parseSearch, ref, remaining, signatureOf, soonDate, type Sort } from './format'

export type View = { kind: 'role', role: Role } | { kind: 'folder', account: string, path: string }
export interface Toast { id: number, text: string, bad?: boolean, action?: { label: string, run: () => void } }
export interface Ask { title: string, text?: string, ok: string, danger?: boolean, input?: string, type?: 'text' | 'datetime-local' }
export interface Menu { x: number, y: number, items: { name: string, icon: IconName, danger?: boolean, run: () => unknown }[] }
export interface Compose { draft: Draft, files: Picked[] }
export interface OpenCompose extends Compose { id: number, small: boolean }

export const tagOf = (id: string): Tag => store.settings?.tags.find((t) => t.id === id) ?? { id, name: id, color: 'var(--text-muted)' }

export const ROLE_NAMES: Record<Role, string> = {
  inbox: 'Boîte de réception', flagged: 'Suivis', drafts: 'Brouillons', sent: 'Envoyés', archive: 'Archives',
  junk: 'Indésirables', trash: 'Corbeille', all: 'Tous les messages'
}
export const folderName = (f: Folder): string => f.role ? ROLE_NAMES[f.role] : f.segments.at(-1) ?? f.path

const PAGE = 60
/** Au-delà, une sélection devient lente et risquée : on s'arrête et on le dit. */
const MAX_PICKED = 2000
/** Un tri porte sur les messages chargés : on en charge jusque-là. */
const MAX_SORTED = 1000
/** Dossiers interrogés au plus par compte quand on cherche partout. */
const MAX_SEARCHED = 40
const MAX_COMPOSE = 5

class Store {
  accounts = $state.raw<Account[]>([])
  settings = $state.raw<Settings | null>(null)
  rules = $state.raw<Rule[]>([])
  later = $state.raw<Later[]>([])
  version = ''
  executable = ''
  autostart = $state(false)
  started = $state(false)

  screen = $state<'mail' | 'settings' | 'cleanup' | 'later'>('mail')
  settingsTab = $state('accounts')
  view = $state.raw<View>({ kind: 'role', role: 'inbox' })
  folders = new SvelteMap<string, Folder[]>()
  status = new SvelteMap<string, { online: boolean, code: string | null, message: string | null }>()

  rows = $state.raw<Row[]>([])
  next = $state.raw<Cursor[] | null>(null)
  loading = $state(false)
  search = $state('')
  /** Recherche : tous les dossiers, ou seulement celui affiché. */
  everywhere = $state(true)
  filter = $state<'all' | 'unread' | 'flagged'>('all')
  listError = $state('')
  sort = $state<Sort>('date')
  /** Objets déchiffrés des messages ouverts, pour la liste. En mémoire seulement. */
  #subjects = new Map<string, string>()

  /** Messages dans l'ordre affiché : une conversation repliée ne compte que pour un. */
  order: Row[] = []
  open = $state.raw<Row | null>(null)
  picked = new SvelteSet<string>()
  composes = $state.raw<OpenCompose[]>([])
  /** Objet courant de chaque message en rédaction, pour les nommer quand ils sont repliés. */
  titles = new SvelteMap<number, string>()
  adding = $state.raw<Account | true | null>(null)
  palette = $state<'command' | 'move' | null>(null)
  menu = $state.raw<Menu | null>(null)
  toasts = $state.raw<Toast[]>([])
  asking = $state.raw<(Ask & { done: (v: string | null) => void }) | null>(null)

  #ticket = 0
  #toast = 0
  #compose = 0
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
    // La page a pu être rechargée : aucune rédaction n'est ouverte.
    void api.setBusy(false)
    await listen<MailEvent>('mail', (e) => this.#onMail(e.payload))
    await listen<{ id: string, warning: string | null, error: Failure | null, saved: MsgRef | null }>('sent', (e) => this.#onSent(e.payload))
    await listen<Due[]>('later', (e) => this.#onLater(e.payload))
    await listen('pending', () => void this.#takePending())
    await api.ready()
    await this.#takePending()
    // Retour de veille : Rust a rouvert les connexions, la liste est à relire.
    await listen('resumed', () => void this.refresh())
    setInterval(() => this.accounts.forEach((a) => this.loadFolders(a.id)), 180_000)
    setTimeout(() => void this.offerUpdate(), 5_000)
    setInterval(() => void this.offerUpdate(), 6 * 3_600_000)
  }

  async reload (): Promise<void> {
    const b = await api.bootstrap()
    this.accounts = b.accounts
    this.settings = b.settings
    this.rules = b.rules
    this.later = b.later ?? []
    this.version = b.version
    this.executable = b.executable
    this.autostart = b.autostart
    for (const id of this.folders.keys()) if (!this.account(id)) this.folders.delete(id)
    void this.refresh()
    await Promise.all(this.accounts.filter((a) => a.enabled).map((a) => this.loadFolders(a.id)))
    if (this.view.kind === 'folder' && !this.account(this.view.account)) this.go({ kind: 'role', role: 'inbox' })
  }

  /** Place un compte à la position donnée de la barre latérale. */
  async placeAccount (id: string, to: number): Promise<void> {
    const before = this.accounts
    const moved = this.account(id)
    if (!moved || before.indexOf(moved) === to) return
    this.accounts = before.filter((a) => a !== moved).toSpliced(to, 0, moved)
    if (!await this.run(() => api.orderAccounts(this.accounts.map((a) => a.id)))) this.accounts = before
  }

  async loadFolders (id: string): Promise<void> {
    try {
      this.folders.set(id, await api.folders(id, true))
      void api.setUnread(this.inbox)
    } catch (e) {
      this.status.set(id, { online: false, code: (e as Failure).code ?? null, message: errorText(e) })
    }
  }

  // ---- Mises à jour ----

  /** Propose une nouvelle version ; rien ne s'installe sans accord. */
  async offerUpdate (asked = false): Promise<void> {
    if (!asked && !this.settings?.checkUpdates) return
    let found: { version: string, notes: string } | null = null
    try { found = await api.checkUpdate() } catch (e) { if (asked) this.toast(errorText(e), { bad: true }); return }
    if (!found) { if (asked) this.toast('Pocket Mail est à jour'); return }
    this.toast(`Pocket Mail ${found.version} est disponible`, { ms: 60_000, action: { label: 'Mettre à jour', run: () => void this.update(found.version, found.notes) } })
  }

  async update (version: string, notes: string): Promise<void> {
    if (this.composes.length) { this.toast('Envoyez ou fermez d’abord vos messages en cours.', { bad: true }); return }
    if (await this.ask({ title: `Installer la version ${version} ?`, text: `${notes}\n\nPocket Mail se ferme quelques secondes, puis se relance.`, ok: 'Installer' }) === null) return
    this.toast('Téléchargement de la mise à jour…', { ms: 60_000 })
    await this.run(() => api.installUpdate())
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
    this.sort = 'date'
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

  /** Tous les dossiers utiles : sur Gmail, « Tous les messages » suffit et évite les doublons. */
  async #allSources (): Promise<Source[]> {
    const only = this.view.kind === 'folder' ? this.view.account : null
    const list = await Promise.all(this.accounts.filter((a) => a.enabled && (!only || a.id === only)).map(async (a) => {
      const folders = this.folders.get(a.id) ?? await api.folders(a.id, false).catch(() => [])
      const all = folders.find((f) => f.role === 'all')
      const found = all ? [all] : folders.filter((f) => f.selectable && !['trash', 'junk', 'drafts', 'flagged'].includes(f.role ?? ''))
        .sort((x, y) => Number(!x.role) - Number(!y.role)).slice(0, MAX_SEARCHED)
      return found.map((f) => ({ account: a.id, folder: f.path }))
    }))
    return list.flat()
  }

  #query () {
    const q = parseSearch(this.search, this.settings?.tags)
    if (this.filter === 'unread') q.unread = true
    // Le serveur ne peut pas lire les messages chiffrés : la recherche s'y fait ici.
    if (q.text || q.body || q.subject) q.sealed = true
    if (this.filter === 'flagged' || (this.view.kind === 'role' && this.view.role === 'flagged')) q.flagged = true
    return q
  }

  async refresh (): Promise<void> {
    const ticket = ++this.#ticket
    this.loading = true
    this.listError = ''
    try {
      const query = this.#query()
      const from = this.search && this.everywhere ? await this.#allSources() : await this.sources()
      // Affichage immédiat de ce qui est déjà connu, puis mise à jour par le serveur.
      if (!this.rows.length && !Object.keys(query).length) {
        const known = await api.cached(from).catch(() => [])
        if (ticket !== this.#ticket) return
        if (known?.length) this.rows = known.slice(0, PAGE)
      }
      const page = await api.list(from, null, query, PAGE)
      if (ticket !== this.#ticket) return
      this.rows = this.#named(page.rows)
      this.next = page.next
      const alive = new Set(page.rows.map(key))
      for (const k of this.picked) if (!alive.has(k)) this.picked.delete(k)
      this.listError = this.#problems(page)
    } catch (e) {
      if (ticket === this.#ticket) this.listError = errorText(e)
    } finally {
      if (ticket === this.#ticket) this.loading = false
    }
    if (this.sort !== 'date' && ticket === this.#ticket) await this.#fill()
  }

  #named (rows: Row[]): Row[] {
    if (!this.#subjects.size) return rows
    return rows.map((r) => { const subject = this.#subjects.get(key(r)); return subject === undefined ? r : { ...r, subject } })
  }

  /** Un message chiffré vient d'être ouvert : sa ligne prend son véritable objet. */
  reveal (r: Row, subject: string): void {
    if (r.subject === subject) return
    this.#subjects.set(key(r), subject)
    this.#patch([r], (x) => ({ ...x, subject }))
  }

  async sortBy (sort: Sort): Promise<void> {
    this.sort = sort
    if (sort !== 'date') await this.#fill()
  }

  /** Charge de quoi rendre le tri utile, sans vider une boîte de dix ans. */
  async #fill (): Promise<void> {
    const ticket = this.#ticket
    while (this.next && this.rows.length < MAX_SORTED && this.sort !== 'date' && ticket === this.#ticket) {
      if (this.loading) await new Promise((resolve) => setTimeout(resolve, 50))
      else await this.more(200)
    }
  }

  #problems (page: Page): string {
    return page.errors.map((e) => `${this.account(e.account)?.email ?? 'Compte'} : ${e.message}`).join('\n')
  }

  async more (limit = PAGE): Promise<void> {
    if (this.loading || !this.next) return
    const ticket = this.#ticket
    this.loading = true
    try {
      const page = await api.list([], this.next, this.#query(), limit)
      if (ticket !== this.#ticket) return
      const seen = new Set(this.rows.map(key))
      this.rows = [...this.rows, ...this.#named(page.rows.filter((r) => !seen.has(key(r))))]
      this.next = remaining(page)
      if (page.errors.length) this.listError = this.#problems(page)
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
    if (e.type === 'problem') {
      this.toast(e.message, { bad: true, ms: 15_000, action: { label: 'Voir les règles', run: () => { this.settingsTab = 'rules'; this.screen = 'settings' } } })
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

  async mark (list: Row[], flag: string, on: boolean, quiet = false): Promise<void> {
    if (!list.length) return
    const before = this.rows
    this.#patch(list, (r) => {
      if (flag === 'seen') return { ...r, seen: on }
      if (flag === 'flagged') return { ...r, flagged: on }
      return { ...r, tags: on ? [...r.tags.filter((t) => t !== flag), flag] : r.tags.filter((t) => t !== flag) }
    })
    // Hors ligne, un mail lu depuis la réserve ne doit pas afficher d'erreur.
    const done = quiet ? await api.mark(list.map(ref), flag, on).then(() => true, () => false) : await this.run(() => api.mark(list.map(ref), flag, on))
    if (!done) this.rows = before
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
  async #leave (list: Row[], done: [string, string], act: (refs: MsgRef[]) => Promise<Moved[] | void>): Promise<void> {
    if (!list.length) return
    const ids = new Set(list.map(key))
    const shown = this.order
    const at = shown.findIndex((r) => ids.has(key(r)))
    const wasOpen = this.open && ids.has(key(this.open))
    this.rows = this.rows.filter((r) => !ids.has(key(r)))
    this.picked.clear()
    // Enchaîner sur le message suivant, comme dans tout client de bureau.
    if (wasOpen) {
      const left = shown.filter((r) => !ids.has(key(r)))
      this.open = left[Math.min(Math.max(at, 0), left.length - 1)] ?? null
    }
    let moved: Moved[] = []
    if (await this.run(async () => { moved = await act(list.map(ref)) ?? [] })) {
      this.toast(list.length > 1 ? `${list.length} messages ${done[1]}` : `Message ${done[0]}`, moved.some((m) => m.ids.length) ? { ms: 8000, action: { label: 'Annuler', run: () => void this.#undo(moved) } } : {})
    } else void this.refresh()
    for (const a of new Set(list.map((r) => r.account))) this.#later(`f${a}`, () => void this.loadFolders(a))
    if (this.rows.length < 20 && this.next) void this.more()
  }

  async #undo (moved: Moved[]): Promise<void> {
    await this.run(async () => {
      const n = await api.undoMove(moved)
      this.toast(n > 1 ? `${n} messages remis à leur place` : n ? 'Message remis à sa place' : 'Rien à remettre', { bad: !n })
    })
    void this.refresh()
    for (const m of moved) void this.loadFolders(m.account)
  }

  #roleOf (r: Row): Role | null { return this.folders.get(r.account)?.find((f) => f.path === r.folder)?.role ?? null }

  toRole (list: Row[], role: 'archive' | 'junk' | 'inbox'): Promise<void> {
    const done = { archive: ['archivé', 'archivés'], junk: ['signalé', 'signalés'], inbox: ['remis en réception', 'remis en réception'] }[role] as [string, string]
    return this.#leave(list, done, (m) => api.moveToRole(m, role))
  }

  async trash (list: Row[]): Promise<void> {
    if (!list.length) return
    const inTrash = list.filter((r) => this.#roleOf(r) === 'trash')
    if (!inTrash.length) return this.#leave(list, ['supprimé', 'supprimés'], (m) => api.moveToRole(m, 'trash'))
    const what = inTrash.length > 1 ? `ces ${inTrash.length} messages` : 'ce message'
    if (await this.ask({ title: `Effacer ${what} ?`, text: 'Cette action est définitive.', ok: 'Effacer', danger: true }) === null) return
    return this.#leave(inTrash, ['effacé', 'effacés'], async (m) => { await api.purge(m) })
  }

  moveTo (list: Row[], account: string, path: string): Promise<void> | undefined {
    // Vers un autre compte : copie, puis original à la corbeille.
    if (list.some((r) => r.account !== account)) return this.#leave(list, ['déplacé', 'déplacés'], async (m) => { await api.transfer(m, account, path) })
    return this.#leave(list, ['déplacé', 'déplacés'], (m) => api.moveMessages(m, path))
  }

  // ---- Plus tard ----

  /** Propose des dates ; `null` si l'utilisateur renonce. */
  pickDate (x: number, y: number, title: string, run: (at: number) => unknown): void {
    const go = (d: Date): unknown => run(Math.round(d.getTime() / 1000))
    this.menu = {
      x, y,
      items: [...moments().map((m) => ({ name: `${m.name} · ${soonDate(m.at.getTime() / 1000)}`, icon: 'clock' as const, run: () => go(m.at) })), {
        name: 'Choisir une date…', icon: 'pencil', run: async () => {
          const soon = new Date(Date.now() + 3_600_000)
          const local = new Date(soon.getTime() - soon.getTimezoneOffset() * 60_000).toISOString().slice(0, 16)
          const v = await this.ask({ title, ok: 'Valider', input: local, type: 'datetime-local' })
          if (v) go(new Date(v))
        }
      }]
    }
  }

  snooze (list: Row[], x = innerWidth / 2 - 120, y = 120): void {
    if (list.length) this.pickDate(x, y, 'Me le rappeler le', async (at) => {
      await this.#leave(list, ['mis de côté', 'mis de côté'], async (m) => { await api.snooze(m, at) })
      this.later = await api.later()
    })
  }

  /** Modifier un message programmé annule son départ : il faut le dire. */
  async checkLater (): Promise<void> {
    const waiting = (l: Later[]): number => l.filter((x) => x.kind === 'send').length
    const before = waiting(this.later)
    if (!before) return
    this.later = await api.later().catch(() => this.later)
    if (waiting(this.later) < before) this.toast('Message modifié : son envoi programmé est annulé. Choisissez une nouvelle date.', { bad: true, ms: 10_000 })
  }

  async cancelLater (l: Later): Promise<void> {
    if (await this.run(() => api.cancelLater(l.id))) this.toast(l.kind === 'send' ? 'Envoi annulé, le message reste en brouillon' : 'Message remis en réception')
    this.later = await api.later()
    void this.refresh()
  }

  #onLater (list: Due[]): void {
    for (const d of list) {
      const title = d.item.title || '(sans objet)'
      if (d.error) this.toast(`${d.item.kind === 'send' ? 'Envoi programmé impossible' : 'Rappel impossible'} : ${title}. ${d.error}`, { bad: true, ms: 30_000 })
      else if (d.item.kind === 'send') this.toast(`Envoyé : ${title}`)
      else this.toast(`Rappel : ${title}`, { ms: 15_000, action: d.row ? { label: 'Ouvrir', run: () => { this.screen = 'mail'; this.open = d.row } } : undefined })
    }
    void api.later().then((l) => { this.later = l })
    void this.refresh()
  }

  /** Demandes venues de Windows : lien « mailto: », notification, menu près de l'horloge. */
  async #takePending (): Promise<void> {
    for (const p of await api.takePending() ?? []) await this.#serve(p)
  }

  async #serve (p: Pending): Promise<void> {
    if (p.type === 'compose') this.write()
    else if (p.type === 'mailto') this.mailto(p.url)
    else if (p.type === 'open') await this.run(async () => { this.open = await api.row(p.message); this.screen = 'mail' })
    else {
      this.edit({ draft: p.draft, files: p.files })
      this.toast(`Non envoyé. ${p.message}`, { bad: true, ms: 30_000 })
    }
  }

  mailto (href: string): void {
    try {
      const u = new URL(href)
      const get = (k: string): string => u.searchParams.get(k) ?? ''
      this.write([...parsePeople(decodeURIComponent(u.pathname)), ...parsePeople(get('to'))], get('subject'), { cc: parsePeople(get('cc')), body: get('body') })
    } catch { this.toast('Adresse illisible.', { bad: true }) }
  }

  // ---- Étiquettes, favoris ----

  pinned (s: Source): boolean { return !!this.settings?.favorites.some((f) => f.account === s.account && f.folder === s.folder) }
  isWatched (s: Source): boolean { return !!this.settings?.watched.some((f) => f.account === s.account && f.folder === s.folder) }
  toggleSource (k: 'favorites' | 'watched', s: Source): Promise<void> {
    const list = this.settings?.[k] ?? []
    const without = list.filter((f) => f.account !== s.account || f.folder !== s.folder)
    return this.saveSettings({ [k]: without.length === list.length ? [...list, s] : without })
  }

  async saveSettings (patch: Partial<Settings>): Promise<void> {
    if (!this.settings) return
    const before = this.settings
    this.settings = { ...before, ...patch }
    if (!await this.run(() => api.setSettings($state.snapshot(this.settings) as Settings))) this.settings = before
  }

  // ---- Rédaction ----

  write (to: Person[] = [], subject = '', more: { cc?: Person[], body?: string } = {}): void {
    const v = this.view
    const a = (v.kind === 'folder' ? this.account(v.account) : undefined) ?? this.accounts[0]
    if (!a) { this.adding = true; return }
    const d = emptyDraft(a.id, a.email)
    const sign = signatureOf(a)
    const body = more.body ? `<p>${escapeHtml(more.body).replace(/\r?\n/g, '<br>')}</p>` : '<p><br></p>'
    this.edit({ draft: { ...d, to, cc: more.cc ?? [], subject, html: `${body}${sign}` }, files: [] })
  }

  edit (c: Compose): void {
    const same = c.draft.draft && this.composes.find((o) => o.draft.draft && key(o.draft.draft) === key(c.draft.draft as MsgRef))
    if (same) { this.focusCompose(same.id); return }
    if (this.composes.length >= MAX_COMPOSE) { this.toast('Terminez d’abord l’un des messages en cours.', { bad: true }); return }
    this.composes = [...this.composes.map((o) => ({ ...o, small: true })), { ...c, id: ++this.#compose, small: false }]
    void api.setBusy(true)
  }

  /** Un seul message déplié à la fois ; les autres attendent en bas. */
  focusCompose (id: number | null): void { this.composes = this.composes.map((o) => ({ ...o, small: o.id !== id })) }

  closeCompose (id: number): void {
    this.composes = this.composes.filter((o) => o.id !== id)
    void api.setBusy(this.composes.length > 0)
  }

  async schedule (id: number, c: Compose, at: number): Promise<boolean> {
    return await this.run(async () => {
      await api.schedule(c.draft, c.files.map((f) => f.id), at)
      this.closeCompose(id)
      void api.releaseFiles(c.files.map((f) => f.id))
      this.later = await api.later()
      this.toast(`Départ prévu ${soonDate(at)}`, { ms: 6000, action: { label: 'Voir', run: () => { this.screen = 'later' } } })
    })
  }

  async send (from: number, c: Compose): Promise<boolean> {
    return await this.run(async () => {
      const id = await api.send(c.draft, c.files.map((f) => f.id))
      this.closeCompose(from)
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

  #onSent (o: { id: string, warning: string | null, error: Failure | null, saved: MsgRef | null }): void {
    const c = this.#sent.get(o.id)
    this.#sent.delete(o.id)
    if (o.error) {
      const again = c && { ...c, draft: { ...c.draft, draft: o.saved ?? c.draft.draft } }
      // Sans copie sur le serveur, le message n'existe plus que dans cette page : il se rouvre seul.
      if (again && !o.saved) this.edit(again)
      this.toast(`Non envoyé. ${o.error.message}${o.saved ? ' Une copie est dans vos brouillons.' : ''}`, { bad: true, ms: 60_000, action: again && o.saved ? { label: 'Rouvrir', run: () => this.edit(again) } : undefined })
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
