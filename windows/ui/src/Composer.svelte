<script lang="ts">
  import { untrack } from 'svelte'
  import Icon from './lib/Icon.svelte'
  import PeopleInput from './PeopleInput.svelte'
  import { api, errorText, type Draft, type Possible } from './lib/api'
  import { escapeHtml, full_address, signatureOf, size, validEmail } from './lib/format'
  import type { IconName } from './lib/icons'
  import { store, type OpenCompose } from './lib/store.svelte'

  let { compose }: { compose: OpenCompose } = $props()
  const initial = untrack(() => compose)
  const cid = initial.id
  let draft = $state<Draft>(structuredClone($state.snapshot(initial.draft) as Draft))
  let files = $state.raw(initial.files)
  let copies = $state(initial.draft.cc.length + initial.draft.bcc.length > 0)
  let big = $state(false)
  let busy = $state(false)
  let saved = $state('')
  let dirty = $state(false)
  let dropping = $state(false)
  let editor: HTMLDivElement | undefined = $state()
  const inputs: (ReturnType<typeof PeopleInput> | undefined)[] = $state([])
  let timer: ReturnType<typeof setTimeout> | undefined
  let saving: Promise<boolean> | null = null
  let can = $state.raw<Possible>({ sign: false, encrypt: false, scheme: null, missing: [] })
  let picker = $state<'text' | 'back' | null>(null)
  let imageInput: HTMLInputElement | undefined = $state()
  let wrote = initial.draft.html
  $effect(() => { store.titles.set(cid, draft.subject) })
  // À chaque destinataire ajouté ou retiré : peut-on lui écrire en chiffrant ?
  $effect(() => {
    const [from, to] = [draft.from, [...draft.to, ...draft.cc].map((p) => p.email)]
    let gone = false
    api.possible(from, to).then((p) => { if (!gone && p) can = p }, () => {})
    return () => { gone = true }
  })
  const quoted = initial.draft.protect === 'encrypt'
  async function toggle (to: 'sign' | 'encrypt'): Promise<void> {
    if (!can.sign) {
      if (await store.ask({ title: 'Créer une clé de chiffrement ?', text: `Une clé OpenPGP sera créée pour ${draft.from} et rangée dans le coffre de Windows. Vos correspondants la recevront avec vos prochains messages.`, ok: 'Créer ma clé' }) === null) return
      if (!await store.run(() => api.createKey(draft.from))) return
      can = await api.possible(draft.from, [...draft.to, ...draft.cc].map((p) => p.email))
      draft.protect = to
      return touch()
    }
    if (draft.protect === 'encrypt' && quoted && await store.ask({ title: 'Répondre sans chiffrer ?', text: 'Le message d’origine était chiffré. Son texte cité partirait en clair.', ok: 'Ne plus chiffrer', danger: true }) === null) return
    draft.protect = draft.protect === to ? 'none' : to
    touch()
  }
  $effect(() => () => { store.titles.delete(cid) })

  const senders = $derived(store.accounts.filter((a) => a.enabled).flatMap((a) => [a.email, ...a.aliases].map((e) => ({ a, e }))))

  function load (el: HTMLDivElement): () => void {
    editor = el
    void untrack(async () => {
      el.innerHTML = await api.cleanHtml(draft.html)
      wrote = el.innerHTML
      if (draft.to.length) { el.focus(); getSelection()?.collapse(el, 0) }
    })
    return () => clearTimeout(timer)
  }
  /** Changer d'expéditeur change la signature, si elle n'a pas été retouchée. */
  async function resign (from: string, to: string): Promise<void> {
    const [a, b] = [store.account(from), store.account(to)]
    if (!editor || !a || !b || a === b) return
    const clean = (html: string): string => { const t = document.createElement('template'); t.innerHTML = html; return t.innerHTML }
    const old = clean(signatureOf(a))
    // Toujours par le nettoyage de Rust : cette page n'affiche aucun HTML brut.
    const next = await api.cleanHtml(signatureOf(b))
    if (old && editor?.innerHTML.includes(old)) editor.innerHTML = editor.innerHTML.replace(old, () => next)
  }
  function touch (): void {
    dirty = true
    clearTimeout(timer)
    // Le brouillon part sur le serveur, jamais sur le disque.
    timer = setTimeout(() => void save(), 8000)
  }
  function current (): Draft {
    inputs.forEach((i) => i?.commit())
    return { ...($state.snapshot(draft) as Draft), html: editor?.innerHTML ?? '' }
  }
  async function save (loud = false): Promise<boolean> {
    if (busy) return false
    clearTimeout(timer)
    if (saving) await saving
    dirty = false
    saving = api.saveDraft(current(), files.map((f) => f.id)).then((at) => {
      draft.draft = at
      void store.checkLater()
      saved = `Brouillon enregistré à ${new Date().toLocaleTimeString('fr', { hour: '2-digit', minute: '2-digit' })}`
      return true
    }, (e: unknown) => {
      dirty = true
      saved = 'Brouillon non enregistré'
      if (loud) store.toast(errorText(e), { bad: true })
      return false
    })
    const ok = await saving
    saving = null
    return ok
  }

  async function send (at: number | null = null): Promise<void> {
    if (busy) return
    const d = current()
    const all = [...d.to, ...d.cc, ...d.bcc]
    if (!all.length) return void store.toast('Ajoutez au moins un destinataire.', { bad: true })
    const wrong = all.find((p) => !validEmail(p.email))
    if (wrong) return void store.toast(`Adresse incorrecte : ${wrong.email}`, { bad: true })
    if (!d.subject.trim() && await store.ask({ title: 'Envoyer sans objet ?', ok: at ? 'Programmer' : 'Envoyer' }) === null) return
    if (d.protect === 'encrypt') {
      const p = await api.possible(d.from, [...d.to, ...d.cc].map((x) => x.email)).catch(() => can)
      if (!p.encrypt) return void store.toast(`Impossible de chiffrer : pas de clé pour ${p.missing.join(', ')}. Demandez-lui de vous écrire d’abord, ou importez sa clé.`, { bad: true, ms: 12_000 })
      if (d.bcc.length) return void store.toast('Un message chiffré trahirait ses copies cachées. Retirez-les.', { bad: true })
    }
    const written = (editor?.innerText ?? '').split(/a écrit :/)[0] ?? ''
    if (/pi[èe]ces? jointes?|ci-joint|en pj\b/i.test(written) && !files.length && !d.forwarded.length &&
      await store.ask({ title: 'Pièce jointe oubliée ?', text: 'Vous parlez d’une pièce jointe, mais il n’y en a pas.', ok: 'Envoyer quand même' }) === null) return
    busy = true
    clearTimeout(timer)
    if (saving) await saving
    const c = { draft: { ...d, draft: ($state.snapshot(draft) as Draft).draft }, files }
    if (!await (at ? store.schedule(cid, c, at) : store.send(cid, c))) busy = false
  }

  async function close (): Promise<void> {
    if (dirty && !await save(true)) return
    void api.releaseFiles(files.map((f) => f.id))
    store.closeCompose(cid)
  }
  async function discard (): Promise<void> {
    if (await store.ask({ title: 'Jeter ce message ?', ok: 'Jeter', danger: true }) === null) return
    busy = true
    clearTimeout(timer)
    if (saving) await saving
    const at = draft.draft
    if (at) await store.run(() => api.purge([$state.snapshot(at)]))
    void api.releaseFiles(files.map((f) => f.id))
    store.closeCompose(cid)
  }

  async function attach (list: Iterable<File>): Promise<void> {
    for (const f of list) await store.run(async () => { files = [...files, await api.addFile(f)] })
    touch()
  }
  async function pick (): Promise<void> {
    await store.run(async () => { files = [...files, ...await api.pickFiles()] })
    touch()
  }
  async function paste (e: ClipboardEvent): Promise<void> {
    const c = e.clipboardData
    if (!c) return
    e.preventDefault()
    // Une capture d'écran collée va dans le texte ; un autre fichier devient une pièce jointe.
    const html = c.getData('text/html')
    if (c.files.length && !html) {
      const images = [...c.files].filter((f) => INLINE.test(f.type))
      await embed(images)
      const rest = [...c.files].filter((f) => !images.includes(f))
      return rest.length ? attach(rest) : undefined
    }
    const clean = html ? await api.cleanHtml(html) : escapeHtml(c.getData('text/plain')).replaceAll('\n', '<br>')
    document.execCommand('insertHTML', false, clean)
  }

  const INLINE = /^image\/(png|jpeg|gif|webp)$/
  /** Insère des images dans le texte ; les trop lourdes sont jointes. */
  async function embed (list: File[]): Promise<void> {
    for (const f of list) {
      if (f.size > 3 << 20) { await attach([f]); continue }
      const url = await new Promise<string>((resolve, reject) => {
        const r = new FileReader()
        r.onload = () => resolve(String(r.result))
        r.onerror = () => reject(new Error('Image illisible.'))
        r.readAsDataURL(f)
      })
      format('insertHTML', `<img src="${url}" alt="">`)
    }
  }

  const COLORS = ['#6b7280', '#d92d20', '#c2570c', '#15803d', '#2563eb', '#9333ea']
  const MARKS = ['transparent', '#fff2a8', '#ffd6a5', '#c9f2d4', '#cfe3ff', '#f3d1fb']
  function paint (color: string): void {
    document.execCommand('styleWithCSS', false, 'true')
    format(picker === 'back' ? 'hiliteColor' : 'foreColor', color)
    document.execCommand('styleWithCSS', false, 'false')
    picker = null
  }

  /** Modèles : insérer, ou garder le message en cours. */
  function models (e: MouseEvent): void {
    const list = store.settings?.templates ?? []
    store.menu = {
      x: e.clientX, y: e.clientY,
      items: [...list.map((t) => ({ name: t.name, icon: 'file' as const, run: async () => {
        if (!draft.subject) draft.subject = t.subject
        const html = await api.cleanHtml(t.html)
        // Message encore vierge : le modèle le remplit. Sinon, il s'insère au curseur.
        if (editor && editor.innerHTML === wrote) { editor.focus(); getSelection()?.collapse(editor, 0) }
        format('insertHTML', html)
      } })), { name: 'Enregistrer comme modèle…', icon: 'plus' as const, run: async () => {
        const name = (await store.ask({ title: 'Nom du modèle', ok: 'Enregistrer', input: draft.subject }))?.trim()
        if (!name) return
        await store.saveSettings({ templates: [...list, { id: crypto.randomUUID(), name, subject: draft.subject, html: editor?.innerHTML ?? '' }] })
        store.toast('Modèle enregistré')
      } }]
    }
  }

  // `execCommand` est ancien mais reste l'éditeur natif de WebView2 : aucune bibliothèque à charger.
  function format (cmd: string, value?: string): void { editor?.focus(); document.execCommand(cmd, false, value); touch() }
  async function addLink (): Promise<void> {
    const s = getSelection()
    const range = s?.rangeCount ? s.getRangeAt(0) : null
    const url = (await store.ask({ title: 'Adresse du lien', ok: 'Insérer', input: 'https://' }))?.trim()
    if (!url || !/^https?:\/\/\S+$/i.test(url)) return
    editor?.focus()
    if (range) { s?.removeAllRanges(); s?.addRange(range) }
    if (range?.collapsed) format('insertHTML', `<a href="${escapeHtml(url)}">${escapeHtml(url)}</a>`)
    else format('createLink', url)
  }
  const TOOLS: [IconName, string, () => void][] = [
    ['textB', 'Gras (Ctrl+B)', () => format('bold')], ['textI', 'Italique (Ctrl+I)', () => format('italic')],
    ['textU', 'Souligné (Ctrl+U)', () => format('underline')], ['list', 'Liste', () => format('insertUnorderedList')],
    ['quotes', 'Citation', () => format('formatBlock', 'blockquote')], ['link', 'Lien', () => void addLink()],
    ['image', 'Image dans le texte', () => imageInput?.click()]
  ]
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class={['composer', big && 'big', dropping && 'dropping', compose.small && 'small']} role="dialog" aria-label="Nouveau message" tabindex="-1"
  onkeydown={(e) => {
    if (e.ctrlKey && e.key === 'Enter') { e.preventDefault(); void send() }
    if (e.ctrlKey && e.key === 's') { e.preventDefault(); void save(true) }
    if (e.key === 'Escape') void close()
  }}
  ondragover={(e) => { if (e.dataTransfer?.types.includes('Files')) { e.preventDefault(); dropping = true } }} ondragleave={() => { dropping = false }}
  ondrop={(e) => { e.preventDefault(); dropping = false; if (e.dataTransfer?.files.length) void attach(e.dataTransfer.files) }}>
  <header>
    <b class="truncate">{draft.subject || 'Nouveau message'}</b>
    <span class="muted state" aria-live="polite">{saved}</span>
    <button type="button" class="icon-btn" aria-label="Replier en bas" title="Replier en bas" onclick={() => store.focusCompose(null)}><Icon name="minus" /></button>
    <button type="button" class="icon-btn" aria-label={big ? 'Réduire' : 'Agrandir'} title={big ? 'Réduire' : 'Agrandir'} onclick={() => { big = !big }}><Icon name="arrowsDownUp" /></button>
    <button type="button" class="icon-btn" aria-label="Fermer et garder le brouillon" title="Fermer (le brouillon est gardé)" onclick={close}><Icon name="x" /></button>
  </header>

  <div class="fields" oninput={touch}>
    {#if senders.length > 1}
      <div class="line"><label for="from">De</label>
        <select id="from" value={`${draft.account}\n${draft.from}`} disabled={!!draft.draft} title={draft.draft ? 'Le brouillon est déjà enregistré sur ce compte' : undefined}
          onchange={(e) => { const before = draft.account; [draft.account = '', draft.from = ''] = e.currentTarget.value.split('\n'); void resign(before, draft.account) }}>
          {#each senders as { a, e } (a.id + e)}<option value={`${a.id}\n${e}`}>{full_address({ name: a.name, email: e })}</option>{/each}
        </select>
      </div>
    {/if}
    <div class="to">
      <PeopleInput bind:this={inputs[0]} bind:people={draft.to} label="À" focus={!draft.to.length} />
      {#if !copies}<button type="button" class="cc" onclick={() => { copies = true }}>Cc Cci</button>{/if}
    </div>
    {#if copies}
      <PeopleInput bind:this={inputs[1]} bind:people={draft.cc} label="Cc" />
      <PeopleInput bind:this={inputs[2]} bind:people={draft.bcc} label="Cci" />
    {/if}
    {#if draft.protect !== 'none'}
      <div class={['shield', draft.protect === 'encrypt' && !can.encrypt && 'bad']} role="status"><Icon name={draft.protect === 'encrypt' ? 'lock' : 'seal'} size={14} />
        {#if draft.protect === 'sign'}Signé : le destinataire pourra vérifier que ce message vient de vous.
        {:else if can.encrypt || !can.missing.length}Chiffré et signé. {can.scheme === 'smime' ? 'L’objet et les adresses restent lisibles.' : 'L’objet aussi est chiffré ; les adresses restent lisibles.'}
        {:else}Pas de clé pour {can.missing.join(', ')}.{/if}</div>
    {/if}
    <div class="line"><label for="subject">Objet</label><input id="subject" autocomplete="off" bind:value={draft.subject} /></div>
  </div>

  <div class="editor" contenteditable="true" role="textbox" aria-multiline="true" aria-label="Message" tabindex="0" spellcheck="true" oninput={touch} onpaste={paste} {@attach load}></div>

  {#if files.length || draft.forwarded.length}
    <ul>
      {#each files as f (f.id)}
        <li><Icon name="paperclip" size={13} /> <span class="truncate">{f.name}</span> <small>{size(f.size)}</small>
          <button type="button" class="icon-btn" aria-label="Retirer {f.name}" onclick={() => { files = files.filter((x) => x !== f); void api.releaseFiles([f.id]); touch() }}><Icon name="x" size={11} /></button></li>
      {/each}
      {#each draft.forwarded as f (f.part)}
        <li><Icon name="paperclip" size={13} /> <span class="truncate">{f.name}</span>
          <button type="button" class="icon-btn" aria-label="Retirer {f.name}" onclick={() => { draft.forwarded = draft.forwarded.filter((x) => x !== f); touch() }}><Icon name="x" size={11} /></button></li>
      {/each}
    </ul>
  {/if}

  <footer>
    <button type="button" class="btn primary" title="Envoyer (Ctrl+Entrée)" disabled={busy} onclick={() => send()}><Icon name="paperPlane" /> Envoyer</button>
    <button type="button" class="icon-btn" title="Programmer l’envoi" aria-label="Programmer l’envoi" disabled={busy} onclick={(e) => store.pickDate(e.clientX, e.clientY - 260, 'Envoyer le', (at) => send(at))}><Icon name="clock" /></button>
    <button type="button" class="icon-btn" title="Joindre un fichier" aria-label="Joindre un fichier" onclick={pick}><Icon name="paperclip" /></button>
    <button type="button" class={['icon-btn', draft.protect === 'encrypt' && 'on']} title={can.sign && can.missing.length ? `Chiffrer (pas de clé pour ${can.missing.join(', ')})` : 'Chiffrer'} aria-label="Chiffrer" aria-pressed={draft.protect === 'encrypt'} onclick={() => toggle('encrypt')}><Icon name={draft.protect === 'encrypt' ? 'lock' : 'lockOpen'} /></button>
    <button type="button" class={['icon-btn', draft.protect === 'sign' && 'on']} title="Signer" aria-label="Signer" aria-pressed={draft.protect === 'sign'} onclick={() => toggle('sign')}><Icon name="seal" /></button>
    <button type="button" class={['icon-btn', draft.receipt && 'on']} title="Demander une confirmation de lecture" aria-label="Demander une confirmation de lecture" aria-pressed={draft.receipt} onclick={() => { draft.receipt = !draft.receipt; touch() }}><Icon name="checks" /></button>
    <span class="sep"></span>
    {#each TOOLS as [icon, name, run] (icon)}
      <button type="button" class="icon-btn" title={name} aria-label={name} onpointerdown={(e) => e.preventDefault()} onclick={run}><Icon name={icon} /></button>
    {/each}
    <span class="colors">
      <button type="button" class="icon-btn" title="Couleur du texte" aria-label="Couleur du texte" aria-expanded={picker === 'text'} onpointerdown={(e) => e.preventDefault()} onclick={() => { picker = picker === 'text' ? null : 'text' }}><Icon name="palette" /></button>
      <button type="button" class="icon-btn" title="Surligner" aria-label="Surligner" aria-expanded={picker === 'back'} onpointerdown={(e) => e.preventDefault()} onclick={() => { picker = picker === 'back' ? null : 'back' }}><Icon name="highlighter" /></button>
      {#if picker}
        <span class="swatches">{#each picker === 'text' ? COLORS : MARKS as color (color)}<button type="button" class={{ none: color === 'transparent' }} style:background={color} aria-label={color === 'transparent' ? 'Aucun surlignage' : color} onpointerdown={(e) => e.preventDefault()} onclick={() => paint(color)}></button>{/each}</span>
      {/if}
    </span>
    <button type="button" class="icon-btn" title="Modèles" aria-label="Modèles" onpointerdown={(e) => e.preventDefault()} onclick={models}><Icon name="file" /></button>
    <input class="sr-only" type="file" accept="image/png,image/jpeg,image/gif,image/webp" multiple tabindex="-1" aria-hidden="true" bind:this={imageInput} onchange={(e) => { const t = e.currentTarget; void embed([...t.files ?? []]).then(() => { t.value = '' }) }} />
    <button type="button" class="icon-btn danger end" title="Jeter" aria-label="Jeter le message" disabled={busy} onclick={discard}><Icon name="trash" /></button>
  </footer>
</div>

<style>
  .composer { position: fixed; right: 20px; bottom: 20px; z-index: 40; display: flex; flex-direction: column; width: min(660px, calc(100% - 40px)); height: min(600px, calc(100% - 40px)); border: 1px solid var(--border-strong); border-radius: var(--radius-lg); background: var(--surface); box-shadow: var(--shadow); outline: 0; animation: pop 200ms var(--ease) backwards; }
  .shield { display: flex; align-items: center; gap: 8px; min-height: 32px; padding: 4px 18px; border-bottom: 1px solid var(--line); background: var(--accent-soft); color: var(--accent-text); font-size: 12.5px; }
  .shield.bad { background: var(--danger-soft); color: var(--danger); }
  .composer.small { display: none; }
  .colors { position: relative; display: flex; gap: 2px; }
  .swatches { position: absolute; bottom: 38px; left: 0; z-index: 6; display: flex; gap: 6px; padding: 8px; border: 1px solid var(--border-strong); border-radius: var(--radius); background: var(--surface-2); box-shadow: var(--shadow); }
  .swatches button { width: 24px; height: 24px; padding: 0; border: 1px solid var(--border-strong); border-radius: var(--radius-sm); cursor: pointer; }
  .swatches .none { background: linear-gradient(135deg, transparent 47%, var(--danger) 47% 53%, transparent 53%) !important; }
  .composer.big { left: 50%; right: auto; top: 24px; bottom: 24px; width: min(980px, calc(100% - 48px)); height: auto; translate: -50%; }
  .composer.dropping { border-color: var(--accent); box-shadow: 0 0 0 3px var(--accent-soft); }
  header { display: flex; align-items: center; gap: 6px; flex: none; height: 46px; padding: 0 8px 0 18px; border-bottom: 1px solid var(--border); }
  header b { font-size: 13.5px; }
  .state { margin-left: auto; font-size: 12px; white-space: nowrap; }
  .fields { flex: none; }
  .to { position: relative; }
  .cc { position: absolute; right: 14px; top: 9px; border: 0; background: transparent; color: var(--text-dim); font-size: 12.5px; cursor: pointer; }
  .cc:hover { color: var(--accent-text); }
  .line { display: flex; align-items: center; gap: 6px; min-height: 42px; padding: 0 18px; border-bottom: 1px solid var(--line); }
  .line label { width: 52px; color: var(--text-dim); font-size: 13px; }
  .line input, .line select { flex: 1; min-width: 0; height: 30px; padding: 0; border: 0; outline: 0; background: transparent; }
  .fields :focus-visible { outline: 0; }
  .fields > *:focus-within { box-shadow: inset 2px 0 var(--accent); }
  .editor { flex: 1; min-height: 80px; padding: 16px 18px; overflow-y: auto; outline: 0; font-size: 14.5px; line-height: 1.6; overflow-wrap: anywhere; }
  .editor :global(p) { margin: 0 0 6px; }
  .editor :global(a) { color: var(--accent-text); }
  /* Le destinataire lit sur fond blanc ; ici, un surlignage pâle exige un texte sombre. */
  .editor :global([style*='background-color: rgb']:not([style*=' color'])) { color: #1a1a1f; }
  .editor :global(img) { max-width: 100%; }
  .editor :global(blockquote) { margin: 10px 0; padding-left: 14px; border-left: 2px solid var(--border-strong); color: var(--text-muted); }
  ul { display: flex; flex-wrap: wrap; gap: 6px; flex: none; max-height: 90px; margin: 0; padding: 8px 18px; overflow-y: auto; border-top: 1px solid var(--line); list-style: none; }
  li { display: flex; align-items: center; gap: 7px; max-width: 280px; padding-left: 10px; border: 1px solid var(--border); border-radius: var(--radius); font-size: 12.5px; }
  li .icon-btn { width: 26px; height: 26px; }
  small { color: var(--text-dim); font: 500 11px/1 var(--mono); white-space: nowrap; }
  footer { display: flex; align-items: center; gap: 2px; flex: none; padding: 10px 12px 10px 18px; border-top: 1px solid var(--border); }
  footer .btn { margin-right: 6px; }
  .sep { width: 1px; height: 20px; margin: 0 6px; background: var(--border); }
  .end { margin-left: auto; }
</style>
