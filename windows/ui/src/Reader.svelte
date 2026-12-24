<script lang="ts">
  import Icon from './lib/Icon.svelte'
  import MailFrame from './MailFrame.svelte'
  import { api, errorText, type Attachment, type MessageView, type Row } from './lib/api'
  import { fullDate, full_address, initials, key, parsePeople, ref, replyDraft, size, who, type ReplyMode } from './lib/format'
  import { store, TAGS, tagOf } from './lib/store.svelte'

  let { dark }: { dark: boolean } = $props()

  let view = $state.raw<MessageView | null>(null)
  let error = $state('')
  let images = $state(false)
  let adapt = $state(true)
  let menu = $state<'tags' | 'more' | null>(null)
  let raw = $state('')
  let details = $state(false)
  let saving = $state('')

  const row = $derived(store.open)
  const id = $derived(row ? key(row) : '')
  const files = $derived(view?.attachments.filter((a) => !a.inline) ?? [])
  const role = $derived(row ? store.folders.get(row.account)?.find((f) => f.path === row.folder)?.role : null)

  $effect(() => {
    // Ne dépend que de l'identité du message : le marquer lu ne le recharge pas.
    if (!id) { view = null; return }
    const target = store.open as Row
    let gone = false
    view = null; error = ''; images = false; raw = ''; menu = null; details = false
    api.message(ref(target), false).then((v) => {
      if (gone) return
      view = v
      const wait = store.settings?.markReadSecs ?? 1
      if (!v.seen) timer = setTimeout(() => { if (!gone) void store.mark([target], 'seen', true) }, wait * 1000)
    }, (e: unknown) => { if (!gone) error = errorText(e) })
    let timer: ReturnType<typeof setTimeout> | undefined
    return () => { gone = true; clearTimeout(timer) }
  })

  async function showImages (): Promise<void> {
    if (row) await store.run(async () => { view = await api.message(ref(row), true); images = true })
  }
  async function trust (email: string): Promise<void> {
    await store.saveSettings({ trustedSenders: [...(store.settings?.trustedSenders ?? []), email] })
    await showImages()
  }
  const allowed = $derived(images || !!store.settings?.remoteImages ||
    !!store.settings?.trustedSenders.some((t) => t.toLowerCase() === view?.from.email.toLowerCase()))

  function reply (mode: ReplyMode): void {
    const a = view && store.account(view.account)
    if (view && a) store.edit({ draft: replyDraft(view, mode, [a.email, ...a.aliases], a.signature), files: [] })
  }

  function editDraft (): void {
    if (!view) return
    store.edit({
      draft: {
        account: view.account, from: view.from.email, to: view.to, cc: view.cc, bcc: [], subject: view.subject, html: view.html ?? '',
        inReplyTo: view.references.at(-1) ?? null, references: view.references, replied: null, draft: ref(view),
        forwarded: files.map((f) => ({ message: ref(view as MessageView), part: f.part, name: f.name, mime: f.mime }))
      },
      files: []
    })
  }

  async function link (href: string, text: string): Promise<void> {
    if (/^mailto:/i.test(href)) { mailto(href); return }
    // Le texte affiche un site, le lien en ouvre un autre : signature classique du hameçonnage.
    const shown = /^(?:https?:\/\/)?([\w-]+(?:\.[\w-]+)+)/i.exec(text)?.[1]?.replace(/^www\./, '').toLowerCase()
    let real = ''
    try { real = new URL(href).hostname.replace(/^www\./, '').toLowerCase() } catch { return }
    if (shown && shown !== real && !real.endsWith(`.${shown}`) &&
      await store.ask({ title: 'Lien trompeur ?', text: `Le texte affiche «\u00a0${shown}\u00a0», mais le lien ouvre «\u00a0${real}\u00a0».`, ok: 'Ouvrir quand même', danger: true }) === null) return
    void store.run(() => api.openUrl(href))
  }
  function mailto (href: string): void {
    try {
      const u = new URL(href)
      store.write(parsePeople(decodeURIComponent(u.pathname)), u.searchParams.get('subject') ?? '')
    } catch { store.toast('Adresse illisible.', { bad: true }) }
  }

  function unsubscribe (): void {
    const u = view?.unsubscribe
    if (u?.url) void store.run(() => api.openUrl(u.url as string))
    else if (u?.mailto) mailto(u.mailto)
  }

  async function save (f: Attachment): Promise<void> {
    if (!row) return
    saving = f.part
    await store.run(async () => { if (await api.saveAttachment(ref(row), f.part, f.name)) store.toast('Fichier enregistré') })
    saving = ''
  }
  $effect(() => {
    const on = (e: Event): void => reply((e as CustomEvent<ReplyMode>).detail)
    addEventListener('reply', on)
    return () => removeEventListener('reply', on)
  })
  const RISKY = /\.(exe|msi|scr|bat|cmd|com|ps1|vbs|js|jse|wsf|hta|lnk|iso|img|jar|reg|docm|xlsm|pptm|html?|svg)$/i
</script>

<svelte:window onclick={() => { menu = null }} />

<section class="reader" aria-label="Lecture">
  {#if !row}
    <div class="none">
      <Icon name="envelopeOpen" size={34} />
      <p>Choisissez un message</p>
      <p class="keys"><kbd>J</kbd> <kbd>K</kbd> parcourir <kbd>E</kbd> archiver <kbd>R</kbd> répondre <kbd>C</kbd> écrire</p>
    </div>
  {:else}
    <div class="bar" role="toolbar" aria-label="Actions">
      {#if row.draft}
        <button type="button" class="btn sm primary" disabled={!view} onclick={editDraft}><Icon name="pencil" size={14} /> Continuer</button>
      {:else}
        <button type="button" class="btn sm ghost" title="Répondre (R)" disabled={!view} onclick={() => reply('reply')}><Icon name="reply" size={14} /> Répondre</button>
        <button type="button" class="icon-btn" title="Répondre à tous (A)" aria-label="Répondre à tous" disabled={!view} onclick={() => reply('all')}><Icon name="replyAll" /></button>
        <button type="button" class="icon-btn" title="Transférer (F)" aria-label="Transférer" disabled={!view} onclick={() => reply('forward')}><Icon name="forward" /></button>
      {/if}
      <span class="sep"></span>
      {#if role === 'archive' || role === 'junk' || role === 'trash'}
        <button type="button" class="icon-btn" title="Remettre en réception" aria-label="Remettre en réception" onclick={() => store.toRole([row], 'inbox')}><Icon name="tray" /></button>
      {:else}
        <button type="button" class="icon-btn" title="Archiver (E)" aria-label="Archiver" onclick={() => store.toRole([row], 'archive')}><Icon name="archive" /></button>
      {/if}
      <button type="button" class="icon-btn" title="Déplacer (M)" aria-label="Déplacer" onclick={() => { store.picked.clear(); store.palette = 'move' }}><Icon name="folderMove" /></button>
      <button type="button" class="icon-btn danger" title="Supprimer (Suppr)" aria-label="Supprimer" onclick={() => store.trash([row])}><Icon name="trash" /></button>
      <span class="sep"></span>
      <button type="button" class={['icon-btn', row.flagged && 'starred']} title="Suivre (S)" aria-label="Suivre" aria-pressed={row.flagged} onclick={() => store.mark([row], 'flagged', !row.flagged)}><Icon name={row.flagged ? 'starFill' : 'star'} /></button>
      <div class="drop">
        <button type="button" class="icon-btn" title="Étiquettes" aria-label="Étiquettes" aria-expanded={menu === 'tags'} onclick={(e) => { e.stopPropagation(); menu = menu === 'tags' ? null : 'tags' }}><Icon name="tag" /></button>
        {#if menu === 'tags'}
          <div class="menu">
            {#each TAGS as t (t.id)}
              {const on = $derived(row.tags.includes(t.id))}
              <button type="button" aria-pressed={on} onclick={() => store.mark([row], t.id, !on)}><i style:background={t.color}></i> {t.name} {#if on}<Icon name="check" size={13} />{/if}</button>
            {/each}
          </div>
        {/if}
      </div>
      <div class="drop end">
        <button type="button" class="icon-btn" title="Plus" aria-label="Plus d’actions" aria-expanded={menu === 'more'} onclick={(e) => { e.stopPropagation(); menu = menu === 'more' ? null : 'more' }}><Icon name="dots" /></button>
        {#if menu === 'more'}
          <div class="menu right">
            <button type="button" onclick={() => store.mark([row], 'seen', !row.seen)}><Icon name="envelope" /> {row.seen ? 'Marquer non lu' : 'Marquer lu'}</button>
            <button type="button" onclick={() => store.toRole([row], 'junk')}><Icon name="spam" /> Indésirable</button>
            <button type="button" onclick={() => store.run(() => api.saveMessage(ref(row), row.subject || 'message'))}><Icon name="download" /> Enregistrer (.eml)</button>
            <button type="button" onclick={() => store.run(async () => { raw = await api.source(ref(row)) })}><Icon name="list" /> Voir la source</button>
          </div>
        {/if}
      </div>
    </div>

    <article>
      <h2 class="selectable">{row.subject || '(sans objet)'}</h2>
      {#if row.tags.length}
        <div class="tags">{#each row.tags as t (t)}<span style:--c={tagOf(t).color}>{tagOf(t).name}</span>{/each}</div>
      {/if}
      <div class="from">
        <span class="avatar" style:--c={store.account(row.account)?.color}>{initials(row.from)}</span>
        <div class="people">
          <div class="selectable"><b>{who(row.from)}</b> {#if row.from.name}<span class="muted">{row.from.email}</span>{/if}</div>
          <button type="button" class="to truncate" aria-expanded={details} onclick={() => { details = !details }}>à {row.to.map(who).join(', ') || '…'} <Icon name="caretDown" size={10} /></button>
          {#if details}
            <dl class="selectable">
              <dt>À</dt><dd>{row.to.map(full_address).join(', ')}</dd>
              {#if row.cc.length}<dt>Copie</dt><dd>{row.cc.map(full_address).join(', ')}</dd>{/if}
              {#if view?.replyTo.length}<dt>Réponse</dt><dd>{view.replyTo.map(full_address).join(', ')}</dd>{/if}
              <dt>Taille</dt><dd>{size(row.size)}</dd>
            </dl>
          {/if}
        </div>
        <time>{fullDate(row.date)}</time>
      </div>

      {#if view?.dmarc === 'fail'}
        <div class="note bad"><Icon name="warning" /> <span>Expéditeur non authentifié : l’adresse affichée est peut-être usurpée. Ne donnez aucune information.</span></div>
      {/if}
      {#if view && view.blockedImages > 0 && !allowed}
        <div class="note">
          <Icon name="image" /> <span>Images distantes bloquées : elles permettent de savoir que vous avez lu ce mail.</span>
          <button type="button" class="btn sm ghost" onclick={showImages}>Afficher</button>
          <button type="button" class="btn sm ghost" onclick={() => trust((view as MessageView).from.email)}>Toujours pour cet expéditeur</button>
        </div>
      {/if}
      {#if view?.unsubscribe}
        <div class="note"><Icon name="envelope" /> <span>Liste de diffusion.</span> <button type="button" class="btn sm ghost" onclick={unsubscribe}>Se désabonner</button></div>
      {/if}

      {#if files.length}
        <ul class="files">
          {#each files as f (f.part)}
            <li>
              <button type="button" title="Enregistrer {f.name}" disabled={saving === f.part} onclick={() => save(f)}>
                <Icon name={saving === f.part ? 'arrowClockwise' : RISKY.test(f.name) ? 'warning' : 'paperclip'} />
                <span class="truncate">{f.name}</span><small>{size(f.size)}</small><Icon name="download" size={14} />
              </button>
            </li>
          {/each}
        </ul>
      {/if}

      {#if error}
        <p class="error"><Icon name="warning" /> {error}</p>
      {:else if raw}
        <button type="button" class="btn sm ghost" onclick={() => { raw = '' }}><Icon name="x" size={13} /> Fermer la source</button>
        <pre class="raw selectable">{raw}</pre>
      {:else if !view}
        <div class="loading" aria-label="Chargement…"><i></i><i></i><i></i></div>
      {:else if view.html}
        {#if dark}<button type="button" class="adapt" onclick={() => { adapt = !adapt }}><Icon name="moon" size={13} /> {adapt ? 'Couleurs d’origine' : 'Adapter au thème sombre'}</button>{/if}
        <MailFrame html={view.html} images={allowed} adapt={dark && adapt} onlink={link} />
      {:else}
        <div class="text selectable">{view.text}</div>
      {/if}
    </article>
  {/if}
</section>

<style>
  .reader { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
  .none { display: grid; place-content: center; justify-items: center; gap: 10px; height: 100%; color: var(--text-dim); }
  .keys { font-size: 12px; }
  .bar { display: flex; align-items: center; gap: 4px; flex: none; height: 64px; padding: 0 18px; border-bottom: 1px solid var(--border); }
  :global(.mail.rows) .bar { height: 48px; }
  .sep { width: 1px; height: 20px; margin: 0 6px; background: var(--border); }
  .starred { color: var(--warning); }
  .drop { position: relative; }
  .end { margin-left: auto; }
  .menu { position: absolute; top: 36px; left: 0; z-index: 20; min-width: 190px; padding: 5px; border: 1px solid var(--border-strong); border-radius: var(--radius-lg); background: var(--surface-2); box-shadow: var(--shadow); animation: pop 140ms var(--ease) backwards; }
  .menu.right { left: auto; right: 0; }
  .menu button { display: flex; align-items: center; gap: 10px; width: 100%; min-height: 32px; padding: 0 10px; border: 0; border-radius: var(--radius-sm); background: transparent; font-size: 13px; text-align: left; white-space: nowrap; cursor: pointer; }
  .menu button:hover { background: var(--accent-soft); }
  .menu i { width: 9px; height: 9px; border-radius: 3px; }
  article { flex: 1; min-height: 0; padding: 24px 28px 48px; overflow-y: auto; }
  h2 { font-size: 22px; font-weight: 700; line-height: 1.25; letter-spacing: -0.015em; overflow-wrap: anywhere; text-wrap: pretty; }
  .tags { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 10px; }
  .tags span { padding: 1px 8px; border: 1px solid var(--c); border-radius: 999px; color: var(--c); font-size: 12px; }
  .from { display: flex; align-items: flex-start; gap: 12px; margin: 18px 0; }
  .avatar { display: grid; place-items: center; flex: none; width: 38px; height: 38px; border-radius: var(--radius); background: color-mix(in srgb, var(--c, var(--accent)) 20%, var(--surface)); color: var(--text); font: 600 13px/1 var(--mono); }
  .people { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .to { max-width: 100%; padding: 0; border: 0; background: transparent; color: var(--text-muted); font-size: 12.5px; text-align: left; cursor: pointer; }
  .to:hover { color: var(--text); }
  dl { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 3px 12px; margin: 8px 0 0; font-size: 12.5px; }
  dt { color: var(--text-dim); }
  dd { margin: 0; }
  .from time { flex: none; color: var(--text-dim); font: 500 11.5px/1.8 var(--mono); }
  .note { display: flex; align-items: center; gap: 10px; margin-bottom: 10px; padding: 7px 8px 7px 14px; border: 1px solid var(--border); border-left: 3px solid var(--accent); border-radius: var(--radius); background: var(--surface); font-size: 13px; }
  .note span { flex: 1; }
  .note > :global(.icon) { color: var(--accent-text); }
  .note.bad { border-left-color: var(--danger); background: var(--danger-soft); }
  .note.bad > :global(.icon) { color: var(--danger); }
  .files { display: flex; flex-wrap: wrap; gap: 8px; margin: 0 0 14px; padding: 0; list-style: none; }
  .files button { display: flex; align-items: center; gap: 9px; max-width: 320px; min-height: 36px; padding: 0 12px; border: 1px solid var(--border-strong); border-radius: var(--radius); background: var(--surface); font-size: 13px; cursor: pointer; }
  .files button:hover { border-color: var(--accent); background: var(--accent-soft); }
  .files small { flex: none; color: var(--text-dim); font: 500 11px/1 var(--mono); }
  .adapt { display: flex; align-items: center; gap: 6px; margin: 0 0 8px auto; padding: 0; border: 0; background: transparent; color: var(--text-dim); font-size: 12px; cursor: pointer; }
  .adapt:hover { color: var(--accent-text); }
  .text { max-width: 78ch; font-size: 15px; line-height: 1.65; white-space: pre-wrap; overflow-wrap: anywhere; }
  .raw { margin: 12px 0 0; font: 12px/1.55 var(--mono); white-space: pre-wrap; overflow-wrap: anywhere; }
  .loading { display: grid; gap: 12px; }
  .loading i { height: 11px; border-radius: 4px; background: var(--surface-2); }
  .loading i:nth-child(2) { width: 82%; }
  .loading i:nth-child(3) { width: 58%; }
  @media (max-width: 1100px) { .from { flex-wrap: wrap; } .from time { width: 100%; } }
</style>
