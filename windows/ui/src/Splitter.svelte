<script lang="ts">
  import { store } from './lib/store.svelte'
  let { name, min, max, label }: { name: 'sidebarWidth' | 'listWidth', min: number, max: number, label: string } = $props()
  let start = 0
  let width = 0
  let moving = $state(false)
  const current = (): number => store.settings?.[name] ?? min
  const show = (v: number): void => { if (store.settings) store.settings = { ...store.settings, [name]: Math.round(Math.max(min, Math.min(max, v))) } }
  const save = (): void => { void store.saveSettings({ [name]: current() }) }

  function onkeydown (e: KeyboardEvent): void {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
    e.preventDefault()
    e.stopPropagation()
    show(current() + (e.key === 'ArrowRight' ? 16 : -16))
    save()
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div class={{ splitter: true, moving }} role="separator" aria-orientation="vertical" aria-label={label} aria-valuenow={current()} aria-valuemin={min} aria-valuemax={max} tabindex="0" {onkeydown}
  onpointerdown={(e) => { moving = true; start = e.clientX; width = current(); e.currentTarget.setPointerCapture(e.pointerId) }}
  onpointermove={(e) => { if (moving) show(width + e.clientX - start) }}
  onpointerup={() => { if (moving) { moving = false; save() } }}></div>

<style>
  .splitter { position: relative; z-index: 5; width: 9px; margin: 0 -5px 0 -4px; cursor: col-resize; touch-action: none; }
  .splitter::after { content: ''; position: absolute; inset: 0 4px; background: transparent; transition: background var(--duration) var(--ease); }
  .splitter:hover::after, .splitter:focus-visible::after, .moving::after { background: var(--accent); }
  .splitter:focus-visible { outline: 0; }
</style>
