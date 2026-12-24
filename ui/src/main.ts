import '@fontsource-variable/inter/wght.css'
import '@fontsource-variable/jetbrains-mono/wght.css'
import '@fontsource/archivo-black/latin-400.css'
import './app.css'
import { mount } from 'svelte'
import App from './App.svelte'

// La démonstration n'existe que pour le développement : absente de l'application compilée.
if (import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)) {
  const { installDemo } = await import('./lib/demo')
  installDemo()
}

const target = document.getElementById('app')
if (target) mount(App, { target })
