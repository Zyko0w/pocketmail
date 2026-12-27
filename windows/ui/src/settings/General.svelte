<script lang="ts">
  import { api, type Settings } from '../lib/api'
  import { size } from '../lib/format'
  import { store } from '../lib/store.svelte'
  import Toggle from './Toggle.svelte'
  const s = $derived(store.settings as Settings)
  const set = (p: Partial<Settings>): Promise<void> => store.saveSettings(p)
  let used = $state(0)
  const measure = (): void => { api.storeUsage().then((n) => { used = n ?? 0 }, () => {}) }
  measure()
  async function keep (p: Partial<Settings>): Promise<void> { await set(p); measure() }
  const pick = (e: Event): string => (e.currentTarget as HTMLSelectElement).value
</script>

<section class="card">
  <h2>Apparence</h2>
  <div class="row"><b>Thème</b>
    <div class="segmented" role="group" aria-label="Thème">{#each [['system', 'Windows'], ['light', 'Clair'], ['dark', 'Sombre']] as const as [v, n] (v)}<button type="button" aria-pressed={s.theme === v} onclick={() => set({ theme: v })}>{n}</button>{/each}</div></div>
  <div class="row"><b>Lecture</b>
    <div class="segmented" role="group" aria-label="Disposition">{#each [['columns', 'À droite'], ['rows', 'En bas']] as const as [v, n] (v)}<button type="button" aria-pressed={s.layout === v} onclick={() => set({ layout: v })}>{n}</button>{/each}</div></div>
  <div class="row"><b>Liste</b>
    <div class="segmented" role="group" aria-label="Densité">{#each [['comfortable', 'Aérée'], ['compact', 'Serrée']] as const as [v, n] (v)}<button type="button" aria-pressed={s.density === v} onclick={() => set({ density: v })}>{n}</button>{/each}</div></div>
  <Toggle title="Regrouper les conversations" checked={s.threads} onchange={(threads) => set({ threads })} />
</section>

<section class="card">
  <h2>Lecture et envoi</h2>
  <Toggle title="Toujours charger les images distantes" help="Déconseillé : l’expéditeur saurait quand vous ouvrez ses mails." checked={s.remoteImages} onchange={(remoteImages) => set({ remoteImages })} />
  <Toggle title="Nettoyer les liens" help="Retire ce qui sert à vous pister (utm, fbclid…) avant d’ouvrir une page." checked={s.cleanLinks} onchange={(cleanLinks) => set({ cleanLinks })} />
  {#if s.trustedSenders.length}
    <div class="row"><span><b>Expéditeurs autorisés</b><span class="help">{s.trustedSenders.join(', ')}</span></span><button type="button" class="btn sm ghost" onclick={() => set({ trustedSenders: [] })}>Tout retirer</button></div>
  {/if}
  <label class="row"><b>Marquer comme lu après</b>
    <select class="input" value={String(s.markReadSecs)} onchange={(e) => set({ markReadSecs: Number(pick(e)) })}><option value="0">Immédiatement</option><option value="1">1 seconde</option><option value="3">3 secondes</option><option value="10">10 secondes</option></select></label>
  <label class="row"><b>Délai pour annuler un envoi</b>
    <select class="input" value={String(s.undoSendSecs)} onchange={(e) => set({ undoSendSecs: Number(pick(e)) })}><option value="0">Aucun</option><option value="5">5 secondes</option><option value="10">10 secondes</option><option value="30">30 secondes</option></select></label>
</section>

<section class="card">
  <h2>Derniers mails sur ce PC</h2>
  <label class="row"><span><b>Garder les derniers mails</b><span class="help">Pour les relire tout de suite, même sans connexion. Chiffrés, et effacés d’eux-mêmes passé ce délai.</span></span>
    <select class="input" value={String(s.keepDays)} onchange={(e) => keep({ keepDays: Number(pick(e)) })}><option value="0">Jamais</option><option value="1">1 jour</option><option value="3">3 jours</option><option value="7">7 jours</option><option value="30">30 jours</option></select></label>
  {#if s.keepDays}
    <label class="row"><span><b>Place maximale</b><span class="help">Une fois pleine, les plus anciens partent d’abord. Les grosses pièces jointes restent sur le serveur.</span></span>
      <select class="input" value={String(s.keepMb)} onchange={(e) => keep({ keepMb: Number(pick(e)) })}><option value="50">50 Mo</option><option value="200">200 Mo</option><option value="500">500 Mo</option></select></label>
    <div class="row"><span><b>Utilisé : {size(used)}</b><span class="help">Vos mails restent sur le serveur.</span></span><button type="button" class="btn sm ghost" onclick={() => store.run(async () => { await api.clearStore(); measure(); store.toast('Mails effacés de ce PC') })}>Effacer maintenant</button></div>
  {/if}
</section>

<section class="card">
  <h2>Windows</h2>
  <div class="row"><span><b>Client mail par défaut</b><span class="help">Les adresses cliquées sur le web ouvrent un nouveau message ici.</span></span><button type="button" class="btn sm ghost" onclick={() => store.run(() => api.defaultApps())}>Choisir…</button></div>
  <Toggle title="Chercher les mises à jour" help="Au démarrage, sur GitHub. Rien ne s’installe sans votre accord." checked={s.checkUpdates} onchange={(checkUpdates) => set({ checkUpdates })} />
  <Toggle title="Notifications" checked={s.notifications} onchange={(notifications) => set({ notifications })} />
  <Toggle title="Rester près de l’horloge à la fermeture" help="Continue de recevoir les mails, interface déchargée de la mémoire." checked={s.closeToTray} onchange={(closeToTray) => set({ closeToTray })} />
  <Toggle title="Démarrer avec Windows" checked={store.autostart} onchange={(on) => store.run(async () => { await api.setAutostart(on); store.autostart = on })} />
</section>
<p class="help">Pocket Mail {store.version}. <button type="button" class="btn sm ghost" onclick={() => store.offerUpdate(true)}>Chercher une mise à jour</button> {s.keepDays ? '' : 'Aucun mail n’est enregistré sur ce PC.'}</p>
