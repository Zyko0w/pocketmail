<script lang="ts">
  import Icon from './lib/Icon.svelte'
  import { store } from './lib/store.svelte'
</script>

<div class="toasts" aria-live="polite">
  {#each store.toasts as t (t.id)}
    <div class={['toast', t.bad && 'bad']} role={t.bad ? 'alert' : undefined}>
      <Icon name={t.bad ? 'warning' : 'check'} />
      <span class="selectable">{t.text}</span>
      {#if t.action}
        <button type="button" class="btn sm ghost" onclick={() => { t.action?.run(); store.dismiss(t.id) }}>{t.action.label}</button>
      {/if}
      <button type="button" class="icon-btn" aria-label="Fermer" onclick={() => store.dismiss(t.id)}><Icon name="x" size={13} /></button>
    </div>
  {/each}
</div>

<style>
  .toasts { position: fixed; left: 16px; bottom: 16px; z-index: 60; display: grid; justify-items: start; gap: 8px; pointer-events: none; }
  .toast { display: flex; align-items: center; gap: 10px; max-width: 420px; padding: 6px 6px 6px 14px; border: 1px solid var(--border-strong); border-left: 3px solid var(--accent); border-radius: var(--radius); background: var(--surface-2); box-shadow: var(--shadow); font-size: 13.5px; pointer-events: auto; animation: pop 200ms var(--ease) backwards; }
  .toast > :global(.icon) { color: var(--success); }
  .toast.bad { border-left-color: var(--danger); }
  .toast.bad > :global(.icon) { color: var(--danger); }
</style>
