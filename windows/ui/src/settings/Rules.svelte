<script lang="ts">
  import Icon from '../lib/Icon.svelte'
  import { api, type Row, type Rule, type RuleAction, type RuleField, type RuleOp } from '../lib/api'
  import { who } from '../lib/format'
  import { folderName, store } from '../lib/store.svelte'

  let form = $state<Rule | null>(null)
  let trial = $state.raw<Row[] | null>(null)
  let trying = $state(false)
  const FIELDS: Record<RuleField, string> = { from: 'Expéditeur', to: 'Destinataire', cc: 'Copie', subject: 'Objet', body: 'Texte du mail', size: 'Taille (Ko)', attachment: 'Pièce jointe', list: 'Newsletter' }
  const OPS: Record<RuleOp, string> = { contains: 'contient', not_contains: 'ne contient pas', is: 'est exactement', starts_with: 'commence par', ends_with: 'finit par', regex: 'expression régulière', above: 'dépasse', below: 'est sous' }
  const TEXT: RuleOp[] = ['contains', 'not_contains', 'is', 'starts_with', 'ends_with', 'regex']
  const opsOf = (f: RuleField): RuleOp[] => f === 'size' ? ['above', 'below'] : f === 'attachment' || f === 'list' ? ['is'] : TEXT
  const TAGS = $derived(store.settings?.tags ?? [])
  const ACTIONS: Record<RuleAction['type'], string> = { move: 'Déplacer vers', tag: 'Étiqueter', mark_read: 'Marquer lu', flag: 'Suivre', archive: 'Archiver', trash: 'Supprimer', junk: 'Mettre en indésirable', forward: 'Transférer à' }
  const folders = $derived(store.folders.get(form?.account ?? '') ?? [])

  function setField (c: Rule['conditions'][number], f: RuleField): void {
    c.field = f
    if (!opsOf(f).includes(c.op)) { c.op = opsOf(f)[0] as RuleOp; c.value = f === 'size' ? '5000' : f === 'attachment' || f === 'list' ? 'oui' : '' }
    else if (c.value === 'oui' || c.value === 'non') c.value = ''
  }
  async function tryIt (): Promise<void> {
    if (!form) return
    trying = true
    const r = $state.snapshot(form) as Rule
    await store.run(async () => { trial = await api.tryRule(r) })
    trying = false
  }

  const save = (rules: Rule[]): Promise<boolean> => store.run(async () => { await api.setRules(rules); store.rules = rules })
  function create (): void {
    form = { id: crypto.randomUUID(), name: '', enabled: true, account: store.accounts[0]?.id ?? null, all: true, conditions: [{ field: 'from', op: 'contains', value: '' }], actions: [{ type: 'archive' }], stop: false }
    trial = null
  }
  async function submit (): Promise<void> {
    if (!form) return
    const r = $state.snapshot(form) as Rule
    r.name = r.name.trim() || r.conditions[0]?.value || 'Règle'
    if (await save(store.rules.some((x) => x.id === r.id) ? store.rules.map((x) => x.id === r.id ? r : x) : [...store.rules, r])) form = null
  }
  function setAction (i: number, type: RuleAction['type']): void {
    if (form) form.actions[i] = type === 'move' ? { type, value: folders[0]?.path ?? 'INBOX' } : type === 'tag' ? { type, value: TAGS[0]?.id ?? '$label1' } : type === 'forward' ? { type, value: '' } : { type }
  }
  const runNow = (): Promise<boolean> => store.run(async () => {
    const { moved: n, problems } = await api.runRules(store.accounts.filter((a) => a.enabled).map((a) => ({ account: a.id, folder: 'INBOX' })))
    for (const p of problems) store.toast(p, { bad: true, ms: 15_000 })
    store.toast(n ? `${n} messages rangés` : 'Rien à ranger')
    void store.refresh()
  })
</script>

<p class="help">Les règles rangent les nouveaux mails dès leur arrivée, tant que Pocket Mail est ouvert ou près de l’horloge.</p>
<section class="card">
  <h2>Règles de tri</h2>
  {#each store.rules as r (r.id)}
    <div class="row">
      <span class="truncate"><b class="truncate">{r.name}</b><span class="help">{r.conditions.map((c) => `${FIELDS[c.field]} ${OPS[c.op]} « ${c.value} »`).join(r.all ? ' et ' : ' ou ')} → {r.actions.map((a) => ACTIONS[a.type]).join(', ')}</span></span>
      <span class="acts">
        <button type="button" class="icon-btn" aria-label="Modifier {r.name}" onclick={() => { form = structuredClone($state.snapshot(r) as Rule); trial = null }}><Icon name="pencil" /></button>
        <button type="button" class="icon-btn danger" aria-label="Supprimer {r.name}" onclick={() => save(store.rules.filter((x) => x.id !== r.id))}><Icon name="trash" /></button>
        <input type="checkbox" role="switch" class="switch" aria-label="Activer {r.name}" checked={r.enabled} onchange={(e) => save(store.rules.map((x) => x.id === r.id ? { ...x, enabled: e.currentTarget.checked } : x))} />
      </span>
    </div>
  {:else}<p class="pad muted">Aucune règle. Exemple : l’expéditeur contient « newsletter » → archiver.</p>{/each}
</section>

{#if form}
  <form class="card pad" onsubmit={(e) => { e.preventDefault(); void submit() }}>
    <div class="line">
      <input class="input" aria-label="Nom de la règle" placeholder="Nom de la règle…" autocomplete="off" bind:value={form.name} />
      <select class="input" aria-label="Compte" bind:value={form.account}><option value={null}>Tous les comptes</option>{#each store.accounts as a (a.id)}<option value={a.id}>{a.email}</option>{/each}</select>
    </div>
    <div class="head"><span class="label">Si</span>
      {#if form.conditions.length > 1}<select class="input" aria-label="Combinaison" value={form.all ? 'all' : 'any'} onchange={(e) => { if (form) form.all = e.currentTarget.value === 'all' }}><option value="all">toutes les conditions</option><option value="any">au moins une</option></select>{/if}</div>
    {#each form.conditions as c, i (i)}
      <div class="line three">
        <select class="input" aria-label="Champ" value={c.field} onchange={(e) => setField(c, e.currentTarget.value as RuleField)}>{#each Object.entries(FIELDS) as [v, n] (v)}<option value={v}>{n}</option>{/each}</select>
        <select class="input" aria-label="Comparaison" bind:value={c.op}>{#each opsOf(c.field) as v (v)}<option value={v}>{OPS[v]}</option>{/each}</select>
        {#if c.field === 'attachment' || c.field === 'list'}<select class="input" aria-label="Valeur" bind:value={c.value}><option value="oui">oui</option><option value="non">non</option></select>
        {:else}<input class="input" aria-label="Valeur" required autocomplete="off" spellcheck="false" inputmode={c.field === 'size' ? 'numeric' : undefined} bind:value={c.value} />{/if}
        <button type="button" class="icon-btn" aria-label="Retirer la condition" disabled={form.conditions.length < 2} onclick={() => form?.conditions.splice(i, 1)}><Icon name="x" /></button>
      </div>
    {/each}
    <button type="button" class="btn sm ghost start" onclick={() => form?.conditions.push({ field: 'subject', op: 'contains', value: '' })}><Icon name="plus" size={13} /> Condition</button>
    <span class="label">Alors</span>
    {#each form.actions as a, i (i)}
      <div class="line acts2">
        <select class="input" aria-label="Action" value={a.type} onchange={(e) => setAction(i, e.currentTarget.value as RuleAction['type'])}>
          {#each Object.entries(ACTIONS) as [v, n] (v)}<option value={v} disabled={v === 'move' && !form.account}>{n}{v === 'move' && !form.account ? ' (choisir un compte)' : ''}</option>{/each}</select>
        {#if a.type === 'move'}<select class="input" aria-label="Dossier" bind:value={a.value}>{#each folders as f (f.path)}<option value={f.path}>{folderName(f)}</option>{/each}</select>
        {:else if a.type === 'tag'}<select class="input" aria-label="Étiquette" bind:value={a.value}>{#each TAGS as t (t.id)}<option value={t.id}>{t.name}</option>{/each}</select>
        {:else if a.type === 'forward'}<input class="input" type="email" required aria-label="Adresse" placeholder="autre@exemple.fr…" autocomplete="off" bind:value={a.value} />
        {:else}<span></span>{/if}
        <button type="button" class="icon-btn" aria-label="Retirer l’action" disabled={form.actions.length < 2} onclick={() => form?.actions.splice(i, 1)}><Icon name="x" /></button>
      </div>
    {/each}
    <button type="button" class="btn sm ghost start" onclick={() => form?.actions.push({ type: 'mark_read' })}><Icon name="plus" size={13} /> Action</button>
    <label class="check"><input type="checkbox" bind:checked={form.stop} /> Ignorer les règles suivantes</label>
    {#if trial}
      <div class="trial" role="status"><b>{trial.length ? `${trial.length} mails récents correspondent` : 'Aucun mail récent ne correspond'}</b>
        {#each trial.slice(0, 6) as r (r.account + r.uid)}<span class="help truncate">{who(r.from)} — {r.subject || '(sans objet)'}</span>{/each}</div>
    {/if}
    <div class="end"><button type="button" class="btn ghost" disabled={trying} onclick={tryIt}>{trying ? 'Essai…' : 'Essayer sans rien changer'}</button><button type="button" class="btn ghost" onclick={() => { form = null }}>Annuler</button><button type="submit" class="btn primary">Enregistrer</button></div>
  </form>
{:else}
  <div class="end startx">
    <button type="button" class="btn primary" onclick={create}><Icon name="plus" /> Nouvelle règle</button>
    {#if store.rules.length}<button type="button" class="btn ghost" onclick={runNow}>Appliquer aux 200 derniers mails</button>{/if}
  </div>
{/if}

<style>
  .row .truncate { display: block; }
  .acts { display: flex; align-items: center; gap: 4px; flex: none; }
  .line { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; align-items: center; }
  .line.three { grid-template-columns: 140px 180px minmax(0, 1fr) 32px; }
  .line.acts2 { grid-template-columns: 200px minmax(0, 1fr) 32px; }
  .head { display: flex; align-items: center; gap: 12px; }
  .head .input { width: auto; }
  .label { margin: 0; }
  .start { justify-self: start; }
  .end { display: flex; justify-content: flex-end; gap: 8px; }
  .check { display: flex; align-items: center; gap: 8px; }
  .trial { display: grid; gap: 4px; padding: 12px 14px; border: 1px solid var(--border); border-left: 3px solid var(--accent); border-radius: var(--radius); }
  .startx { justify-content: flex-start; }
</style>
