<script lang="ts">
  import Icon from '../lib/Icon.svelte'
  import type { Settings, Tag, Template } from '../lib/api'
  import { store } from '../lib/store.svelte'
  const s = $derived(store.settings as Settings)
  let name = $state('')

  const tags = (list: Tag[]): Promise<void> => store.saveSettings({ tags: list })
  const edit = (t: Tag, p: Partial<Tag>): Promise<void> => tags(s.tags.map((x) => x.id === t.id ? { ...x, ...p } : x))
  /** Le serveur n'accepte que des lettres sans accent : le vrai nom reste dans les réglages. */
  function idOf (n: string): string {
    const base = n.normalize('NFD').replace(/[^\w-]/g, '').toLowerCase().slice(0, 40) || 'etiquette'
    let id = base
    for (let i = 2; s.tags.some((t) => t.id === id); i++) id = `${base}${i}`
    return id
  }
  async function add (): Promise<void> {
    const n = name.trim()
    if (!n) return
    await tags([...s.tags, { id: idOf(n), name: n, color: '#2f6af5' }])
    name = ''
  }
  async function remove (t: Tag): Promise<void> {
    if (await store.ask({ title: `Retirer « ${t.name} » ?`, text: 'Les mails déjà étiquetés gardent leur marque sur le serveur.', ok: 'Retirer', danger: true }) !== null) await tags(s.tags.filter((x) => x.id !== t.id))
  }
  async function rename (t: Template): Promise<void> {
    const n = (await store.ask({ title: 'Renommer le modèle', ok: 'Renommer', input: t.name }))?.trim()
    if (n) await store.saveSettings({ templates: s.templates.map((x) => x.id === t.id ? { ...x, name: n } : x) })
  }
</script>

<section class="card">
  <h2>Étiquettes</h2>
  {#each s.tags as t (t.id)}
    <div class="row">
      <span class="tag"><input type="color" aria-label="Couleur de {t.name}" value={t.color} onchange={(e) => edit(t, { color: e.currentTarget.value })} />
        <input class="input" aria-label="Nom" maxlength="40" value={t.name} onchange={(e) => { const n = e.currentTarget.value.trim(); if (n) void edit(t, { name: n }); else e.currentTarget.value = t.name }} /></span>
      <button type="button" class="icon-btn danger" aria-label="Retirer {t.name}" onclick={() => remove(t)}><Icon name="trash" /></button>
    </div>
  {/each}
  <form class="row" onsubmit={(e) => { e.preventDefault(); void add() }}>
    <input class="input" placeholder="Nouvelle étiquette…" aria-label="Nouvelle étiquette" maxlength="40" autocomplete="off" bind:value={name} />
    <button type="submit" class="btn primary" disabled={!name.trim()}><Icon name="plus" /> Ajouter</button>
  </form>
</section>
<p class="help">Les étiquettes sont enregistrées sur le serveur : Thunderbird et Betterbird voient les cinq premières.</p>

<section class="card">
  <h2>Modèles de message</h2>
  {#each s.templates as t (t.id)}
    <div class="row"><span class="truncate"><b class="truncate">{t.name}</b><span class="help">{t.subject || 'Sans objet'}</span></span>
      <span class="acts"><button type="button" class="icon-btn" aria-label="Renommer {t.name}" onclick={() => rename(t)}><Icon name="pencil" /></button>
        <button type="button" class="icon-btn danger" aria-label="Supprimer {t.name}" onclick={() => store.saveSettings({ templates: s.templates.filter((x) => x.id !== t.id) })}><Icon name="trash" /></button></span></div>
  {:else}<p class="pad muted">Aucun modèle. Écrivez un message, puis bouton Modèles → Enregistrer comme modèle.</p>{/each}
</section>

<style>
  .tag { display: flex; align-items: center; gap: 12px; flex: 1; }
  .tag input[type='color'] { flex: none; width: 34px; height: 30px; padding: 2px; border: 1px solid var(--border-strong); border-radius: var(--radius); background: var(--input); cursor: pointer; }
  .acts { display: flex; flex: none; }
</style>
