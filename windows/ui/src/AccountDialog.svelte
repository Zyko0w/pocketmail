<script lang="ts">
  import { untrack } from 'svelte'
  import Icon from './lib/Icon.svelte'
  import { api, errorText, type Account, type AuthKind, type Provider } from './lib/api'
  import { validEmail } from './lib/format'
  import { store } from './lib/store.svelte'

  let { existing }: { existing: Account | null } = $props()
  const old = untrack(() => existing)
  const COLORS = ['#2f6af5', '#8b5cf6', '#2fb37c', '#e59a2f', '#e5608f', '#4fb8b8']

  let email = $state(old?.email ?? '')
  let name = $state(old?.name ?? store.accounts[0]?.name ?? '')
  let password = $state('')
  let provider = $state.raw<Provider | null>(null)
  let imap = $state(old ? { ...old.imap } : { host: '', port: 993, security: 'tls' as const })
  let smtp = $state(old ? { ...old.smtp } : { host: '', port: 465, security: 'tls' as const })
  let username = $state(old?.username ?? '')
  let how = $state<AuthKind>(old?.auth ?? 'password')
  let manual = $state(false)
  let busy = $state(false)
  let error = $state('')
  let clientId = $state('')
  let clientSecret = $state('')
  // Une application Google « Personnel » ne sert qu'au compte qui l'a créée : un second Gmail a la sienne.
  let own = $state(false)

  const kinds = $derived(provider?.auth ?? ['password' as const])
  const first = $derived(how !== 'password' && provider !== null && !provider.ready.includes(how) && !old?.clientId)
  const needsClient = $derived(first || (own && how === 'google'))
  const NAMES: Record<AuthKind, string> = { password: 'Mot de passe', google: 'Google', microsoft: 'Microsoft' }

  async function attempt (f: () => Promise<void>): Promise<void> {
    busy = true
    error = ''
    try { await f() } catch (e) { error = errorText(e) } finally { busy = false }
  }
  const find = (): Promise<void> => attempt(async () => {
    const p = await api.discover(email.trim())
    if (!old) {
      imap = { ...p.imap }; smtp = { ...p.smtp }; username = p.username
      how = p.auth[0] ?? 'password'
      manual = !p.certain
    }
    provider = p
  })
  if (old) void find()

  const connect = (): Promise<void> => attempt(async () => {
    if (needsClient) {
      const id = clientId.trim()
      if (how === 'google') await api.setGoogleSecret(own ? id : '', clientSecret.trim())
      if (!own) await store.saveSettings(how === 'google' ? { googleClientId: id } : { microsoftClientId: id })
    }
    const account: Account = {
      ...(old ?? { id: '', label: '', color: COLORS[store.accounts.length % COLORS.length] ?? '', signature: '', signatureHtml: '', clientId: '', aliases: [], roles: {}, enabled: true }),
      email: email.trim(), name: name.trim(), username: username.trim(), auth: how, needsAuth: false,
      imap: $state.snapshot(imap), smtp: $state.snapshot(smtp),
      ...(own && how === 'google' ? { clientId: clientId.trim() } : {})
    }
    if (how === 'password') await api.addPasswordAccount(account, password)
    else await api.addOauthAccount(account)
    password = ''
    store.adding = null
    store.status.clear()
    store.toast(old ? 'Compte reconnecté' : 'Compte ajouté')
    await store.reload()
  })
</script>

<dialog {@attach (d: HTMLDialogElement) => { d.showModal() }} aria-labelledby="acc-title" oncancel={(e) => { if (busy) e.preventDefault() }} onclose={() => { store.adding = null }}>
  <form onsubmit={(e) => { e.preventDefault(); void (provider ? connect() : find()) }}>
    <header>
      <h2 id="acc-title" class="dialog-title">{old ? 'Reconnecter' : 'Ajouter un compte'}</h2>
      <button type="button" class="icon-btn" aria-label="Fermer" onclick={() => { store.adding = null }}><Icon name="x" /></button>
    </header>

    <div>
      <label class="label" for="email">Adresse mail</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input id="email" class="input" type="email" autocomplete="off" spellcheck="false" placeholder="prenom@exemple.fr…" required autofocus readonly={!!old} bind:value={email} oninput={() => { provider = null }} />
    </div>

    {#if provider}
      <div>
        <label class="label" for="name">Votre nom</label>
        <input id="name" class="input" autocomplete="off" placeholder="Affiché à vos correspondants…" bind:value={name} />
      </div>
      {#if kinds.length > 1}
        <div class="segmented" role="group" aria-label="Connexion">
          {#each kinds as k (k)}<button type="button" aria-pressed={how === k} onclick={() => { how = k }}>{k === 'password' ? 'Mot de passe d’application' : `Compte ${NAMES[k]}`}</button>{/each}
        </div>
      {/if}

      {#if how === 'password'}
        <div>
          <label class="label" for="pass">Mot de passe</label>
          <input id="pass" class="input" type="password" autocomplete="off" required bind:value={password} />
        </div>
        {#if provider.hint}
          <p class="help">{provider.hint}
            {#if provider.helpUrl}<button type="button" class="link" onclick={() => store.run(() => api.openUrl(provider?.helpUrl ?? ''))}>Ouvrir la page</button>{/if}</p>
        {/if}
      {:else if needsClient}
        <div class="setup">
          <p class="help">{#if own}<b>Autre compte Gmail :</b> créez son identifiant dans le mode Personnel de Google, connecté avec {email.trim()}.{:else}<b>Première fois :</b> {NAMES[how]} exige un identifiant d’application gratuit, à créer une seule fois. Il sera repris dans vos exports.{/if}
            <button type="button" class="link" onclick={() => store.run(() => api.openUrl(`https://github.com/Zyko0w/pocketmail/blob/main/docs/connexion-${how}.md`))}>Voir le guide</button></p>
          <input class="input mono" aria-label="Identifiant client" placeholder="Identifiant client…" autocomplete="off" spellcheck="false" required bind:value={clientId} />
          {#if how === 'google'}<input class="input mono" type="password" aria-label="Code secret client" placeholder="Code secret client…" autocomplete="off" required bind:value={clientSecret} />{/if}
        </div>
      {:else}
        <p class="help">Votre navigateur va s’ouvrir. Choisissez votre compte {NAMES[how]}, acceptez, et il s’ajoute ici tout seul. Pocket Mail ne voit jamais votre mot de passe.</p>
      {/if}
      {#if how === 'google' && !first}
        <label class="own"><input type="checkbox" bind:checked={own} /> <span>Utiliser un autre identifiant Google <span class="muted">· nécessaire pour un deuxième Gmail en mode Personnel</span></span></label>
      {/if}

      <details bind:open={manual}>
        <summary>Serveurs {#if provider.certain}<span class="muted">· {provider.name}</span>{/if}</summary>
        {#each [['Réception (IMAP)', imap], ['Envoi (SMTP)', smtp]] as const as [title, s] (title)}
          <fieldset>
            <legend class="label">{title}</legend>
            <input class="input" aria-label="Serveur" autocomplete="off" spellcheck="false" required bind:value={s.host} />
            <input class="input" aria-label="Port" type="number" min="1" max="65535" required bind:value={s.port} />
            <select class="input" aria-label="Sécurité" bind:value={s.security}><option value="tls">TLS</option><option value="starttls">STARTTLS</option></select>
          </fieldset>
        {/each}
        <label class="label" for="user">Identifiant</label>
        <input id="user" class="input" autocomplete="off" spellcheck="false" required bind:value={username} />
      </details>
    {/if}

    {#if error}<p class="error" role="alert"><Icon name="warning" /> <span class="selectable">{error}</span></p>{/if}
    <footer>
      <p class="help">Mots de passe gardés par Windows, jamais dans un fichier.</p>
      <button type="submit" class="btn primary" disabled={busy || !validEmail(email.trim())}>
        {#if busy}<span class="spin"><Icon name="arrowClockwise" /></span>{/if}
        {!provider ? 'Continuer' : busy && how !== 'password' ? 'En attente du navigateur…' : how === 'password' ? 'Se connecter' : `Se connecter avec ${NAMES[how]}`}
      </button>
    </footer>
  </form>
</dialog>

<style>
  form { display: grid; gap: 16px; padding: 24px; }
  header { display: flex; align-items: center; justify-content: space-between; }
  .segmented { justify-self: start; }
  .own { display: flex; align-items: flex-start; gap: 8px; font-size: 13px; }
  .link { padding: 0; border: 0; background: transparent; color: var(--accent-text); text-decoration: underline; text-underline-offset: 3px; cursor: pointer; }
  .setup { display: grid; gap: 10px; padding: 14px; border: 1px solid var(--border); border-radius: var(--radius); background: var(--bg); }
  summary { color: var(--text-muted); font-size: 13px; cursor: pointer; }
  fieldset { display: grid; grid-template-columns: minmax(0, 1fr) 84px 120px; gap: 8px; margin: 14px 0; padding: 0; border: 0; }
  legend { padding: 0; }
  footer { display: flex; align-items: center; justify-content: space-between; gap: 16px; padding-top: 16px; border-top: 1px solid var(--border); }
  .spin { display: inline-flex; }
</style>
