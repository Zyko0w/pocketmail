<script lang="ts">
  import { SvelteSet } from 'svelte/reactivity'
  import Icon from './lib/Icon.svelte'
  import Logo from './lib/Logo.svelte'
  import type { Account, Folder, Role, Row } from './lib/api'
  import { api } from './lib/api'
  import { key } from './lib/format'
  import type { IconName } from './lib/icons'
  import { folderName, ROLE_NAMES, store, type Menu, type View } from './lib/store.svelte'

  const ROLES: { role: Role, icon: IconName }[] = [
    { role: 'inbox', icon: 'tray' }, { role: 'flagged', icon: 'star' }, { role: 'drafts', icon: 'file' }, { role: 'sent', icon: 'paperPlane' },
    { role: 'archive', icon: 'archive' }, { role: 'junk', icon: 'spam' }, { role: 'trash', icon: 'trash' }
  ]
  const ICONS: Partial<Record<Role, IconName>> = { ...Object.fromEntries(ROLES.map((r) => [r.role, r.icon])), all: 'envelope' }
  const ORDER: (Role | null)[] = ['inbox', 'flagged', 'drafts', 'sent', 'archive', 'all', 'junk', 'trash', null]

  // Boîtes repliées, retrouvées au prochain lancement.
  const closed = new SvelteSet<string>((localStorage.getItem('closed') ?? '').split(',').filter(Boolean))
  function fold (id: string): void {
    if (!closed.delete(id)) closed.add(id)
    localStorage.setItem('closed', [...closed].join(','))
  }
  const favorites = $derived((store.settings?.favorites ?? []).flatMap((s) => {
    const a = store.account(s.account)
    const f = store.folders.get(s.account)?.find((x) => x.path === s.folder)
    return a && f ? [{ a, f }] : []
  }))
  let over = $state('')

  // Ordre des boîtes : on fait glisser l'en-tête d'un compte. Les dossiers se replient pendant ce temps.
  const BOX = 'application/x-pocketmail-box'
  let dragging = $state('')
  let target = $state<{ id: string, after: boolean } | null>(null)
  function takeBox (e: DragEvent, id: string): void {
    e.dataTransfer?.setData(BOX, id)
    // Changer la page pendant « dragstart » annulerait le geste.
    setTimeout(() => { dragging = id })
  }
  function overBox (e: DragEvent & { currentTarget: HTMLElement }): void {
    if (!dragging || !e.dataTransfer?.types.includes(BOX)) return
    e.preventDefault()
    e.dataTransfer.dropEffect = 'move'
    const boxes = [...e.currentTarget.querySelectorAll<HTMLElement>('[data-box]')]
    const next = boxes.find((b) => { const r = b.getBoundingClientRect(); return e.clientY < r.top + r.height / 2 })
    target = { id: (next ?? boxes.at(-1))?.dataset.box ?? '', after: !next }
  }
  function dropBox (e: DragEvent): void {
    if (!dragging || !target) return
    e.preventDefault()
    const others = store.accounts.filter((a) => a.id !== dragging)
    const at = others.findIndex((a) => a.id === target?.id)
    if (at >= 0) void store.placeAccount(dragging, at + (target.after ? 1 : 0))
    dragging = ''
    target = null
  }
  function boxMenu (e: MouseEvent, a: Account): void {
    e.preventDefault()
    const i = store.accounts.indexOf(a)
    const items: Menu['items'] = []
    if (i > 0) items.push({ name: 'Monter', icon: 'arrowUp', run: () => store.placeAccount(a.id, i - 1) })
    if (i < store.accounts.length - 1) items.push({ name: 'Descendre', icon: 'arrowDown', run: () => store.placeAccount(a.id, i + 1) })
    items.push({ name: 'Nouveau dossier', icon: 'plus', run: () => addFolder(a) })
    store.menu = { x: e.clientX, y: e.clientY, items }
  }

  const sorted = (a: Account): Folder[] => (store.folders.get(a.id) ?? []).toSorted((x, y) =>
    ORDER.indexOf(x.role) - ORDER.indexOf(y.role) || x.segments.join('/').localeCompare(y.segments.join('/'), 'fr'))
  const isRole = (role: Role): boolean => store.screen === 'mail' && store.view.kind === 'role' && store.view.role === role
  const isFolder = (a: string, path: string): boolean =>
    store.screen === 'mail' && store.view.kind === 'folder' && store.view.account === a && store.view.path === path
  const go = (v: View): void => store.go(v)
  const total = (role: Role): number => store.accounts.reduce((n, a) => n + store.unread(a.id, role), 0)

  function dropped (e: DragEvent, account: string, path: string): void {
    e.preventDefault()
    over = ''
    const ids = new Set(e.dataTransfer?.getData('application/x-pocketmail').split('\0'))
    const rows: Row[] = store.rows.filter((r) => ids.has(key(r)))
    if (rows.length) void store.moveTo(rows, account, path)
  }

  async function addFolder (a: Account): Promise<void> {
    const name = (await store.ask({ title: 'Nouveau dossier', text: a.email, ok: 'Créer', input: '' }))?.trim()
    if (name && await store.run(() => api.createFolder(a.id, null, name))) await store.loadFolders(a.id)
  }

  function menu (e: MouseEvent, v: View, name: string, f?: Folder): void {
    e.preventDefault()
    const role = store.viewRole(v)
    const items: Menu['items'] = []
    if (store.unreadIn(v) && !['flagged', 'drafts', 'sent'].includes(role ?? '')) items.push({ name: 'Tout marquer comme lu', icon: 'checks', run: () => store.readAll(v, name) })
    if (v.kind === 'folder' && f) {
      const s = { account: v.account, folder: f.path }
      items.push({ name: store.pinned(s) ? 'Retirer des favoris' : 'Ajouter aux favoris', icon: store.pinned(s) ? 'starFill' : 'star', run: () => store.toggleSource('favorites', s) })
      if (role !== 'inbox') items.push({ name: store.isWatched(s) ? 'Ne plus me prévenir' : 'Me prévenir des nouveaux mails', icon: 'bell', run: () => store.toggleSource('watched', s) })
      const id = v.account
      // Le dossier affiché change de nom ou disparaît : retour à la boîte de réception.
      const changed = async (): Promise<void> => {
        if (isFolder(id, f.path)) go({ kind: 'role', role: 'inbox' })
        await store.loadFolders(id)
      }
      if (!role || role === 'inbox') items.push({ name: 'Nouveau sous-dossier', icon: 'plus', run: async () => {
        const n = (await store.ask({ title: 'Nouveau sous-dossier', text: `Dans « ${name} »`, ok: 'Créer', input: '' }))?.trim()
        if (n && await store.run(() => api.createFolder(id, f.path, n))) await store.loadFolders(id)
      } })
      if (!role) {
        items.push({ name: 'Renommer', icon: 'pencil', run: async () => {
          const n = (await store.ask({ title: 'Renommer le dossier', ok: 'Renommer', input: name }))?.trim()
          if (n && n !== name && await store.run(() => api.renameFolder(id, f.path, n))) await changed()
        } }, { name: 'Supprimer le dossier', icon: 'trash', danger: true, run: async () => {
          if (await store.ask({ title: `Supprimer « ${name} » ?`, text: 'Seul un dossier vide peut être supprimé.', ok: 'Supprimer', danger: true }) === null) return
          if (await store.run(() => api.deleteFolder(id, f.path))) await changed()
        } })
      }
    }
    if (role === 'trash' || role === 'junk') items.push({ name: 'Vider', icon: 'trash', danger: true, run: () => store.empty(v, name) })
    if (items.length) store.menu = { x: e.clientX, y: e.clientY, items }
  }
</script>

<aside class="sidebar" ondragover={overBox} ondrop={dropBox}>
  <div class="brand"><Logo /><span>Pocket<b>.</b>Mail</span></div>
  <div class="write">
    <button type="button" class="btn primary" onclick={() => store.write()}><Icon name="pencil" /> Nouveau message</button>
  </div>

  <nav aria-label="Dossiers">
    {#if favorites.length}
      <div class="group eyebrow">Favoris</div>
      {#each favorites as { a, f } (a.id + f.path)}
        <button type="button" class={['item', over === `*${a.id}${f.path}` && 'over']} title="{f.segments.join(' / ')} · {a.email}" aria-current={isFolder(a.id, f.path) ? 'page' : undefined}
          onclick={() => go({ kind: 'folder', account: a.id, path: f.path })} oncontextmenu={(e) => menu(e, { kind: 'folder', account: a.id, path: f.path }, folderName(f), f)}
          ondragover={(e) => { if (e.dataTransfer?.types.includes('application/x-pocketmail')) { e.preventDefault(); over = `*${a.id}${f.path}` } }}
          ondragleave={() => { over = '' }} ondrop={(e) => dropped(e, a.id, f.path)}>
          <span class="swatch" style:background={a.color}></span> <span class="truncate">{folderName(f)}</span>
          {#if f.unread}<span class="count">{f.unread}</span>{/if}
        </button>
      {/each}
    {/if}
    <div class="group eyebrow">Toutes les boîtes</div>
    {#each ROLES as { role, icon } (role)}
      {const n = $derived(role === 'inbox' || role === 'junk' ? total(role) : 0)}
      <button type="button" class="item" aria-current={isRole(role) ? 'page' : undefined} onclick={() => go({ kind: 'role', role })} oncontextmenu={(e) => menu(e, { kind: 'role', role }, ROLE_NAMES[role])}>
        <Icon name={icon} /> <span class="truncate">{ROLE_NAMES[role]}</span>
        {#if n}<span class="count">{n}</span>{/if}
      </button>
    {/each}
    {#if store.later.length}
      <button type="button" class="item" aria-current={store.screen === 'later' ? 'page' : undefined} onclick={() => { store.screen = 'later' }}><Icon name="clock" /> <span>En attente</span> <span class="count">{store.later.length}</span></button>
    {/if}

    {#each store.accounts as a (a.id)}
      {const s = $derived(store.status.get(a.id))}
      {const bad = $derived(a.needsAuth || (s && !s.online))}
      <section class={['box', dragging === a.id && 'moving', target?.id === a.id && dragging !== a.id && (target.after ? 'below' : 'above')]} aria-label={a.label || a.email} data-box={a.id}>
        <div class="account" role="group" draggable={store.accounts.length > 1} oncontextmenu={(e) => boxMenu(e, a)}
          ondragstart={(e) => takeBox(e, a.id)} ondragend={() => { dragging = ''; target = null }}>
          <button type="button" class="head" aria-expanded={!closed.has(a.id)} title={store.accounts.length > 1 ? `${a.email} · faites glisser pour déplacer` : a.email}
            onclick={() => fold(a.id)}>
            <span class="swatch" style:background={a.color}></span>
            <span class="truncate">{a.label || a.email}</span>
            {#if bad}<span class="dot bad" title={s?.message ?? 'Compte à reconnecter'}></span>{/if}
            <span class="caret"><Icon name="caretDown" size={12} /></span>
          </button>
          <button type="button" class="icon-btn add" title="Nouveau dossier" aria-label="Nouveau dossier dans {a.email}" onclick={() => addFolder(a)}><Icon name="plus" size={13} /></button>
        </div>
        {#if bad && (a.needsAuth || s?.code === 'auth' || s?.code === 'needs_reauth')}
          <button type="button" class="item warn" onclick={() => { store.adding = a }}><Icon name="warning" /> Reconnecter</button>
        {/if}
        {#if !closed.has(a.id) && !dragging}
          {#each sorted(a) as f (f.path)}
            {const depth = $derived(f.role ? 0 : f.segments.length - 1 - (f.segments[0]?.toUpperCase() === 'INBOX' || f.segments[0]?.startsWith('[') ? 1 : 0))}
            <button type="button" class={['item', over === a.id + f.path && 'over']} disabled={!f.selectable} style:padding-left="{10 + Math.max(0, depth) * 14}px"
              aria-current={isFolder(a.id, f.path) ? 'page' : undefined} title={f.segments.join(' / ')}
              onclick={() => go({ kind: 'folder', account: a.id, path: f.path })} oncontextmenu={(e) => menu(e, { kind: 'folder', account: a.id, path: f.path }, folderName(f), f)}
              ondragover={(e) => { if (e.dataTransfer?.types.includes('application/x-pocketmail')) { e.preventDefault(); over = a.id + f.path } }}
              ondragleave={() => { over = '' }} ondrop={(e) => dropped(e, a.id, f.path)}>
              <Icon name={(f.role && ICONS[f.role]) || 'folder'} /> <span class="truncate">{folderName(f)}</span>
              {#if f.unread && f.role !== 'trash' && f.role !== 'drafts' && f.role !== 'sent'}<span class="count">{f.unread}</span>{/if}
            </button>
          {/each}
        {/if}
      </section>
    {/each}
  </nav>

  <div class="foot">
    <button type="button" class="item" aria-current={store.screen === 'cleanup' ? 'page' : undefined} onclick={() => { store.screen = 'cleanup' }}><Icon name="broom" /> <span>Ménage</span></button>
    <button type="button" class="item" onclick={() => { store.palette = 'command' }}><Icon name="search" /> <span>Aller à…</span> <kbd>Ctrl K</kbd></button>
    <button type="button" class="item" aria-current={store.screen === 'settings' ? 'page' : undefined} onclick={() => { store.screen = 'settings' }}><Icon name="gear" /> <span>Réglages</span></button>
  </div>
</aside>

<style>
  .sidebar { display: flex; flex-direction: column; min-width: 0; min-height: 0; border-right: 1px solid var(--border); background: var(--surface); }
  .brand { display: flex; align-items: center; gap: 11px; flex: none; height: 64px; padding: 0 20px; border-bottom: 1px solid var(--border); font: 400 15px/1 var(--display); letter-spacing: -0.02em; text-transform: uppercase; }
  .brand b { color: var(--accent-text); font-weight: 400; }
  .write { padding: 14px 12px 4px; }
  .write .btn { width: 100%; }
  nav { flex: 1; min-height: 0; padding: 6px 12px 14px; overflow-y: auto; }
  .group { padding: 10px 10px 6px; color: var(--text-dim); }
  .box { position: relative; padding-top: 14px; }
  .box.moving { opacity: 0.45; }
  .box.above::before, .box.below::after { content: ''; position: absolute; left: 4px; right: 4px; height: 2px; border-radius: 2px; background: var(--accent); }
  .box.above::before { top: 6px; }
  .box.below::after { bottom: -6px; }
  .account { display: flex; align-items: center; }
  .head { display: flex; align-items: center; gap: 9px; flex: 1; min-width: 0; min-height: 30px; padding: 0 10px; border: 0; border-radius: var(--radius); background: transparent; color: var(--text); font-size: 12.5px; font-weight: 600; text-align: left; cursor: pointer; }
  .swatch { flex: none; width: 8px; height: 8px; border-radius: 3px; }
  .caret { display: inline-flex; margin-left: auto; color: var(--text-dim); transition: rotate var(--duration) var(--ease); }
  .head[aria-expanded='false'] .caret { rotate: -90deg; }
  .add { width: 26px; height: 26px; opacity: 0; }
  .account:hover .add, .add:focus-visible { opacity: 1; }
  .item { position: relative; display: flex; align-items: center; gap: 10px; width: 100%; min-height: 32px; padding: 0 10px; border: 0; border-radius: var(--radius); background: transparent; color: var(--text-muted); font-size: 13.5px; font-weight: 500; text-align: left; cursor: pointer; transition: color var(--duration) var(--ease), background var(--duration) var(--ease); }
  .item:hover:not(:disabled) { color: var(--text); background: var(--surface-2); }
  .item:hover:not(:disabled) > :global(.icon), .item[aria-current] > :global(.icon) { color: var(--accent-text); }
  .item[aria-current] { color: var(--text); background: var(--accent-soft); }
  .item[aria-current]::before { content: ''; position: absolute; left: -12px; top: 7px; bottom: 7px; width: 3px; border-radius: 0 3px 3px 0; background: var(--accent); }
  .item[aria-current] .count { background: var(--accent); color: #fff; }
  .item .count, .item kbd { margin-left: auto; }
  .item:disabled { cursor: default; }
  .item.over { background: var(--accent); color: #fff; }
  .item.warn { color: var(--warning); }
  .foot { flex: none; padding: 8px 12px; border-top: 1px solid var(--border); }
</style>
