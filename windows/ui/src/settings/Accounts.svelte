<script lang="ts">
  import Icon from '../lib/Icon.svelte'
  import SignatureEditor from '../SignatureEditor.svelte'
  import { api, type Account, type Role } from '../lib/api'
  import { signatureOf } from '../lib/format'
  import { ROLE_NAMES, store } from '../lib/store.svelte'

  let editing = $state('')
  let form = $state<Account | null>(null)
  let aliases = $state('')
  const ROLES: Role[] = ['drafts', 'sent', 'archive', 'junk', 'trash']

  function edit (a: Account): void {
    editing = editing === a.id ? '' : a.id
    form = structuredClone($state.snapshot(a) as Account)
    form.signatureHtml = signatureOf(a)
    aliases = a.aliases.join(', ')
  }
  async function save (): Promise<void> {
    if (!form) return
    const a = $state.snapshot(form) as Account
    a.aliases = aliases.split(/[,;\s]+/).filter(Boolean)
    if (!a.signatureHtml) a.signature = ''
    a.roles = Object.fromEntries(Object.entries(a.roles).filter(([, v]) => v))
    if (!await store.run(() => api.updateAccount(a))) return
    editing = ''
    store.toast('Compte enregistré')
    await store.reload()
  }
  async function remove (a: Account): Promise<void> {
    if (await store.ask({ title: `Retirer ${a.email} ?`, text: 'Vos mails restent sur le serveur. Seul l’accès depuis ce PC est supprimé.', ok: 'Retirer', danger: true }) === null) return
    await store.run(() => api.removeAccount(a.id))
    await store.reload()
  }
</script>

<section class="card">
  <h2>Comptes</h2>
  {#each store.accounts as a (a.id)}
    {const s = $derived(store.status.get(a.id))}
    <div class="row">
      <div class="who"><span class="swatch" style:background={a.color}></span>
        <span class="truncate"><b class="truncate">{a.label || a.email}</b>
          <span class="help">{#if !a.enabled}En pause{:else if a.needsAuth}À reconnecter{:else if s && !s.online}{s.message ?? 'Hors ligne'}{:else}{a.imap.host}{/if}</span></span></div>
      <div class="acts">
        {#if a.needsAuth || s?.online === false}<button type="button" class="btn sm primary" onclick={() => { store.adding = a }}>Reconnecter</button>{/if}
        <button type="button" class="btn sm ghost" aria-expanded={editing === a.id} onclick={() => edit(a)}>Modifier</button>
      </div>
    </div>
    {#if editing === a.id && form}
      <form class="pad" onsubmit={(e) => { e.preventDefault(); void save() }}>
        <div class="two">
          <label><span class="label">Votre nom</span><input class="input" autocomplete="off" bind:value={form.name} /></label>
          <label><span class="label">Nom du compte</span><input class="input" autocomplete="off" placeholder={form.email} bind:value={form.label} /></label>
          <label><span class="label">Alias d’envoi</span><input class="input" autocomplete="off" placeholder="autre@exemple.fr…" bind:value={aliases} /></label>
          <label><span class="label">Couleur</span><input class="color" type="color" bind:value={form.color} /></label>
        </div>
        <div><span class="label">Signature</span><SignatureEditor bind:html={form.signatureHtml} /></div>
        <details><summary>Dossiers spéciaux</summary>
          <div class="two">
            {#each ROLES as r (r)}
              <label><span class="label">{ROLE_NAMES[r]}</span>
                <select class="input" value={form.roles[r] ?? ''} onchange={(e) => { if (form) form.roles[r] = e.currentTarget.value }}>
                  <option value="">Automatique</option>
                  {#each store.folders.get(a.id) ?? [] as f (f.path)}<option value={f.path}>{f.segments.join(' / ')}</option>{/each}
                </select></label>
            {/each}
          </div>
        </details>
        <label class="check"><input type="checkbox" bind:checked={form.enabled} /> Compte actif</label>
        <div class="acts end">
          <button type="button" class="btn danger" onclick={() => remove(a)}>Retirer le compte</button>
          <button type="submit" class="btn primary">Enregistrer</button>
        </div>
      </form>
    {/if}
  {:else}<p class="pad muted">Aucun compte pour l’instant.</p>{/each}
</section>
<button type="button" class="btn primary add" onclick={() => { store.adding = true }}><Icon name="plus" /> Ajouter un compte</button>

<style>
  .who, .acts { display: flex; align-items: center; gap: 12px; }
  .who .truncate { display: block; }
  .acts { flex: none; gap: 8px; }
  .acts.end { justify-content: space-between; }
  .swatch { flex: none; width: 10px; height: 10px; border-radius: 3px; }
  .two { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .color { width: 60px; height: 36px; padding: 3px; border: 1px solid var(--border-strong); border-radius: var(--radius); background: var(--input); cursor: pointer; }
  form { border-top: 1px solid var(--line); background: var(--bg); }
  summary { margin-bottom: 10px; color: var(--text-muted); cursor: pointer; }
  .check { display: flex; align-items: center; gap: 8px; }
  .add { justify-self: start; }
</style>
