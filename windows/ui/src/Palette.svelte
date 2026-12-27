<script lang="ts">
  import Icon from './lib/Icon.svelte'
  import type { IconName } from './lib/icons'
  import { folderName, ROLE_NAMES, store } from './lib/store.svelte'

  let { mode }: { mode: 'command' | 'move' } = $props()
  let text = $state('')
  let at = $state(0)
  interface Item { name: string, hint: string, icon: IconName, run: () => unknown }

  const fold = (s: string): string => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
  const items = $derived.by((): Item[] => {
    const rows = store.targets
    const folders = store.accounts.flatMap((a) => (store.folders.get(a.id) ?? []).filter((f) => f.selectable).map((f) => ({ a, f })))
    if (mode === 'move') {
      const here = rows[0]?.account
      return folders.filter(({ a, f }) => a.id !== here || f.path !== rows[0]?.folder)
        .sort((x, y) => Number(x.a.id !== here) - Number(y.a.id !== here))
        .map(({ a, f }) => ({ name: folderName(f), hint: a.id !== here || f.role ? `${a.email}${a.id !== here ? ' (autre compte)' : ''}` : f.segments.join(' / '), icon: 'folder' as const, run: () => store.moveTo(rows, a.id, f.path) }))
    }
    const settings = (tab: string) => () => { store.settingsTab = tab; store.screen = 'settings' }
    return [
      { name: 'Nouveau message', hint: 'C', icon: 'pencil', run: () => store.write() },
      { name: 'Actualiser', hint: 'F5', icon: 'arrowClockwise', run: () => store.refresh() },
      { name: 'Tout sélectionner', hint: 'Ctrl A', icon: 'selectAll', run: () => store.selectAll() },
      ...(rows.length ? [
        { name: 'Archiver', hint: 'E', icon: 'archive' as const, run: () => store.toRole(rows, 'archive') },
        { name: 'Me le rappeler plus tard…', hint: 'H', icon: 'clock' as const, run: () => store.snooze(rows) },
        { name: 'Déplacer vers…', hint: 'M', icon: 'folderMove' as const, run: () => { store.palette = 'move' } },
        { name: 'Supprimer', hint: 'Suppr', icon: 'trash' as const, run: () => store.trash(rows) }
      ] : []),
      ...(['inbox', 'flagged', 'drafts', 'sent', 'archive', 'junk', 'trash'] as const).map((role) => ({ name: ROLE_NAMES[role], hint: 'Toutes les boîtes', icon: 'tray' as const, run: () => store.go({ kind: 'role', role }) })),
      ...folders.map(({ a, f }) => ({ name: folderName(f), hint: a.label || a.email, icon: 'folder' as const, run: () => store.go({ kind: 'folder', account: a.id, path: f.path }) })),
      { name: 'Ménage', hint: 'Expéditeurs envahissants', icon: 'broom', run: () => { store.screen = 'cleanup' } },
      { name: 'En attente', hint: 'Rappels et envois programmés', icon: 'clock', run: () => { store.screen = 'later' } },
      { name: 'Chiffrement', hint: 'Réglages', icon: 'lock', run: settings('keys') },
      { name: 'Étiquettes et modèles', hint: 'Réglages', icon: 'tag', run: settings('tags') },
      { name: 'Ajouter un compte', hint: '', icon: 'plus', run: () => { store.adding = true } },
      { name: 'Règles de tri', hint: 'Réglages', icon: 'funnel', run: settings('rules') },
      { name: 'Connecter une IA', hint: 'Réglages', icon: 'robot', run: settings('ai') },
      { name: 'Changer d’appareil', hint: 'Réglages', icon: 'arrowsDownUp', run: settings('transfer') }
    ]
  })
  const found = $derived.by(() => {
    const words = fold(text).split(/\s+/).filter(Boolean)
    return items.filter((i) => words.every((w) => fold(`${i.name} ${i.hint}`).includes(w))).slice(0, 60)
  })

  function run (i: Item | undefined): void {
    if (!i) return
    store.palette = null
    void i.run()
  }
  function onkeydown (e: KeyboardEvent): void {
    if (e.key === 'ArrowDown') at = Math.min(at + 1, found.length - 1)
    else if (e.key === 'ArrowUp') at = Math.max(at - 1, 0)
    else if (e.key === 'Enter') run(found[at])
    else return
    e.preventDefault()
    document.getElementById(`cmd-${at}`)?.scrollIntoView({ block: 'nearest' })
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog {@attach (d: HTMLDialogElement) => { d.showModal() }} aria-label={mode === 'move' ? 'Déplacer vers' : 'Aller à'} onclose={() => { store.palette = null }}
  onclick={(e) => { if (e.target === e.currentTarget) store.palette = null }}>
  <div class="box">
    <!-- svelte-ignore a11y_autofocus -->
    <input autofocus autocomplete="off" spellcheck="false" placeholder={mode === 'move' ? 'Déplacer vers…' : 'Dossier ou action…'} bind:value={text} oninput={() => { at = 0 }} {onkeydown}
      role="combobox" aria-expanded="true" aria-controls="cmd-list" aria-activedescendant="cmd-{at}" aria-label="Rechercher" />
    <div id="cmd-list" class="items" role="listbox" aria-label="Résultats">
      {#each found as i, n (n)}
        <button type="button" id="cmd-{n}" role="option" aria-selected={n === at} tabindex="-1" onpointermove={() => { at = n }} onclick={() => run(i)}>
          <Icon name={i.icon} /> <span class="truncate">{i.name}</span> <small class="truncate">{i.hint}</small>
        </button>
      {:else}<p class="muted">Rien à ce nom.</p>{/each}
    </div>
  </div>
</dialog>

<style>
  dialog { margin-top: 12vh; }
  input { width: 100%; height: 52px; padding: 0 20px; border: 0; border-bottom: 1px solid var(--border); outline: 0; background: transparent; font-size: 15px; }
  .items { max-height: 380px; padding: 6px; overflow-y: auto; }
  button { display: flex; align-items: center; gap: 12px; width: 100%; min-height: 36px; padding: 0 14px; border: 0; border-radius: var(--radius); background: transparent; text-align: left; cursor: pointer; }
  button[aria-selected='true'] { background: var(--accent-soft); }
  button[aria-selected='true'] > :global(.icon) { color: var(--accent-text); }
  small { margin-left: auto; max-width: 50%; color: var(--text-dim); font-size: 12px; }
  p { padding: 16px; }
</style>
