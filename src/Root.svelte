<script lang="ts">
  import App from './App.svelte';
  import LockGate from './LockGate.svelte';
  import StoreGate from './StoreGate.svelte';
</script>

<StoreGate>
  <LockGate>
    <App />
  </LockGate>
</StoreGate>
