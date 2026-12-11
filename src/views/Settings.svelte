<script lang="ts">
  import AskAi from './settings/AskAi.svelte';
  import AutoExplain from './settings/AutoExplain.svelte';
  import Capture from './settings/Capture.svelte';
  import Rules from './settings/Rules.svelte';
  import TlsCa from './settings/TlsCa.svelte';
  import Storage from './settings/Storage.svelte';
  import Updates from './settings/Updates.svelte';
  import { nav } from '../lib/nav.svelte';

  const sections = [
    { id: 'storage', label: 'Storage and retention' },
    { id: 'capture', label: 'Capture and masking' },
    { id: 'rules', label: 'Detection rules' },
    { id: 'autoexplain', label: 'Auto-EXPLAIN' },
    { id: 'askai', label: 'Ask AI' },
    { id: 'tls', label: 'TLS and local CA' },
    { id: 'updates', label: 'Updates' },
  ];
  let current = $state(nav.settingsSection || 'storage');
  nav.settingsSection = '';
</script>

<header>
  <h1>Settings</h1>
  <span class="muted">Changes save as you go</span>
</header>
<div class="body">
  <nav aria-label="Settings sections">
    {#each sections as section (section.id)}
      <button
        class:on={current === section.id}
        aria-current={current === section.id ? 'page' : undefined}
        onclick={() => (current = section.id)}
      >
        {section.label}
      </button>
    {/each}
  </nav>
  <div class="content">
    {#if current === 'storage'}
      <Storage />
    {:else if current === 'capture'}
      <Capture />
    {:else if current === 'rules'}
      <Rules />
    {:else if current === 'autoexplain'}
      <AutoExplain />
    {:else if current === 'askai'}
      <AskAi />
    {:else if current === 'tls'}
      <TlsCa />
    {:else if current === 'updates'}
      <Updates />
    {/if}
  </div>
</div>

<style>
  header {
    display: flex;
    align-items: baseline;
    gap: 12px;
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  .body {
    display: grid;
    grid-template-columns: 220px 1fr;
    flex: 1;
    min-height: 0;
  }

  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 16px 12px;
    border-right: 1px solid var(--rule);
  }

  nav button {
    justify-content: flex-start;
    border-color: transparent;
    background: none;
    color: var(--muted);
    font-weight: 400;
  }

  nav button.on {
    border-color: var(--rule);
    background: var(--row);
    color: var(--phosphor);
  }

  .content {
    overflow: auto;
    padding: 24px;
  }
</style>
