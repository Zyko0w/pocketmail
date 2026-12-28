<script lang="ts">
  import Icon from '../lib/Icon.svelte'
  import { api, type ContactKey, type OwnKey, type Scheme } from '../lib/api'
  import { spell } from '../lib/format'
  import { store } from '../lib/store.svelte'
  import Toggle from './Toggle.svelte'

  let own = $state.raw<OwnKey[]>([])
  let contacts = $state.raw<ContactKey[]>([])
  let adding = $state('')
  let backup = $state('')
  let password = $state('')
  const addresses = $derived([...new Set(store.accounts.flatMap((a) => [a.email, ...a.aliases]).map((e) => e.toLowerCase()))])
  const NAMES: Record<Scheme, string> = { pgp: 'OpenPGP', smime: 'S/MIME' }
  const day = (secs: number): string => new Date(secs * 1000).toLocaleDateString('fr')
  const detail = (k: OwnKey): string => [NAMES[k.scheme], k.issuer, k.expires ? `${k.expires * 1000 < Date.now() ? 'expirée le' : 'jusqu’au'} ${day(k.expires)}` : ''].filter(Boolean).join(' · ')

  async function load (): Promise<void> { own = await api.ownKeys(); contacts = await api.contactKeys() }
  void store.run(load)
  const act = (f: () => Promise<unknown>): Promise<boolean> => store.run(async () => { await f(); await load() })

  const create = (email: string): Promise<boolean> => act(async () => {
    await api.createKey(email)
    store.toast('Clé créée. Pensez à la sauvegarder.')
  })
  const bring = (): Promise<boolean> => act(async () => {
    if (await api.importOwnKey(adding, password)) { store.toast('Clé importée'); adding = password = '' }
  })
  const save = (k: OwnKey): Promise<boolean> => act(async () => {
    if (await api.exportOwnKey(k.email, k.scheme, password)) { store.toast('Sauvegarde enregistrée. Gardez-la avec son mot de passe, en lieu sûr.'); backup = password = '' }
  })
  const remove = (k: OwnKey): Promise<boolean> => act(async () => {
    if (await store.ask({ title: 'Retirer cette clé ?', text: `Sans elle, les messages chiffrés pour ${k.email} deviendront illisibles, pour toujours si vous n’en avez pas de sauvegarde.`, ok: 'Retirer', danger: true }) !== null) await api.removeOwnKey(k.email, k.scheme)
  })
  const check = (k: ContactKey): Promise<boolean> => act(async () => {
    if (!k.verified && await store.ask({ title: `Clé de ${k.email}`, text: `Lisez cette empreinte à votre correspondant, par téléphone ou de vive voix : ${spell(k.fingerprint)}. Est-ce bien la sienne ?`, ok: 'Oui, c’est la même' }) === null) return
    await api.verifyContactKey(k.email, k.scheme, !k.verified)
  })
  const add = (): Promise<boolean> => act(async () => {
    const list = await api.importContactKey()
    if (list.length) store.toast(`Clé ajoutée pour ${list.join(', ')}`)
  })
</script>

<p class="help">Un message chiffré n’est lisible que par vous et son destinataire, pas par les serveurs. Les clés s’échangent toutes seules : il suffit que votre correspondant vous écrive une fois avec un logiciel compatible (Pocket Mail, Thunderbird…).</p>

<section class="card">
  <h2>Mes clés</h2>
  {#each addresses as email (email)}
    {const mine = $derived(own.filter((k) => k.email === email))}
    {#each mine as k (k.scheme)}
      <div class="row">
        <span class="truncate"><b class="truncate">{k.email}</b><span class="help">{detail(k)}</span><span class="help mono selectable">{spell(k.fingerprint.slice(0, 40))}</span></span>
        <span class="acts">
          <button type="button" class="btn sm ghost" onclick={() => act(() => api.exportOwnKey(k.email, k.scheme, null))}>Partager</button>
          {#if k.scheme === 'pgp'}<button type="button" class="btn sm ghost" aria-expanded={backup === k.email} onclick={() => { backup = backup === k.email ? '' : k.email; adding = password = '' }}>Sauvegarder</button>{/if}
          <button type="button" class="icon-btn danger" aria-label="Retirer la clé de {k.email}" onclick={() => remove(k)}><Icon name="trash" /></button>
        </span>
      </div>
      {#if backup === k.email && k.scheme === 'pgp'}
        <form class="pad" onsubmit={(e) => { e.preventDefault(); void save(k) }}>
          <label><span class="label">Mot de passe de la sauvegarde</span><input class="input" type="password" autocomplete="new-password" minlength="10" required placeholder="10 caractères minimum…" bind:value={password} /></label>
          <button type="submit" class="btn primary">Enregistrer la sauvegarde</button>
        </form>
      {/if}
    {/each}
    {#if mine.length < 2}
      <div class="row">
        <span class="truncate">{#if mine.length}<span class="help">{email} : ajouter aussi une clé {mine[0]?.scheme === 'pgp' ? 'S/MIME' : 'OpenPGP'}</span>{:else}<b class="truncate">{email}</b><span class="help">Aucune clé</span>{/if}</span>
        <span class="acts">
          {#if !mine.some((k) => k.scheme === 'pgp')}<button type="button" class={['btn', 'sm', mine.length ? 'ghost' : 'primary']} onclick={() => create(email)}>Créer une clé</button>{/if}
          <button type="button" class="btn sm ghost" aria-expanded={adding === email} onclick={() => { adding = adding === email ? '' : email; backup = password = '' }}>Importer…</button>
        </span>
      </div>
      {#if adding === email}
        <form class="pad" onsubmit={(e) => { e.preventDefault(); void bring() }}>
          <p class="help">Clé privée OpenPGP (.asc) venue de Thunderbird ou GnuPG, ou certificat S/MIME (.p12, .pfx) remis par une autorité.</p>
          <label><span class="label">Mot de passe du fichier</span><input class="input" type="password" autocomplete="off" placeholder="Laissez vide s’il n’y en a pas…" bind:value={password} /></label>
          <button type="submit" class="btn primary">Choisir le fichier…</button>
        </form>
      {/if}
    {/if}
  {:else}<p class="pad muted">Ajoutez d’abord un compte.</p>{/each}
</section>

<section class="card">
  <h2>Clés de mes correspondants</h2>
  {#each contacts as k (k.scheme + k.email)}
    <div class="row">
      <span class="truncate"><b class="truncate">{k.email}</b><span class="help">{detail(k)}{k.verified ? ' · contrôlée' : ''}</span></span>
      <span class="acts">
        <button type="button" class="btn sm ghost" onclick={() => check(k)}>{k.verified ? 'Ne plus faire confiance' : 'Contrôler'}</button>
        <button type="button" class="icon-btn danger" aria-label="Retirer la clé de {k.email}" onclick={() => act(() => api.removeContactKey(k.email, k.scheme))}><Icon name="trash" /></button>
      </span>
    </div>
  {:else}<p class="pad muted">Aucune pour l’instant. Elles arrivent avec les messages reçus.</p>{/each}
</section>
<button type="button" class="btn ghost start" onclick={add}><Icon name="plus" /> Ajouter une clé depuis un fichier</button>

<section class="card">
  <h2>Certificats S/MIME</h2>
  <Toggle title="Demander aux autorités si un certificat est annulé" help="Déconseillé si vous tenez à la discrétion : l’autorité apprend que vous lisez un message signé, et quand." checked={store.settings?.checkRevocation ?? false} onchange={(checkRevocation) => store.saveSettings({ checkRevocation })} />
</section>

<style>
  .row .truncate { display: block; }
  .row .help { display: block; }
  .mono { font-size: 11.5px; overflow-wrap: anywhere; white-space: normal; }
  .acts { display: flex; align-items: center; gap: 6px; flex: none; }
  .pad .btn, .start { justify-self: start; }
  form { border-top: 1px solid var(--line); background: var(--bg); }
</style>
