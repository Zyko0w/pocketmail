<script lang="ts">
  import Icon from './lib/Icon.svelte'
  import { store, type Menu } from './lib/store.svelte'

  let { menu }: { menu: Menu } = $props()
  let width = $state(0)
  let height = $state(0)
  const left = $derived(Math.max(6, Math.min(menu.x, innerWidth - width - 6)))
  const top = $derived(Math.max(6, Math.min(menu.y, innerHeight - height - 6)))
  const close = (): void => { store.menu = null }

  function onkeydown (e: KeyboardEvent & { currentTarget: HTMLElement }): void {
    const all = [...e.currentTarget.querySelectorAll('button')]
    const at = all.indexOf(document.activeElement as HTMLButtonElement)
    if (e.key === 'ArrowDown') all[(at + 1) % all.length]?.focus()
    else if (e.key === 'ArrowUp') all.at(at <= 0 ? -1 : at - 1)?.focus()
    else if (e.key === 'Escape' || e.key === 'Tab') close()
    else if (e.key !== 'Enter' && e.key !== ' ') return
    else { e.stopPropagation(); return }
    e.preventDefault()
    e.stopPropagation()
  }
</script>

<svelte:window onpointerdown={close} onblur={close} onresize={close} />

<div class="menu" role="menu" tabindex="-1" bind:offsetWidth={width} bind:offsetHeight={height} style:left="{left}px" style:top="{top}px"
  {@attach (d: HTMLElement) => { d.focus() }} {onkeydown} onpointerdown={(e) => e.stopPropagation()} oncontextmenu={(e) => e.preventDefault()}>
  {#each menu.items as i (i.name)}
    <button type="button" role="menuitem" class={{ danger: i.danger }} onclick={() => { close(); void i.run() }}><Icon name={i.icon} /> {i.name}</button>
  {/each}
</div>

<style>
  .menu { position: fixed; z-index: 50; min-width: 210px; padding: 5px; border: 1px solid var(--border-strong); border-radius: var(--radius-lg); outline: 0; background: var(--surface-2); box-shadow: var(--shadow); animation: pop 140ms var(--ease) backwards; }
  button { display: flex; align-items: center; gap: 10px; width: 100%; min-height: 32px; padding: 0 10px; border: 0; border-radius: var(--radius-sm); background: transparent; font-size: 13px; text-align: left; white-space: nowrap; cursor: pointer; }
  button:hover, button:focus-visible { background: var(--accent-soft); }
  .danger { color: var(--danger); }
</style>
