<script lang="ts">
  import Icon from './lib/Icon.svelte'
  import { api, type Person } from './lib/api'
  import { full_address, parsePeople, validEmail, who } from './lib/format'

  let { people = $bindable(), label, focus = false }: { people: Person[], label: string, focus?: boolean } = $props()
  let text = $state('')
  let hints = $state.raw<Person[]>([])
  let at = $state(0)
  const uid = $props.id()

  async function look (): Promise<void> {
    const asked = text
    const found = asked.trim().length > 1 ? await api.suggest(asked).catch(() => []) : []
    if (asked !== text) return
    hints = found.filter((p) => !people.some((x) => x.email === p.email)).slice(0, 6)
    at = 0
  }
  function add (list: Person[]): void {
    people = [...people, ...list.filter((p) => !people.some((x) => x.email.toLowerCase() === p.email.toLowerCase()))]
    text = ''
    hints = []
  }
  /** Valide ce qui est encore en cours de frappe. */
  export function commit (): void { if (text.trim()) add(parsePeople(text)) }

  function onkeydown (e: KeyboardEvent): void {
    if (hints.length && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
      e.preventDefault()
      at = (at + (e.key === 'ArrowDown' ? 1 : hints.length - 1)) % hints.length
    } else if ((e.key === 'Enter' && !e.ctrlKey) || (e.key === 'Tab' && text.trim())) {
      e.preventDefault()
      const h = hints[at]
      if (h) add([h]); else commit()
    } else if ([',', ';'].includes(e.key) && validEmail(text.trim())) { e.preventDefault(); commit() }
    else if (e.key === 'Backspace' && !text) people = people.slice(0, -1)
    else if (e.key === 'Escape' && hints.length) { e.stopPropagation(); hints = [] }
  }
</script>

<div class="field">
  <label for={uid}>{label}</label>
  {#each people as p (p.email)}
    <span class={['chip', !validEmail(p.email) && 'bad']} title={full_address(p)}>{who(p)}
      <button type="button" aria-label="Retirer {who(p)}" onclick={() => { people = people.filter((x) => x !== p) }}><Icon name="x" size={10} /></button></span>
  {/each}
  <!-- svelte-ignore a11y_autofocus -->
  <input id={uid} autocomplete="off" spellcheck="false" bind:value={text} oninput={look} {onkeydown} onblur={() => { commit(); hints = [] }} autofocus={focus}
    role="combobox" aria-expanded={hints.length > 0} aria-controls="{uid}-list" aria-autocomplete="list" aria-activedescendant={hints.length ? `${uid}-${at}` : undefined} />
  {#if hints.length}
    <ul id="{uid}-list" role="listbox">
      {#each hints as p, i (p.email)}
        <li id="{uid}-{i}" role="option" aria-selected={i === at} onpointerdown={(e) => { e.preventDefault(); add([p]) }}><b>{who(p)}</b> <span class="muted">{p.email}</span></li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .field { position: relative; display: flex; flex-wrap: wrap; align-items: center; gap: 6px; min-height: 42px; padding: 6px 18px; border-bottom: 1px solid var(--line); }
  label { width: 52px; color: var(--text-dim); font-size: 13px; }
  input { flex: 1; min-width: 140px; height: 28px; padding: 0; border: 0; outline: 0; background: transparent; }
  .chip { display: inline-flex; align-items: center; gap: 4px; max-width: 260px; height: 26px; padding: 0 4px 0 10px; border-radius: 999px; background: var(--accent-soft); font-size: 13px; }
  .chip.bad { background: var(--danger-soft); color: var(--danger); }
  .chip button { display: grid; place-items: center; width: 18px; height: 18px; padding: 0; border: 0; border-radius: 50%; background: transparent; cursor: pointer; }
  .chip button:hover { background: var(--surface-3); }
  ul { position: absolute; top: 100%; left: 64px; z-index: 5; min-width: 320px; margin: 2px 0 0; padding: 5px; border: 1px solid var(--border-strong); border-radius: var(--radius); background: var(--surface-2); box-shadow: var(--shadow); list-style: none; }
  li { padding: 6px 10px; border-radius: var(--radius-sm); font-size: 13px; cursor: pointer; }
  li[aria-selected='true'], li:hover { background: var(--accent-soft); }
</style>
