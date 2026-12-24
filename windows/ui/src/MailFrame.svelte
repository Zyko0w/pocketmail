<script lang="ts">
  // Isolement du contenu : HTML déjà assaini par Rust, iframe sans aucun script, CSP qui
  // interdit le réseau sauf les images explicitement autorisées.
  let { html, images, adapt, onlink }: { html: string, images: boolean, adapt: boolean, onlink: (url: string, text: string) => void } = $props()
  let height = $state(120)
  let hovered = $state('')

  const doc = $derived(`<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:${images ? ' https:' : ''}">
<style>
html{background:#fff;color:#1a1a1f;font:15px/1.55 'Segoe UI',system-ui,sans-serif;overflow-x:auto;overflow-y:hidden;color-scheme:light}
body{margin:0;padding:20px 22px;overflow-wrap:anywhere}
img{max-width:100%;height:auto}table{max-width:100%}pre{white-space:pre-wrap}a{color:#1a48b8}
blockquote{margin:12px 0;padding-left:14px;border-left:3px solid #cfcfd8}
${adapt ? 'html{filter:invert(.93) hue-rotate(180deg)}img{filter:invert(1) hue-rotate(180deg)}' : ''}
</style></head><body>${html}</body></html>`)

  function loaded (e: Event): void {
    const d = (e.currentTarget as HTMLIFrameElement).contentDocument
    if (!d) return
    const measure = (): void => { height = Math.max(60, Math.ceil(d.body.getBoundingClientRect().height)) }
    measure()
    new ResizeObserver(measure).observe(d.body)
    const link = (ev: Event): HTMLAnchorElement | null => (ev.target as Element | null)?.closest?.('a[href]') ?? null
    const open = (ev: Event): void => {
      ev.preventDefault()
      const a = link(ev)
      if (a) onlink(a.getAttribute('href') ?? '', a.textContent?.trim() ?? '')
    }
    d.addEventListener('click', open)
    d.addEventListener('auxclick', open)
    d.addEventListener('mouseover', (ev) => { hovered = link(ev)?.getAttribute('href') ?? '' })
    d.addEventListener('keydown', (ev) => {
      // Les raccourcis restent actifs quand le focus est dans le mail.
      if (ev.ctrlKey && ['c', 'a'].includes(ev.key.toLowerCase())) return
      ev.preventDefault()
      window.dispatchEvent(new KeyboardEvent('keydown', { key: ev.key, ctrlKey: ev.ctrlKey, altKey: ev.altKey, shiftKey: ev.shiftKey }))
    })
  }
</script>

<iframe class={adapt ? 'dark' : ''} title="Contenu du message" sandbox="allow-same-origin" referrerpolicy="no-referrer" srcdoc={doc} style:height="{height}px" onload={loaded}></iframe>
{#if hovered}<div class="url mono truncate">{hovered}</div>{/if}

<style>
  iframe { display: block; width: 100%; border: 1px solid var(--border); border-radius: var(--radius-lg); background: #fff; }
  iframe.dark { background: #121212; }
  .url { position: fixed; right: 16px; bottom: 12px; z-index: 30; max-width: 60%; padding: 5px 10px; border: 1px solid var(--border-strong); border-radius: var(--radius); background: var(--surface-2); }
</style>
