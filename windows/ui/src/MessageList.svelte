<script lang="ts">
  import { SvelteSet } from 'svelte/reactivity'
  import Icon from './lib/Icon.svelte'
  import type { Row } from './lib/api'
  import { key, shortDate, sortRows, threads, who, type Sort } from './lib/format'
  import { folderName, store, tagOf } from './lib/store.svelte'

  const expanded = new SvelteSet<string>()
  let top = $state(0)
  let height = $state(600)
  let box: HTMLDivElement | undefined = $state()
  let anchor = -1

  const wide = $derived(store.settings?.layout === 'rows')
  const compact = $derived(store.settings?.density === 'compact')
  const H = $derived(wide ? (compact ? 32 : 40) : compact ? 54 : 70)

  interface Line { row: Row, count: number, child: boolean, thread: string, unread: boolean }
  const lines = $derived.by((): Line[] => {
    if (!store.settings?.threads || store.search || store.sort !== 'date') return sortRows(store.rows, store.sort, outgoing).map((row) => ({ row, count: 1, child: false, thread: '', unread: !row.seen }))
    return threads(store.rows).flatMap((t) => {
      const [first, ...rest] = t.rows as [Row, ...Row[]]
      const open = expanded.has(t.id)
      const head = { row: first, count: t.rows.length, child: false, thread: t.id, unread: open ? !first.seen : t.rows.some((r) => !r.seen) }
      return [head, ...(open ? rest.map((row) => ({ row, count: 1, child: true, thread: t.id, unread: !row.seen })) : [])]
    })
  })
  // Seules les lignes visibles existent dans la page : la fluidité ne dépend pas du nombre de mails.
  $effect(() => { store.order = lines.map((l) => l.row) })
  const from = $derived(Math.max(0, Math.floor(top / H) - 6))
  const shown = $derived(lines.slice(from, from + Math.ceil(height / H) + 12))
  const several = $derived(store.accounts.length > 1 && store.view.kind === 'role')
  const outgoing = $derived.by(() => {
    const role = store.viewRole()
    return role === 'sent' || role === 'drafts'
  })
  const emptyable = $derived(['trash', 'junk'].includes(store.viewRole() ?? ''))
  // Seulement quand la liste montre le dossier entier : sinon « tout » serait trompeur.
  const readable = $derived(!store.search && store.filter !== 'flagged' && !outgoing && store.viewRole() !== 'flagged' && (store.unreadIn(store.view) > 0 || store.rows.some((r) => !r.seen)))
  const all = $derived(store.rows.length > 0 && store.rows.every((r) => store.picked.has(key(r))))

  $effect(() => {
    if (store.next && !store.loading && top + height > lines.length * H - 600) void store.more()
  })
  // Garde le message ouvert visible lors de la navigation au clavier.
  $effect(() => {
    const open = store.open
    if (!open || !box) return
    const i = lines.findIndex((l) => key(l.row) === key(open))
    if (i < 0) return
    if (i * H < box.scrollTop) box.scrollTop = i * H
    else if ((i + 1) * H > box.scrollTop + box.clientHeight) box.scrollTop = (i + 1) * H - box.clientHeight
  })

  /** En cherchant partout, le dossier d'origine évite de chercher où est rangé le mail. */
  const place = (r: Row): string => {
    if (!store.search || !store.everywhere || r.folder === 'INBOX') return ''
    const f = store.folders.get(r.account)?.find((x) => x.path === r.folder)
    return f && f.role !== 'all' ? folderName(f) : ''
  }
  const people = (r: Row): string => outgoing ? (r.to.map(who).join(', ') || 'Sans destinataire') : who(r.from)

  /** Une conversation repliée agit comme un tout. */
  function members (l: Line): Row[] {
    if (l.count === 1 || expanded.has(l.thread)) return [l.row]
    return threads(store.rows).find((t) => t.id === l.thread)?.rows ?? [l.row]
  }

  function select (e: MouseEvent, i: number, l: Line): void {
    if (e.shiftKey && anchor >= 0) {
      const [a, b] = [Math.min(anchor, i), Math.max(anchor, i)]
      for (const x of lines.slice(a, b + 1)) for (const r of members(x)) store.picked.add(key(r))
      return
    }
    anchor = i
    if (e.ctrlKey || e.metaKey) { toggle(l); return }
    store.picked.clear()
    store.open = l.row
  }

  function toggle (l: Line, withOpen = true): void {
    const rows = members(l)
    const on = !store.picked.has(key(l.row))
    // Le message ouvert rejoint la sélection, comme dans l'Explorateur.
    if (withOpen && on && !store.picked.size && store.open) store.picked.add(key(store.open))
    for (const r of rows) { if (on) store.picked.add(key(r)); else store.picked.delete(key(r)) }
  }

  function drag (e: DragEvent, l: Line): void {
    const rows = store.picked.has(key(l.row)) ? store.targets : members(l)
    e.dataTransfer?.setData('application/x-pocketmail', rows.map(key).join('\0'))
    if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move'
  }

  function menu (e: MouseEvent, l: Line): void {
    e.preventDefault()
    const list = store.picked.has(key(l.row)) ? store.targets : members(l)
    const seen = list.every((r) => r.seen)
    const flagged = list.every((r) => r.flagged)
    const away = ['archive', 'junk', 'trash'].includes(store.viewRole() ?? '')
    const pick = (): void => { store.picked.clear(); for (const r of list) store.picked.add(key(r)) }
    store.menu = {
      x: e.clientX,
      y: e.clientY,
      items: [
        { name: seen ? 'Marquer comme non lu' : 'Marquer comme lu', icon: seen ? 'envelope' : 'envelopeOpen', run: () => store.mark(list, 'seen', !seen) },
        { name: flagged ? 'Ne plus suivre' : 'Suivre', icon: flagged ? 'starFill' : 'star', run: () => store.mark(list, 'flagged', !flagged) },
        away ? { name: 'Remettre en réception', icon: 'tray', run: () => store.toRole(list, 'inbox') } : { name: 'Archiver', icon: 'archive', run: () => store.toRole(list, 'archive') },
        { name: 'Me le rappeler plus tard…', icon: 'clock', run: () => store.snooze(list, e.clientX, e.clientY) },
        { name: 'Déplacer vers…', icon: 'folderMove', run: () => { pick(); store.palette = 'move' } },
        { name: 'Indésirable', icon: 'spam', run: () => store.toRole(list, 'junk') },
        { name: 'Tout sélectionner', icon: 'selectAll', run: () => store.selectAll() },
        { name: 'Supprimer', icon: 'trash', danger: true, run: () => store.trash(list) }
      ]
    }
  }
  const SORTS = $derived<[Sort, string][]>([['date', 'Plus récents d’abord'], ['oldest', 'Plus anciens d’abord'], ['who', outgoing ? 'Destinataire' : 'Expéditeur'], ['subject', 'Objet'], ['size', 'Plus lourds d’abord']])
  function sortMenu (e: MouseEvent): void {
    store.menu = { x: e.clientX - 180, y: e.clientY + 12, items: SORTS.map(([id, name]) => ({ name, icon: store.sort === id ? 'check' as const : 'minus' as const, run: () => store.sortBy(id) })) }
  }
  const allSeen = $derived(store.targets.every((r) => r.seen))
</script>

<section class="list" aria-label="Messages">
  <header>
    <h1 class="truncate">{store.title}</h1>
    {#if emptyable && store.rows.length}<button type="button" class="btn sm danger" onclick={() => store.empty(store.view, store.title)}>Vider</button>{/if}
    {#if readable}<button type="button" class="icon-btn" title="Tout marquer comme lu" aria-label="Tout marquer comme lu" onclick={() => store.readAll(store.view, store.title)}><Icon name="checks" /></button>{/if}
    <button type="button" class={['icon-btn', store.sort !== 'date' && 'on']} title="Trier" aria-label="Trier" aria-haspopup="menu" onclick={sortMenu}><Icon name="arrowsDownUp" /></button>
    <button type="button" class="icon-btn" title="Actualiser (F5)" aria-label="Actualiser" onclick={() => store.refresh()}>
      <span class={['refresh', store.loading && 'spin']}><Icon name="arrowClockwise" /></span>
    </button>
  </header>

  <form class="tools" role="search" onsubmit={(e) => { e.preventDefault(); void store.refresh() }}>
    <label class="search">
      <span class="sr-only">Rechercher</span>
      <Icon name="search" />
      <input id="search" class="input" type="search" autocomplete="off" spellcheck="false" placeholder="Rechercher… ou de:zoe avec:pj" bind:value={store.search}
        title={'de:  à:  objet:  corps:  depuis:2026-01-31  avant:  tag:travail  est:non-lu  est:suivi  avec:pj  regex:'}
        oninput={() => { if (!store.search) void store.refresh() }} onkeydown={(e) => { if (e.key === 'Escape') { store.search = ''; void store.refresh(); e.currentTarget.blur() } }} />
    </label>
    <div class="line2">
    <input type="checkbox" class="box" title="Tout sélectionner (Ctrl A)" aria-label="Tout sélectionner" disabled={!store.rows.length} checked={all} indeterminate={store.picked.size > 0 && !all}
      onchange={() => { if (store.picked.size) store.picked.clear(); else void store.selectAll() }} />
    <div class="segmented" role="group" aria-label="Filtrer">
      {#each [['all', 'Tous'], ['unread', 'Non lus'], ['flagged', 'Suivis']] as const as [id, name] (id)}
        <button type="button" aria-pressed={store.filter === id} onclick={() => { store.filter = id; void store.refresh() }}>{name}</button>
      {/each}
    </div>
    {#if store.search}
      <div class="segmented scope" role="group" aria-label="Où chercher">
        <button type="button" aria-pressed={store.everywhere} onclick={() => { store.everywhere = true; void store.refresh() }}>Partout</button>
        <button type="button" aria-pressed={!store.everywhere} onclick={() => { store.everywhere = false; void store.refresh() }}>Ici</button>
      </div>
    {/if}
    </div>
  </form>

  {#if store.picked.size}
    <div class="bulk">
      <b>{store.picked.size} sélectionnés</b>
      <button type="button" class="icon-btn" title="Archiver (E)" aria-label="Archiver" onclick={() => store.toRole(store.targets, 'archive')}><Icon name="archive" /></button>
      <button type="button" class="icon-btn" title="Me le rappeler plus tard (H)" aria-label="Me le rappeler plus tard" onclick={(e) => store.snooze(store.targets, e.clientX, e.clientY + 12)}><Icon name="clock" /></button>
      <button type="button" class="icon-btn" title="Déplacer (M)" aria-label="Déplacer" onclick={() => { store.palette = 'move' }}><Icon name="folderMove" /></button>
      <button type="button" class="icon-btn" title="Lu / non lu (U)" aria-label={allSeen ? 'Marquer non lus' : 'Marquer lus'} onclick={() => store.mark(store.targets, 'seen', !allSeen)}><Icon name={allSeen ? 'envelope' : 'envelopeOpen'} /></button>
      <button type="button" class="icon-btn danger" title="Supprimer (Suppr)" aria-label="Supprimer" onclick={() => store.trash(store.targets)}><Icon name="trash" /></button>
      <button type="button" class="icon-btn" title="Annuler la sélection (Échap)" aria-label="Annuler la sélection" onclick={() => store.picked.clear()}><Icon name="x" /></button>
    </div>
  {/if}
  {#if store.listError}
    <p class="problem" role="alert"><Icon name="warning" /> <span class="selectable">{store.listError}</span></p>
  {/if}

  {#if wide && store.rows.length}
    <div class="columns" role="group" aria-label="Trier par colonne">
      {#each [['who', outgoing ? 'Destinataire' : 'Expéditeur'], ['subject', 'Objet'], ['size', 'Taille'], ['date', 'Date']] as const as [id, name] (id)}
        {const on = $derived(store.sort === id || (id === 'date' && store.sort === 'oldest'))}
        <button type="button" class={{ on }} aria-pressed={on} onclick={() => store.sortBy(id === 'date' && store.sort === 'date' ? 'oldest' : store.sort === id ? 'date' : id)}>{name}{#if on} <Icon name={store.sort === 'date' || store.sort === 'size' ? 'arrowDown' : 'arrowUp'} size={11} />{/if}</button>
      {/each}
    </div>
  {/if}
  {#if store.sort !== 'date' && store.next && !store.loading}
    <p class="partial" role="status">Tri des {store.rows.length} messages les plus récents.</p>
  {/if}

  <div class="scroll" bind:this={box} bind:clientHeight={height} onscroll={(e) => { top = e.currentTarget.scrollTop }}>
    {#if !lines.length}
      <div class="empty">
        {#if store.loading}
          {#each { length: 6 } as _, i (i)}<div class="ghost" style:height="{H - 1}px"></div>{/each}
        {:else if !store.listError}
          <Icon name={store.search || store.filter !== 'all' ? 'search' : 'check'} size={28} />
          <p>{store.search || store.filter !== 'all' ? 'Aucun message ne correspond.' : 'Rien ici. Profitez-en.'}</p>
        {/if}
      </div>
    {/if}
    <div class={['rows', wide && 'wide', compact && 'compact', store.picked.size && 'picking']} role="listbox" aria-label={store.title} aria-multiselectable="true" style:height="{lines.length * H}px">
      {#each shown as l, n (key(l.row))}
        {const i = $derived(from + n)}
        {const r = $derived(l.row)}
        {const picked = $derived(store.picked.has(key(r)))}
        {const current = $derived(store.open !== null && key(store.open) === key(r))}
        <div class={['line', l.unread && 'unread', picked && 'picked', current && 'current', l.child && 'child']} role="option" aria-selected={picked || current} tabindex="-1"
          style:transform="translateY({i * H}px)" style:height="{H}px" draggable="true" ondragstart={(e) => drag(e, l)} onclick={(e) => select(e, i, l)} oncontextmenu={(e) => menu(e, l)}
          onkeydown={(e) => { if (e.key === 'Enter') { store.open = r } }}>
          <span class="mark" style:background={several ? store.account(r.account)?.color : undefined} title={several ? store.account(r.account)?.email : undefined}></span>
          <input type="checkbox" class="box pick" tabindex="-1" aria-label="Sélectionner" checked={picked}
            onclick={(e) => { e.stopPropagation(); if (e.shiftKey) select(e, i, l); else { anchor = i; toggle(l, false) } }} />
          <span class="who truncate">{people(r)}</span>
          {#if l.count > 1}
            <button type="button" class="thread" aria-expanded={expanded.has(l.thread)} aria-label="Conversation de {l.count} messages"
              onclick={(e) => { e.stopPropagation(); if (!expanded.delete(l.thread)) expanded.add(l.thread) }}>
              <Icon name={expanded.has(l.thread) ? 'caretDown' : 'caretRight'} size={10} />{l.count}
            </button>
          {/if}
          <time class="date">{shortDate(r.date)}</time>
          <span class="subject truncate">
            {#each r.tags as t (t)}<i class="tag" style:background={tagOf(t).color} title={tagOf(t).name}></i>{/each}
            {#if place(r)}<em>{place(r)}</em>{/if}{r.subject || '(sans objet)'}
          </span>
          <span class="flags">
            {#if r.answered}<Icon name="reply" size={13} />{/if}
            {#if r.hasAttachments}<Icon name="paperclip" size={13} />{/if}
            <button type="button" class={['star', r.flagged && 'on']} aria-label={r.flagged ? 'Ne plus suivre' : 'Suivre'} aria-pressed={r.flagged}
              onclick={(e) => { e.stopPropagation(); void store.mark([r], 'flagged', !r.flagged) }}><Icon name={r.flagged ? 'starFill' : 'star'} size={14} /></button>
          </span>
        </div>
      {/each}
    </div>
  </div>
</section>

<style>
  .list { display: flex; flex-direction: column; min-width: 0; min-height: 0; border-right: 1px solid var(--border); }
  :global(.mail.rows) > .list { border-right: 0; border-bottom: 1px solid var(--border); }
  header { display: flex; align-items: center; gap: 8px; flex: none; height: 64px; padding: 0 12px 0 18px; }
  h1 { flex: 1; font: 400 19px/1.15 var(--display); letter-spacing: -0.02em; text-transform: uppercase; }
  .refresh { display: inline-flex; }
  .tools { display: grid; gap: 10px; flex: none; padding: 0 14px 12px; border-bottom: 1px solid var(--border); }
  :global(.mail.rows) .tools { grid-template-columns: minmax(0, 1fr) auto; }
  .search { position: relative; }
  .search > :global(.icon) { position: absolute; left: 11px; top: 10px; color: var(--text-dim); pointer-events: none; }
  .search .input { padding-left: 34px; }
  .line2 { display: flex; align-items: center; gap: 12px; }
  .scope { margin-left: auto; }
  .subject em { margin-right: 6px; padding: 0 6px; border-radius: 999px; background: var(--surface-3); color: var(--text-muted); font-size: 11px; font-style: normal; }
  .box { flex: none; width: 16px; height: 16px; margin: 0 0 0 1px; accent-color: var(--accent); cursor: pointer; }
  .box:disabled { opacity: 0.35; cursor: default; }
  .pick { position: absolute; left: 14px; top: 50%; margin: 0; translate: 0 -50%; opacity: 0; }
  .line:hover .pick, .picked .pick, .picking .pick, .pick:focus-visible { opacity: 1; }
  .bulk { display: flex; align-items: center; gap: 2px; flex: none; padding: 5px 8px 5px 18px; border-bottom: 1px solid var(--accent-line); background: var(--accent-soft); font-size: 13px; }
  .bulk b { margin-right: auto; font-weight: 600; }
  .problem { display: flex; gap: 8px; padding: 10px 16px; border-bottom: 1px solid var(--border); background: var(--danger-soft); color: var(--danger); font-size: 12.5px; white-space: pre-line; }
  .columns { display: grid; grid-template-columns: 220px minmax(0, 1fr) auto 76px; gap: 8px; flex: none; padding: 0 12px 0 40px; border-bottom: 1px solid var(--border); }
  .columns button { min-height: 28px; padding: 0; border: 0; background: transparent; color: var(--text-dim); font-size: 12px; text-align: left; white-space: nowrap; cursor: pointer; }
  .columns button:last-child { text-align: right; }
  .columns button:hover, .columns .on { color: var(--text); }
  .partial { flex: none; padding: 6px 18px; border-bottom: 1px solid var(--line); color: var(--text-dim); font-size: 12px; }
  .scroll { flex: 1; min-height: 0; overflow-y: auto; }
  .empty { display: grid; justify-items: center; gap: 12px; padding: 64px 0; color: var(--text-dim); }
  .empty:has(.ghost) { gap: 1px; padding: 0; }
  .ghost { width: 100%; background: linear-gradient(var(--surface-2) 0 0) 18px 16px / 45% 10px no-repeat, linear-gradient(var(--surface-2) 0 0) 18px 38px / 75% 10px no-repeat; }
  .rows { position: relative; }
  .line { position: absolute; inset: 0 0 auto; display: grid; grid-template-columns: minmax(0, 1fr) auto auto; align-content: center; align-items: center; gap: 3px 8px; padding: 0 12px 0 40px; border-bottom: 1px solid var(--line); color: var(--text-muted); cursor: pointer; }
  .line:hover { background: var(--surface); }
  .line.current { background: var(--accent-soft); color: var(--text); }
  .line.picked { background: color-mix(in srgb, var(--accent) 22%, var(--bg)); color: var(--text); }
  .line.child { padding-left: 54px; }
  .mark { position: absolute; left: 0; top: 0; bottom: 0; width: 3px; opacity: 0.75; }
  .who { font-size: 13.5px; }
  .unread .who, .unread .subject { color: var(--text); font-weight: 650; }
  .unread .who::before { content: ''; display: inline-block; width: 7px; height: 7px; margin-right: 7px; border-radius: 50%; background: var(--accent); vertical-align: 2px; }
  .date { grid-column: 3; color: var(--text-dim); font: 500 11px/1 var(--mono); font-variant-numeric: tabular-nums; }
  .unread .date { color: var(--accent-text); }
  .thread { display: inline-flex; align-items: center; gap: 3px; height: 20px; padding: 0 6px; border: 0; border-radius: 999px; background: var(--surface-3); color: var(--text-muted); font: 500 11px/1 var(--mono); cursor: pointer; }
  .thread:hover { color: var(--accent-text); }
  .subject { grid-column: 1 / 2; font-size: 13px; }
  .tag { display: inline-block; width: 8px; height: 8px; margin-right: 6px; border-radius: 3px; }
  .flags { grid-column: 2 / 4; display: flex; align-items: center; justify-content: flex-end; gap: 6px; color: var(--text-dim); }
  .star { display: inline-grid; place-items: center; width: 22px; height: 22px; margin: -2px -5px -2px 0; padding: 0; border: 0; background: transparent; color: var(--text-dim); cursor: pointer; opacity: 0; }
  .star.on { color: var(--warning); opacity: 1; }
  .line:hover .star, .star:focus-visible { opacity: 1; }
  .wide .line { grid-template-columns: 220px auto minmax(0, 1fr) auto 76px; }
  .wide .subject { grid-column: 3; grid-row: 1; }
  .wide .flags { grid-column: 4; grid-row: 1; }
  .wide .date { grid-column: 5; grid-row: 1; text-align: right; }
</style>
