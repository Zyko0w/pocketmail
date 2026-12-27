<script lang="ts">
  import Icon from './lib/Icon.svelte'
  import { soonDate } from './lib/format'
  import { store } from './lib/store.svelte'
  const list = $derived(store.later.toSorted((a, b) => a.at - b.at))
</script>

<main>
  <header>
    <h1>En attente</h1>
    <button type="button" class="icon-btn" title="Fermer (Échap)" aria-label="Fermer" onclick={() => { store.screen = 'mail' }}><Icon name="x" /></button>
  </header>
  <div class="body">
    <p class="help">Les mails mis de côté attendent dans le dossier « Rappels » de leur compte, les messages programmés dans vos brouillons. Pocket Mail doit tourner, au moins près de l’horloge ; sinon, tout part ou revient à son prochain démarrage.</p>
    {#each list as l (l.id)}
      <div class="item">
        <Icon name={l.kind === 'send' ? 'paperPlane' : 'clock'} />
        <span class="what"><b class="truncate">{l.title || '(sans objet)'}</b><span class="help truncate">{l.kind === 'send' ? 'Départ' : 'Retour'} {soonDate(l.at)} · {store.account(l.account)?.email}</span></span>
        <button type="button" class="btn sm ghost" onclick={() => store.cancelLater(l)}>{l.kind === 'send' ? 'Annuler l’envoi' : 'Remettre maintenant'}</button>
      </div>
    {:else}<p class="muted">Rien en attente. Touche <kbd>H</kbd> sur un mail pour le revoir plus tard.</p>{/each}
  </div>
</main>

<style>
  main { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
  header { display: flex; align-items: center; justify-content: space-between; flex: none; height: 64px; padding: 0 16px 0 28px; border-bottom: 1px solid var(--border); }
  h1 { font: 400 19px/1 var(--display); letter-spacing: -0.02em; text-transform: uppercase; }
  .body { display: grid; align-content: start; gap: 10px; max-width: 760px; padding: 28px; overflow-y: auto; }
  .help { margin-bottom: 8px; }
  .item { display: flex; align-items: center; gap: 14px; padding: 12px 16px; border: 1px solid var(--border); border-radius: var(--radius-lg); background: var(--surface); }
  .what { display: grid; flex: 1; min-width: 0; }
  .what .help { margin: 0; }
</style>
