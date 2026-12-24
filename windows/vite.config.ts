import { svelte } from '@sveltejs/vite-plugin-svelte'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  root: 'ui',
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 1430, strictPort: true },
  // WebView2 suit Edge : inutile de transpiler pour d'anciens navigateurs.
  build: { target: 'chrome120', outDir: 'dist', emptyOutDir: true, assetsInlineLimit: 0 },
  test: { include: ['src/**/*.test.ts'] }
})
