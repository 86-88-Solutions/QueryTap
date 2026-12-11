<script lang="ts">
  import { onMount } from 'svelte';
  import type { AskAiRequest } from '../lib/api';
  import { askAi, refreshAskAi } from '../lib/askai.svelte';
  import { openSettings } from '../lib/nav.svelte';
  import AskAiPanel from './AskAiPanel.svelte';

  let { request, label = 'Ask AI' }: { request: AskAiRequest; label?: string } = $props();

  let open = $state(false);
  onMount(refreshAskAi);
</script>

<span class="wrap">
  <button
    class="small"
    disabled={!askAi.configured}
    title={askAi.configured ? undefined : 'Set up a provider in Settings > Ask AI first.'}
    onclick={() => (open = true)}
  >
    {label}
  </button>
  {#if askAi.loaded && !askAi.configured}
    <button class="link small" onclick={() => openSettings('askai')}>Set up Ask AI</button>
  {/if}
</span>

{#if open}
  <AskAiPanel {request} onclose={() => (open = false)} />
{/if}

<style>
  .wrap {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .link {
    border: none;
    background: none;
    color: var(--phosphor);
    text-decoration: underline;
  }
</style>
