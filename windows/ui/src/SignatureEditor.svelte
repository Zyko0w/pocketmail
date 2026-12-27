<script lang="ts">
  import { untrack } from 'svelte'
  import Icon from './lib/Icon.svelte'
  import { api } from './lib/api'
  import { escapeHtml } from './lib/format'
  import type { IconName } from './lib/icons'
  import { store } from './lib/store.svelte'

  let { html = $bindable() }: { html: string } = $props()
  let editor: HTMLDivElement | undefined
  let file: HTMLInputElement | undefined = $state()

  function load (el: HTMLDivElement): void {
    editor = el
    void untrack(async () => { el.innerHTML = await api.cleanHtml(html) })
  }
  /** Vide de texte et d'image : pas de signature. */
  function read (): void { html = editor?.textContent?.trim() || editor?.querySelector('img') ? editor.innerHTML : '' }
  function format (cmd: string, value?: string): void { editor?.focus(); document.execCommand(cmd, false, value); read() }

  async function paste (e: ClipboardEvent): Promise<void> {
    const c = e.clipboardData
    if (!c) return
    e.preventDefault()
    const image = [...c.files].find((f) => f.type.startsWith('image/'))
    if (image) return logo(image)
    const rich = c.getData('text/html')
    format('insertHTML', rich ? await api.cleanHtml(rich) : escapeHtml(c.getData('text/plain')).replaceAll('\n', '<br>'))
  }

  /** Réduit l'image : une signature part avec chaque message. Deux fois la taille affichée, pour les écrans fins. */
  async function logo (f: File): Promise<void> {
    await store.run(async () => {
      const image = await createImageBitmap(f).catch(() => { throw new Error('Image illisible.') })
      const scale = Math.min(1, 480 / image.width, 200 / image.height)
      const [width, height] = [Math.max(1, Math.round(image.width * scale)), Math.max(1, Math.round(image.height * scale))]
      const canvas = Object.assign(document.createElement('canvas'), { width, height })
      const pen = canvas.getContext('2d')
      if (!pen) return
      pen.imageSmoothingQuality = 'high'
      pen.drawImage(image, 0, 0, width, height)
      let url = canvas.toDataURL('image/png')
      if (url.length > 150_000) {
        // Photo : le JPEG est bien plus léger, mais sans transparence.
        pen.globalCompositeOperation = 'destination-over'
        pen.fillStyle = '#fff'
        pen.fillRect(0, 0, width, height)
        url = canvas.toDataURL('image/jpeg', 0.85)
      }
      format('insertHTML', `<img src="${url}" alt="" width="${Math.round(width / 2)}">`)
    })
  }
  async function link (): Promise<void> {
    const s = getSelection()
    const range = s?.rangeCount ? s.getRangeAt(0) : null
    const url = (await store.ask({ title: 'Adresse du lien', ok: 'Insérer', input: 'https://' }))?.trim()
    if (!url || !/^https?:\/\/\S+$/i.test(url)) return
    editor?.focus()
    if (range) { s?.removeAllRanges(); s?.addRange(range) }
    if (!range || range.collapsed) format('insertHTML', `<a href="${escapeHtml(url)}">${escapeHtml(url)}</a>`)
    else format('createLink', url)
  }
  const TOOLS: [IconName, string, () => void][] = [
    ['textB', 'Gras', () => format('bold')], ['textI', 'Italique', () => format('italic')], ['textU', 'Souligné', () => format('underline')],
    ['link', 'Lien', () => void link()], ['image', 'Logo ou image', () => file?.click()]
  ]
  const COLORS = ['#1a1a1f', '#6b7280', '#d92d20', '#15803d', '#2563eb', '#9333ea']
  function paint (color: string): void {
    document.execCommand('styleWithCSS', false, 'true')
    format('foreColor', color)
    document.execCommand('styleWithCSS', false, 'false')
  }
</script>

<div class="box">
  <div class="tools">
    {#each TOOLS as [icon, name, run] (icon)}<button type="button" class="icon-btn" title={name} aria-label={name} onpointerdown={(e) => e.preventDefault()} onclick={run}><Icon name={icon} /></button>{/each}
    <span class="colors">{#each COLORS as color (color)}<button type="button" style:background={color} title="Couleur du texte" aria-label="Couleur {color}" onpointerdown={(e) => e.preventDefault()} onclick={() => paint(color)}></button>{/each}</span>
  </div>
  <!-- Fond blanc : c'est ainsi que vos correspondants la verront. -->
  <div class="page" contenteditable="true" role="textbox" aria-multiline="true" aria-label="Signature" tabindex="0" oninput={read} onpaste={paste} {@attach load}></div>
  <input class="sr-only" type="file" accept="image/png,image/jpeg,image/gif,image/webp" tabindex="-1" aria-hidden="true" bind:this={file} onchange={(e) => { const t = e.currentTarget; const f = t.files?.[0]; if (f) void logo(f).then(() => { t.value = '' }) }} />
</div>

<style>
  .box { border: 1px solid var(--border-strong); border-radius: var(--radius); overflow: hidden; }
  .box:focus-within { border-color: var(--accent); }
  .tools { display: flex; align-items: center; gap: 2px; padding: 4px 6px; border-bottom: 1px solid var(--border); background: var(--surface-2); }
  .colors { display: flex; gap: 6px; margin-left: 8px; }
  .colors button { width: 18px; height: 18px; padding: 0; border: 1px solid var(--border-strong); border-radius: var(--radius-sm); cursor: pointer; }
  .page { min-height: 96px; max-height: 260px; padding: 12px 14px; overflow: auto; outline: 0; background: #fff; color: #1a1a1f; font-size: 14px; line-height: 1.5; overflow-wrap: anywhere; }
  .page :global(p) { margin: 0 0 6px; }
  .page :global(a) { color: #2563eb; }
  .page :global(img) { max-width: 100%; }
</style>
