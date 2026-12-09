<script lang="ts">
  let { size = 24 }: { size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 64 64" aria-hidden="true">
  <circle cx="30" cy="30" r="19" fill="none" stroke="#d6efd6" stroke-width="6" />
  <path d="M44 44L54 54" stroke="#d6efd6" stroke-width="7" stroke-linecap="round" />
  <path
    d="M18 31H24L28 22L33 39L37 28L40 31H43"
    fill="none"
    stroke="#8be28b"
    stroke-width="4"
    stroke-linecap="round"
    stroke-linejoin="round"
  />
</svg>
