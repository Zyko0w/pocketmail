<script lang="ts">
  import AccountDialog from './AccountDialog.svelte'
  import AskDialog from './AskDialog.svelte'
  import Cleanup from './Cleanup.svelte'
  import Composer from './Composer.svelte'
  import LaterList from './LaterList.svelte'
  import Menu from './Menu.svelte'
  import MessageList from './MessageList.svelte'
  import Palette from './Palette.svelte'
  import Reader from './Reader.svelte'
  import Settings from './settings/Settings.svelte'
  import Sidebar from './Sidebar.svelte'
  import Splitter from './Splitter.svelte'
  import Toasts from './Toasts.svelte'
  import Icon from './lib/Icon.svelte'
  import Logo from './lib/Logo.svelte'
  import { errorText } from './lib/api'
  import { key } from './lib/format'
  import { store } from './lib/store.svelte'

  let fatal = $state('')
  store.start().catch((e: unknown) => { fatal = errorText(e) })

  const dark = matchMedia('(prefers-color-scheme: dark)')
  let systemDark = $state(dark.matches)
  dark.onchange = () => { systemDark = dark.matches }
  const theme = $derived.by(() => {
    const t = store.settings?.theme ?? 'system'
    return t === 'system' ? (systemDark ? 'dark' : 'light') : t
  })
  $effect(() => { document.documentElement.dataset.theme = theme })

  function step (by: number): void {
    const i = store.open ? store.order.findIndex((r) => key(r) === key(store.open!)) : -1
    const next = store.order[Math.max(0, Math.min(store.order.length - 1, i + by))]
    if (next) { store.picked.clear(); store.open = next }
  }

  function onkeydown (e: KeyboardEvent): void {
    const ctrl = e.ctrlKey || e.metaKey
    if (ctrl && e.key.toLowerCase() === 'k') { e.preventDefault(); store.palette = store.palette ? null : 'command'; return }
    // Le navigateur sous-jacent ne doit pas recharger la page ni ouvrir sa propre recherche.
    if (e.key === 'F5' || (ctrl && e.key.toLowerCase() === 'r')) { e.preventDefault(); void store.refresh(); return }
    if (ctrl && e.key.toLowerCase() === 'p') { e.preventDefault(); dispatchEvent(new CustomEvent('print-mail')); return }
    if (ctrl && e.key.toLowerCase() === 'n') { e.preventDefault(); store.write(); return }
    if (ctrl && e.key.toLowerCase() === 'f') { e.preventDefault(); document.getElementById('search')?.focus(); return }
    const t = e.target as HTMLElement
    if (t.closest('input:not([type="checkbox"]), textarea, select, dialog, [contenteditable="true"]') || e.altKey) return
    if (ctrl) {
      if (e.key.toLowerCase() === 'a' && store.screen === 'mail') { e.preventDefault(); void store.selectAll() }
      return
    }
    if (store.screen !== 'mail') { if (e.key === 'Escape') store.screen = 'mail'; return }
    const list = store.targets
    const actions: Record<string, () => unknown> = {
      j: () => step(1), k: () => step(-1), ArrowDown: () => step(1), ArrowUp: () => step(-1),
      e: () => store.toRole(list, 'archive'), '!': () => store.toRole(list, 'junk'),
      Delete: () => store.trash(list), '#': () => store.trash(list),
      s: () => store.mark(list, 'flagged', !list.every((r) => r.flagged)),
      u: () => store.mark(list, 'seen', !list.every((r) => r.seen)),
      m: () => { if (list.length) store.palette = 'move' },
      h: () => store.snooze(list), p: () => dispatchEvent(new CustomEvent('print-mail')),
      c: () => store.write(), '/': () => document.getElementById('search')?.focus(),
      r: () => dispatchEvent(new CustomEvent('reply', { detail: 'reply' })),
      a: () => dispatchEvent(new CustomEvent('reply', { detail: 'all' })),
      f: () => dispatchEvent(new CustomEvent('reply', { detail: 'forward' })),
      Escape: () => { if (store.picked.size) store.picked.clear(); else store.open = null }
    }
    const action = actions[e.key]
    if (!action) return
    e.preventDefault()
    void action()
  }
</script>

<svelte:window {onkeydown} ondragover={(e) => e.preventDefault()} ondrop={(e) => e.preventDefault()} />

{#if fatal}
  <main class="center">
    <Logo size={56} />
    <h1 class="dialog-title">Démarrage impossible</h1>
    <p class="error selectable">{fatal}</p>
  </main>
{:else if store.started && !store.accounts.length && store.screen === 'mail'}
  <main class="center">
    <Logo size={72} />
    <h1 class="welcome">Tous vos mails,<br>une seule poche</h1>
    <p class="muted">Gmail, Outlook, Yahoo, iCloud, Orange, Free et toute boîte IMAP. Seuls les derniers mails sont gardés ici, chiffrés, puis effacés.</p>
    <div class="row">
      <button type="button" class="btn primary" onclick={() => { store.adding = true }}><Icon name="plus" /> Ajouter un compte</button>
      <button type="button" class="btn ghost" onclick={() => { store.settingsTab = 'transfer'; store.screen = 'settings' }}>Importer mes comptes</button>
    </div>
  </main>
{:else if store.started}
  <div class="app" style:--side="{store.settings?.sidebarWidth ?? 240}px" style:--list="{store.settings?.listWidth ?? 400}px">
    <Sidebar />
    <Splitter name="sidebarWidth" min={180} max={420} label="Largeur des dossiers" />
    {#if store.screen === 'settings'}
      <Settings />
    {:else if store.screen === 'cleanup'}
      <Cleanup />
    {:else if store.screen === 'later'}
      <LaterList />
    {:else}
      <div class={['mail', store.settings?.layout]}>
        <MessageList />
        {#if store.settings?.layout !== 'rows'}<Splitter name="listWidth" min={280} max={720} label="Largeur de la liste" />{/if}
        <Reader dark={theme === 'dark'} />
      </div>
    {/if}
  </div>
{/if}

{#each store.composes as c (c.id)}<Composer compose={c} />{/each}
{#if store.composes.some((c) => c.small)}
  <div class="waiting">
    {#each store.composes.filter((c) => c.small) as c (c.id)}
      <button type="button" class="btn sm" onclick={() => store.focusCompose(c.id)}><Icon name="pencil" size={13} /> <span class="truncate">{store.titles.get(c.id) || 'Nouveau message'}</span></button>
    {/each}
  </div>
{/if}
{#if store.adding}<AccountDialog existing={store.adding === true ? null : store.adding} />{/if}
{#if store.palette}<Palette mode={store.palette} />{/if}
{#if store.menu}{#key store.menu}<Menu menu={store.menu} />{/key}{/if}
{#if store.asking}{#key store.asking}<AskDialog ask={store.asking} />{/key}{/if}
<Toasts />

<style>
  .app { display: grid; grid-template-columns: minmax(0, var(--side)) 0 minmax(0, 1fr); height: 100%; }
  .waiting { position: fixed; left: 50%; bottom: 14px; z-index: 39; display: flex; gap: 8px; max-width: 60%; translate: -50%; }
  .waiting .btn { min-width: 0; max-width: 220px; border-color: var(--border-strong); background: var(--surface-2); box-shadow: var(--shadow); }
  .mail { display: grid; grid-template-columns: minmax(0, var(--list)) 0 minmax(320px, 1fr); min-width: 0; min-height: 0; }
  .mail.rows { grid-template: minmax(180px, 42%) minmax(0, 1fr) / minmax(0, 1fr); }
  .center { display: grid; place-content: center; justify-items: center; gap: 18px; height: 100%; padding: 32px; text-align: center; }
  .center p { max-width: 46ch; }
  .welcome { font: 400 40px/0.98 var(--display); letter-spacing: -0.03em; text-transform: uppercase; }
  .row { display: flex; flex-wrap: wrap; justify-content: center; gap: 10px; margin-top: 8px; }
  @media (max-width: 1000px) { .app { grid-template-columns: min(208px, var(--side)) 0 minmax(0, 1fr); } .mail { grid-template-columns: min(290px, var(--list)) 0 minmax(0, 1fr); } }
</style>
