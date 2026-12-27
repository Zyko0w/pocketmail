<script lang="ts">
  import Icon from '../lib/Icon.svelte'
  import type { IconName } from '../lib/icons'
  import { store } from '../lib/store.svelte'
  import Accounts from './Accounts.svelte'
  import Ai from './Ai.svelte'
  import General from './General.svelte'
  import Keys from './Keys.svelte'
  import Rules from './Rules.svelte'
  import Tags from './Tags.svelte'
  import Transfer from './Transfer.svelte'

  const TABS: [string, string, IconName][] = [
    ['accounts', 'Comptes', 'user'], ['general', 'Général', 'gear'], ['rules', 'Règles', 'funnel'], ['tags', 'Étiquettes', 'tag'], ['keys', 'Chiffrement', 'lock'], ['ai', 'IA', 'robot'], ['transfer', 'Changer d’appareil', 'arrowsDownUp']
  ]
  const Tab = $derived({ general: General, rules: Rules, tags: Tags, keys: Keys, ai: Ai, transfer: Transfer }[store.settingsTab] ?? Accounts)
</script>

<main>
  <header>
    <h1>Réglages</h1>
    <div class="tabs" role="tablist" aria-label="Sections">
      {#each TABS as [id, name, icon] (id)}
        <button type="button" role="tab" aria-selected={store.settingsTab === id} onclick={() => { store.settingsTab = id }}><Icon name={icon} /> {name}</button>
      {/each}
    </div>
    <button type="button" class="icon-btn" title="Fermer (Échap)" aria-label="Fermer les réglages" onclick={() => { store.screen = 'mail' }}><Icon name="x" /></button>
  </header>
  <div class="body" role="tabpanel"><div class="inner"><Tab /></div></div>
</main>

<style>
  main { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
  header { display: flex; align-items: center; gap: 28px; flex: none; height: 64px; padding: 0 16px 0 28px; border-bottom: 1px solid var(--border); }
  h1 { font: 400 19px/1 var(--display); letter-spacing: -0.02em; text-transform: uppercase; }
  .tabs { display: flex; flex: 1; align-self: stretch; gap: 4px; min-width: 0; overflow-x: auto; }
  .tabs button { position: relative; display: flex; align-items: center; gap: 8px; padding: 0 12px; border: 0; background: transparent; color: var(--text-muted); font-size: 13.5px; font-weight: 500; white-space: nowrap; cursor: pointer; }
  .tabs button:hover, .tabs button[aria-selected='true'] { color: var(--text); }
  .tabs button[aria-selected='true']::after { content: ''; position: absolute; inset: auto 12px 0; height: 3px; border-radius: 3px 3px 0 0; background: var(--accent); }
  .body { flex: 1; min-height: 0; overflow-y: auto; }
  .inner { display: grid; gap: 16px; max-width: 760px; padding: 28px 28px 64px; }
  .inner :global(.card) { border: 1px solid var(--border); border-radius: var(--radius-lg); background: var(--surface); }
  .inner :global(.card > h2) { padding: 14px 18px; border-bottom: 1px solid var(--border); font: 500 11px/1.4 var(--mono); letter-spacing: 0.09em; text-transform: uppercase; color: var(--text-muted); }
  .inner :global(.pad) { display: grid; gap: 12px; padding: 18px; }
  .inner :global(.row) { display: flex; align-items: center; justify-content: space-between; gap: 20px; min-height: 58px; padding: 11px 18px; }
  .inner :global(.row + .row) { border-top: 1px solid var(--line); }
  .inner :global(.row > :first-child) { min-width: 0; }
  .inner :global(.row b) { display: block; font-size: 13.5px; font-weight: 550; }
  .inner :global(.row > select.input) { width: auto; max-width: 260px; }
</style>
