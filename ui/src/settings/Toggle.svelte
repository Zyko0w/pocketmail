<script lang="ts">
  let { title, help = '', checked, disabled = false, onchange }: { title: string, help?: string, checked: boolean, disabled?: boolean, onchange: (on: boolean) => unknown } = $props()
</script>

<label class="row">
  <span><b>{title}</b>{#if help}<span class="help">{help}</span>{/if}</span>
  <input type="checkbox" role="switch" class="switch" {checked} {disabled} onchange={(e) => { void onchange(e.currentTarget.checked) }} />
</label>
