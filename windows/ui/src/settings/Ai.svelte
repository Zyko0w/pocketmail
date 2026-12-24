<script lang="ts">
  import Icon from '../lib/Icon.svelte'
  import type { Settings } from '../lib/api'
  import { store } from '../lib/store.svelte'
  import Toggle from './Toggle.svelte'
  const mcp = $derived((store.settings as Settings).mcp)
  const set = (p: Partial<Settings['mcp']>): Promise<void> => store.saveSettings({ mcp: { ...mcp, ...p } })
  const desktop = $derived(JSON.stringify({ mcpServers: { 'pocket-mail': { command: store.executable, args: ['--mcp'] } } }, null, 2))
  const code = $derived(`claude mcp add pocket-mail -- "${store.executable}" --mcp`)
  const copy = (text: string): Promise<boolean> => store.run(async () => { await navigator.clipboard.writeText(text); store.toast('Copié') })
  const hide = (id: string, visible: boolean): Promise<void> =>
    set({ hiddenAccounts: visible ? mcp.hiddenAccounts.filter((x) => x !== id) : [...mcp.hiddenAccounts, id] })
</script>

<p class="help">Pocket Mail parle le protocole MCP : Claude, ou toute IA compatible, peut lire et ranger vos mails depuis ce PC. Les mails lus sont transmis à cette IA.</p>
<section class="card">
  <h2>Ce que l’IA peut faire</h2>
  <Toggle title="Autoriser une IA à lire mes mails" help="Lecture et recherche uniquement." checked={mcp.enabled} onchange={(enabled) => set({ enabled })} />
  <Toggle title="Trier" help="Déplacer, archiver, étiqueter, mettre à la corbeille. Jamais d’effacement définitif." disabled={!mcp.enabled} checked={mcp.organize} onchange={(organize) => set({ organize })} />
  <label class="row"><span><b>Écrire</b><span class="help">« Envoyer » laisse l’IA écrire en votre nom sans relecture : un mail piégé pourrait en abuser.</span></span>
    <select class="input" disabled={!mcp.enabled} value={mcp.send} onchange={(e) => set({ send: e.currentTarget.value as Settings['mcp']['send'] })}>
      <option value="off">Jamais</option><option value="drafts">Brouillons seulement</option><option value="send">Envoyer</option></select></label>
</section>
{#if mcp.enabled}
  <section class="card">
    <h2>Comptes visibles</h2>
    {#each store.accounts as a (a.id)}<Toggle title={a.email} checked={!mcp.hiddenAccounts.includes(a.id)} onchange={(on) => hide(a.id, on)} />{/each}
  </section>
  <section class="card">
    <h2>Connexion</h2>
    <div class="pad">
      <div class="head"><b>Claude Desktop</b><button type="button" class="btn sm ghost" onclick={() => copy(desktop)}><Icon name="copy" size={13} /> Copier</button></div>
      <p class="help">Paramètres → Développeur → Modifier la config, collez, puis redémarrez Claude.</p>
      <pre class="selectable">{desktop}</pre>
      <div class="head"><b>Claude Code</b><button type="button" class="btn sm ghost" onclick={() => copy(code)}><Icon name="copy" size={13} /> Copier</button></div>
      <pre class="selectable">{code}</pre>
      <p class="help">Ensuite, demandez par exemple : « Range les factures de ma boîte dans le dossier Factures ».</p>
    </div>
  </section>
{/if}

<style>
  .head { display: flex; align-items: center; justify-content: space-between; }
  pre { margin: 0; padding: 14px; border: 1px solid var(--border); border-radius: var(--radius); background: var(--bg); color: var(--accent-text); font: 12px/1.6 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; }
</style>
