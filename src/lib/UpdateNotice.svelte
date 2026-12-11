<script lang="ts">
  import { onMount } from 'svelte';
  import { updatesApi, type Available } from './updates-api';

  let available = $state<Available | null>(null);

  onMount(async () => {
    try {
      available = (await updatesApi.check(false))?.available ?? null;
    } catch {
      // Offline or rate limited. The launch check stays silent.
    }
  });
</script>

{#if available}
  <div class="notice" role="status">
    <span>QueryTap {available.version} is available.</span>
    <button class="link" onclick={() => available && updatesApi.open(available.url)}>
      View release
    </button>
    <button class="close" aria-label="Dismiss" onclick={() => (available = null)}>×</button>
  </div>
{/if}

<style>
  .notice {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 16px;
    border-bottom: 1px solid var(--rule);
    background: var(--row);
    color: var(--phosphor);
  }

  .link {
    border: none;
    background: none;
    color: inherit;
    text-decoration: underline;
    cursor: pointer;
  }

  .close {
    margin-left: auto;
    border-color: transparent;
    background: none;
    color: var(--muted);
  }
</style>
