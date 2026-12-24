<script lang="ts">
  let { size = 30 }: { size?: number } = $props()
</script>

<!-- Même dessin que app-icon.svg. -->
<svg class="logo" width={size} height={size} viewBox="0 0 1024 1024" aria-hidden="true">
  <rect width="1024" height="1024" rx="232" fill="#2f6af5" />
  <path d="M300 268H724Q772 268 772 316V548Q772 626 708 674L560 786Q512 822 464 786L316 674Q252 626 252 548V316Q252 268 300 268Z" fill="#fff" />
  <path d="M308 640L486 776Q512 794 538 776L716 640" fill="none" stroke="#2f6af5" stroke-width="18" stroke-linecap="round" stroke-dasharray="34 30" opacity="0.55" />
  <path d="M340 392L476 510Q512 540 548 510L684 392" fill="none" stroke="#2f6af5" stroke-width="68" stroke-linecap="round" stroke-linejoin="round" />
</svg>
