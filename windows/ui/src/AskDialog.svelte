<script lang="ts">
  import type { Ask } from './lib/store.svelte'
  let { ask }: { ask: Ask & { done: (v: string | null) => void } } = $props()
  // svelte-ignore state_referenced_locally
  let value = $state(ask.input ?? '')
</script>

<dialog {@attach (d: HTMLDialogElement) => { d.showModal() }} oncancel={(e) => { e.preventDefault(); ask.done(null) }} aria-labelledby="ask-title">
  <form onsubmit={(e) => { e.preventDefault(); ask.done(value) }}>
    <h2 id="ask-title">{ask.title}</h2>
    {#if ask.text}<p class="muted">{ask.text}</p>{/if}
    <!-- svelte-ignore a11y_autofocus -->
    {#if ask.input !== undefined}<input class="input" type={ask.type ?? 'text'} bind:value required maxlength="100" aria-labelledby="ask-title" autocomplete="off" autofocus />{/if}
    <footer>
      <button type="button" class="btn ghost" onclick={() => ask.done(null)}>Annuler</button>
      <button type="submit" class={['btn', ask.danger ? 'danger' : 'primary']}>{ask.ok}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog { width: min(420px, calc(100% - 32px)); }
  form { display: grid; gap: 12px; padding: 22px; }
  p { max-height: 50vh; overflow-y: auto; white-space: pre-line; }
  h2 { font-size: 16px; font-weight: 650; }
  footer { display: flex; justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
