<script lang="ts">
  import AppLock from './settings/AppLock.svelte';
  import AskAi from './settings/AskAi.svelte';
  import AuditLog from './settings/AuditLog.svelte';
  import AutoExplain from './settings/AutoExplain.svelte';
  import Capture from './settings/Capture.svelte';
  import Mcp from './settings/Mcp.svelte';
  import Rules from './settings/Rules.svelte';
  import Server from './settings/Server.svelte';
  import TlsCa from './settings/TlsCa.svelte';
  import Storage from './settings/Storage.svelte';
  import Tokens from './settings/Tokens.svelte';
  import Updates from './settings/Updates.svelte';
  import { nav } from '../lib/nav.svelte';
  import { can, session, type Role } from '../lib/api';

  // `role`: what a server account needs to change the section. The app's own settings
  // (server, Ask AI, updates) need none.
  // `hidden`: only accounts with `role` can see the section at all.
  const all: {
    id: string;
    label: string;
    role?: Role;
    local?: boolean;
    adminOnServer?: boolean;
    hidden?: boolean;
  }[] = [
    { id: 'server', label: 'Server' },
    { id: 'storage', label: 'Storage and retention', role: 'admin' },
    { id: 'capture', label: 'Capture and masking', role: 'admin' },
    { id: 'rules', label: 'Detection rules', role: 'operator' },
    { id: 'autoexplain', label: 'Auto-EXPLAIN', role: 'admin' },
    // The server's API tokens. Only admins on a server may see them.
    { id: 'tokens', label: 'API tokens', adminOnServer: true },
    { id: 'askai', label: 'Ask AI' },
    { id: 'audit', label: 'Audit log', role: 'admin', hidden: true },
    // The local CA and the OS trust store belong to this computer.
    { id: 'tls', label: 'TLS and local CA', local: true },
    // Local MCP serves this computer's captures. A server has its own at /v1/mcp.
    { id: 'mcp', label: 'MCP', local: true },
    // The lock guards this app, whichever store it shows.
    { id: 'lock', label: 'App lock' },
    { id: 'updates', label: 'Updates' },
  ];
  const sections = $derived(
    all.filter(
      (s) =>
        !(s.local && session.remote) &&
        !(s.adminOnServer && !(session.remote && session.role === 'admin')) &&
        !(s.hidden && s.role && !can(s.role)),
    ),
  );
  const locked = $derived.by(() => {
    const role = all.find((s) => s.id === current)?.role;
    return role ? !can(role) : false;
  });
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
        class={{ on: current === section.id }}
        aria-current={current === section.id ? 'page' : undefined}
        onclick={() => (current = section.id)}
      >
        {section.label}
      </button>
    {/each}
  </nav>
  <div class="content">
    {#if locked}
      <p class="pill" role="note">
        Your {session.role} role on {session.server} can view these settings, not change them.
      </p>
    {/if}
    <fieldset disabled={locked}>
      {#if current === 'server'}
        <Server />
      {:else if current === 'storage'}
        <Storage />
      {:else if current === 'capture'}
        <Capture />
      {:else if current === 'rules'}
        <Rules />
      {:else if current === 'autoexplain'}
        <AutoExplain />
      {:else if current === 'tokens' && sections.some((s) => s.id === 'tokens')}
        <Tokens />
      {:else if current === 'askai'}
        <AskAi />
      {:else if current === 'audit'}
        <AuditLog />
      {:else if current === 'tls'}
        <TlsCa />
      {:else if current === 'mcp'}
        <Mcp />
      {:else if current === 'lock'}
        <AppLock />
      {:else if current === 'updates'}
        <Updates />
      {/if}
    </fieldset>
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

  fieldset {
    min-width: 0;
    margin: 0;
    padding: 0;
    border: 0;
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
