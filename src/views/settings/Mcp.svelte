<script lang="ts">
  import { onMount } from 'svelte';
  import { mcpApi, type McpStatus } from '../../lib/mcp-api';

  let status = $state<McpStatus>();
  let port = $state(7421);
  let token = $state('');
  let error = $state('');

  onMount(async () => {
    status = await mcpApi.status();
    port = status.port;
  });

  async function save(enabled: boolean) {
    error = '';
    try {
      status = await mcpApi.save(enabled, port);
    } catch (e) {
      error = String(e);
    }
  }

  async function newToken() {
    error = '';
    try {
      token = await mcpApi.newToken();
      status = await mcpApi.status();
    } catch (e) {
      error = String(e);
    }
  }
</script>

{#if status}
  <section class="panel">
    <h2>MCP for AI assistants</h2>
    <p class="muted">
      AI assistants on this computer can read your issues, queries, query stats and plans over MCP.
      Values stay masked, and no tool changes anything. The server listens on 127.0.0.1 only and
      needs a token.
    </p>
    <label class="row">
      <input
        type="checkbox"
        checked={status.enabled}
        onchange={(e) => save(e.currentTarget.checked)}
      />
      Serve MCP on this computer
    </label>
    <label class="row">
      Port
      <input type="number" min="1024" max="65535" bind:value={port} />
      <button onclick={() => status && save(status.enabled)} disabled={port === status.port}>
        Save port
      </button>
    </label>
    <div class="row">
      <button onclick={newToken}>{status.hasToken ? 'Replace token' : 'Create token'}</button>
      {#if status.hasToken && !token}
        <span class="muted">A token exists. Replacing it stops the old one.</span>
      {/if}
    </div>
    {#if token}
      <div class="token" role="status">
        <p>Copy this token now. QueryTap shows it only once.</p>
        <code>{token}</code>
        <p class="muted">
          Add an HTTP MCP server in your assistant with the URL <code>{status.url}</code> and the
          header <code>Authorization: Bearer {token}</code>.
        </p>
      </div>
    {/if}
    {#if error || status.error}
      <p role="alert">{error || status.error}</p>
    {:else if status.running}
      <p role="status" class="muted">Serving MCP at {status.url}</p>
    {:else if status.enabled && !status.hasToken}
      <p role="status" class="muted">Create a token to start the server.</p>
    {/if}
  </section>
{/if}

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 720px;
    padding: 16px;
  }

  p,
  h2 {
    margin: 0;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  input[type='number'] {
    width: 100px;
  }

  .token {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  code {
    word-break: break-all;
    user-select: all;
  }
</style>
