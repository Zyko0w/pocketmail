<script lang="ts">
  import { SvelteSet } from 'svelte/reactivity'
  import Icon from './lib/Icon.svelte'
  import { api, type Sender } from './lib/api'
  import { shortDate, size, who } from './lib/format'
  import { store } from './lib/store.svelte'

  let list = $state.raw<Sender[]>([])
  let loading = $state(true)
  let failed = $state(false)
  let only = $state(false)
  let busy = $state('')
  const gone = new SvelteSet<string>()
  const id = (s: Sender): string => `${s.sample.account}\n${s.from.email.toLowerCase()}`
  const shown = $derived(only ? list.filter((s) => s.isList) : list)
  const several = $derived(store.accounts.length > 1)

  async function load (): Promise<void> {
    loading = true
    failed = !await store.run(async () => { list = await api.senders(await store.sources({ kind: 'role', role: 'inbox' })) })
    loading = false
  }
  void load()

  async function clear (s: Sender, role: 'archive' | 'trash'): Promise<void> {
    if (await store.ask({
      title: role === 'trash' ? `Supprimer ${s.count} messages ?` : `Archiver ${s.count} messages ?`, ok: role === 'trash' ? 'Supprimer' : 'Archiver', danger: role === 'trash',
      text: `Tous les messages de ${who(s.from)} dans la réception${role === 'trash' ? '. Ils restent récupérables dans la corbeille.' : '.'}`
    }) === null) return
    busy = id(s)
    await store.run(async () => {
      const moved = await api.moveToRole(s.messages, role)
      list = list.filter((x) => x !== s)
      store.toast(`${s.count} messages ${role === 'trash' ? 'supprimés' : 'archivés'}`, { ms: 10_000, action: { label: 'Annuler', run: () => void store.run(async () => { await api.undoMove(moved); await load() }) } })
      void store.refresh()
    })
    busy = ''
  }
  async function leave (s: Sender): Promise<void> {
    busy = id(s)
    await store.run(async () => {
      const r = await api.unsubscribe(s.sample)
      if (r.type === 'open') { await api.openUrl(r.url); store.toast('Terminez le désabonnement dans la page ouverte.') } else { gone.add(id(s)); store.toast(`Désabonnement demandé à ${who(s.from)}`) }
    })
    busy = ''
  }
</script>

<main>
  <header>
    <h1>Ménage</h1>
    <div class="segmented" role="group" aria-label="Filtrer">
      <button type="button" aria-pressed={!only} onclick={() => { only = false }}>Tous</button>
      <button type="button" aria-pressed={only} onclick={() => { only = true }}>Newsletters</button>
    </div>
    <button type="button" class="icon-btn end" title="Fermer (Échap)" aria-label="Fermer" onclick={() => { store.screen = 'mail' }}><Icon name="x" /></button>
  </header>
  <div class="body">
    <p class="help">Qui remplit votre réception, d’après les 3 000 derniers messages de chaque compte. Rien n’est effacé définitivement.</p>
    {#if loading}
      <p class="muted" role="status">Analyse de la réception…</p>
    {:else if failed}
      <button type="button" class="btn ghost" onclick={load}>Réessayer</button>
    {:else}
      {#each shown as s (id(s))}
        <div class="item">
          <span class="n">{s.count}</span>
          <span class="what"><b class="truncate">{#if several}<i style:background={store.account(s.sample.account)?.color}></i>{/if}{who(s.from)}</b>
            <span class="help truncate">{s.from.email} · {size(s.size)} · {s.unread} non lus · dernier : {shortDate(s.last)}</span></span>
          {#if gone.has(id(s))}<span class="muted done"><Icon name="check" /> Désabonné</span>
          {:else if s.isList}<button type="button" class="btn sm ghost" disabled={!!busy} onclick={() => leave(s)}>Se désabonner</button>{/if}
          <button type="button" class="icon-btn" title="Tout archiver" aria-label="Archiver les messages de {who(s.from)}" disabled={!!busy} onclick={() => clear(s, 'archive')}><Icon name="archive" /></button>
          <button type="button" class="icon-btn danger" title="Tout supprimer" aria-label="Supprimer les messages de {who(s.from)}" disabled={!!busy} onclick={() => clear(s, 'trash')}><Icon name="trash" /></button>
        </div>
      {:else}<p class="muted">Rien à nettoyer.</p>{/each}
    {/if}
  </div>
</main>

<style>
  main { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
  header { display: flex; align-items: center; gap: 24px; flex: none; height: 64px; padding: 0 16px 0 28px; border-bottom: 1px solid var(--border); }
  .end { margin-left: auto; }
  h1 { font: 400 19px/1 var(--display); letter-spacing: -0.02em; text-transform: uppercase; }
  .body { flex: 1; min-height: 0; padding: 22px 28px 64px; overflow-y: auto; }
  .body > p { margin-bottom: 14px; }
  .item { display: flex; align-items: center; gap: 12px; max-width: 900px; min-height: 58px; padding: 8px 10px; border-bottom: 1px solid var(--line); }
  .n { flex: none; width: 58px; color: var(--accent-text); font: 500 18px/1 var(--mono); text-align: right; font-variant-numeric: tabular-nums; }
  .what { display: grid; flex: 1; min-width: 0; }
  .what i { display: inline-block; width: 8px; height: 8px; margin-right: 8px; border-radius: 3px; }
  .done { display: flex; align-items: center; gap: 6px; font-size: 12.5px; }
</style>
