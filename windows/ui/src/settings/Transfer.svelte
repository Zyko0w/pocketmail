<script lang="ts">
  import Icon from '../lib/Icon.svelte'
  import { api } from '../lib/api'
  import { store } from '../lib/store.svelte'
  let out = $state('')
  let again = $state('')
  let back = $state('')
  let to = $state(store.accounts[0]?.id ?? '')
  let busy = $state(false)

  async function guard (f: () => Promise<unknown>): Promise<void> { busy = true; await store.run(f); busy = false }
  const save = (): Promise<void> => guard(async () => {
    if (out !== again) throw new Error('Les deux mots de passe sont différents.')
    if (await api.exportAccounts(out)) { store.toast('Export enregistré'); out = again = '' }
  })
  const mail = (): Promise<void> => guard(async () => {
    if (out.length < 10) throw new Error('Choisissez un mot de passe d’au moins 10 caractères.')
    if (out !== again) throw new Error('Les deux mots de passe sont différents.')
    const a = store.account(to) ?? store.accounts[0]
    if (!a) return
    const warning = await api.mailExport(a.id, out)
    store.toast(warning ?? `Export envoyé à ${a.email}`)
    out = again = ''
  })
  const load = (): Promise<void> => guard(async () => {
    const n = await api.importAccounts(back)
    if (n === null) return
    back = ''
    await store.reload()
    const again = store.accounts.filter((a) => a.needsAuth).length
    store.toast(`${n} comptes importés${again ? `, ${again} à revalider` : ''}`)
  })
</script>

<section class="card">
  <h2>Depuis cet appareil</h2>
  <form class="pad" onsubmit={(e) => { e.preventDefault(); void save() }}>
    <p class="help">Un seul fichier avec vos comptes, règles et réglages, chiffré par le mot de passe de votre choix. Il ne contient aucun mail. Sans ce mot de passe, le fichier est irrécupérable.</p>
    <div class="two">
      <label><span class="label">Mot de passe</span><input class="input" type="password" autocomplete="new-password" minlength="10" required placeholder="10 caractères minimum…" bind:value={out} /></label>
      <label><span class="label">Confirmation</span><input class="input" type="password" autocomplete="new-password" required bind:value={again} /></label>
    </div>
    <div class="acts">
      <button type="submit" class="btn primary" disabled={busy || !store.accounts.length}><Icon name="download" /> Enregistrer le fichier</button>
      <button type="button" class="btn ghost" disabled={busy || !store.accounts.length} onclick={mail}><Icon name="paperPlane" /> Me l’envoyer par mail</button>
      {#if store.accounts.length > 1}<select class="input" aria-label="Envoyer à" bind:value={to}>{#each store.accounts as a (a.id)}<option value={a.id}>{a.email}</option>{/each}</select>{/if}
    </div>
  </form>
</section>
<section class="card">
  <h2>Sur le nouvel appareil</h2>
  <form class="pad" onsubmit={(e) => { e.preventDefault(); void load() }}>
    <p class="help">Les comptes à mot de passe fonctionnent tout de suite. Ceux connectés avec Google ou Microsoft demandent une revalidation en un clic.</p>
    <label><span class="label">Mot de passe de l’export</span><input class="input" type="password" autocomplete="off" required bind:value={back} /></label>
    <button type="submit" class="btn ghost" disabled={busy}>Choisir le fichier…</button>
  </form>
</section>

<style>
  .two { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .acts { display: flex; flex-wrap: wrap; gap: 8px; }
  .acts .input { width: auto; }
  .btn { justify-self: start; }
</style>
