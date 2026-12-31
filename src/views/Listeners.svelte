<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import { api, can, type ListenerDef, type ListenerStatus } from '../lib/api';
  import { connectionStrings, engines, freePort } from '../lib/engines';
  import ListenerForm from './ListenerForm.svelte';

  let listeners = $state<ListenerStatus[]>([]);
  let editing = $state<ListenerDef | null>(null);
  let error = $state('');

  const refresh = async () => (listeners = await api.listeners());
  const running = $derived(listeners.filter((l) => l.state === 'running'));
  const connections = $derived(running.reduce((sum, l) => sum + l.connections, 0));
  const taken = $derived(listeners.map((l) => l.bindPort));
  const example = $derived(running[0] ?? listeners[0]);

  const timer = setInterval(refresh, 2000);
  let unlisten: (() => void) | undefined;
  onMount(async () => {
    await refresh();
    unlisten = await listen('listeners-changed', refresh);
  });
  onDestroy(() => {
    clearInterval(timer);
    unlisten?.();
  });

  async function act(fn: () => Promise<void>) {
    error = '';
    try {
      await fn();
    } catch (e) {
      error = String(e);
    }
    await refresh();
  }

  function add() {
    editing = {
      id: 0,
      name: '',
      engine: 'postgres',
      bindHost: '127.0.0.1',
      bindPort: freePort('postgres', taken),
      upstreamHost: 'localhost',
      upstreamPort: 5432,
      autoStart: true,
      capture: 'parameters',
      tlsMode: 'verify',
      tlsCaFile: '',
      tlsClientCert: '',
      tlsClientKey: '',
      clientTls: 'off',
      clientTlsSource: 'local',
      clientTlsCert: '',
      clientTlsKey: '',
    };
  }

  function host(h: string) {
    return h.includes(':') ? `[${h}]` : h;
  }
</script>

{#if editing}
  <ListenerForm
    def={editing}
    {taken}
    running={listeners.some((l) => l.id === editing?.id && l.state === 'running')}
    onclose={() => {
      editing = null;
      refresh();
    }}
  />
{:else}
  <header>
    <div>
      <h1>Listeners</h1>
      <p class="muted">
        Each listener accepts app connections on a local port and forwards them to one database
        server. Closing this window keeps them running in the tray.
      </p>
    </div>
    {#if listeners.length && can('operator')}
      {#if running.length}
        <button onclick={() => act(api.stopAll)}>Stop all</button>
      {:else}
        <button onclick={() => act(api.startAll)}>Start all</button>
      {/if}
    {/if}
    {#if can('admin')}
      <button class="primary" onclick={add}>+ Add listener</button>
    {/if}
  </header>

  <div class="body">
    {#if error}<p class="pill err" role="alert">{error}</p>{/if}
    {#if listeners.length === 0}
      <section class="panel empty">
        <h2>No listeners yet</h2>
        <p class="muted">
          Add a listener for your database, then point your app at its local port.
        </p>
        {#if can('admin')}
          <button class="primary" onclick={add}>+ Add listener</button>
        {/if}
      </section>
    {:else}
      <div class="stats">
        <div class="panel stat">
          <span class="label">Running listeners</span>
          <span class="value">{running.length} <small>of {listeners.length}</small></span>
        </div>
        <div class="panel stat">
          <span class="label">Client connections</span>
          <span class="value">{connections}</span>
        </div>
      </div>

      <div class="panel">
        <table>
          <thead>
            <tr>
              <th>Listener</th>
              <th>Engine</th>
              <th>Local</th>
              <th>Upstream</th>
              <th>Status</th>
              <th>Conns</th>
              <th><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            {#each listeners as l (l.id)}
              <tr>
                <td class="name">{l.name}</td>
                <td>{engines[l.engine]?.name ?? l.engine}</td>
                <td class="mono">{host(l.bindHost)}:{l.bindPort}</td>
                <td class="mono">{host(l.upstreamHost)}:{l.upstreamPort}</td>
                <td>
                  <span
                    class={[
                      'pill',
                      {
                        ok: l.state === 'running',
                        off: l.state === 'stopped',
                        err: l.state === 'error',
                      },
                    ]}
                  >
                    {l.state}
                  </span>
                  {#if l.error}<div class="error">{l.error}</div>{/if}
                </td>
                <td>{l.state === 'running' ? l.connections : '–'}</td>
                <td class="actions">
                  {#if !can('operator')}
                    <!-- Viewers only look. -->
                  {:else if l.state === 'running'}
                    <button class="small" onclick={() => act(() => api.stopListener(l.id))}>
                      Stop
                    </button>
                  {:else}
                    <button class="small" onclick={() => act(() => api.startListener(l.id))}>
                      Start
                    </button>
                  {/if}
                  {#if can('admin') && !engines[l.engine]}
                    <span class="muted">Update the app to edit</span>
                  {:else if can('admin')}
                    <button class="small" onclick={() => (editing = { ...l })}>Edit</button>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      {#if example && engines[example.engine]}
        <section class="panel hint">
          <h2>Point your app at a listener</h2>
          <p class="muted">
            Change only the host and port in your app's connection string. Credentials pass through
            to the database unchanged.
          </p>
          {#each connectionStrings(example.engine, example.bindHost, example.bindPort) as { client, text } (client)}
            <code>{text}</code>
          {/each}
        </section>
      {/if}
    {/if}
  </div>
{/if}

<style>
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  header > div {
    flex: 1;
  }

  p {
    margin: 4px 0 0;
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 24px;
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    padding: 40px;
    text-align: center;
  }

  .stats {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: 12px;
  }

  .stat {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 12px 16px;
  }

  .value {
    font: 600 24px var(--font-mono);
  }

  .value small {
    color: var(--muted);
    font-size: 13px;
  }

  .name {
    font-weight: 600;
  }

  .error {
    margin-top: 4px;
    color: var(--red);
    font-size: 12px;
  }

  .actions {
    white-space: nowrap;
    text-align: right;
  }

  .hint {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 16px;
  }

  .hint code {
    padding: 8px 10px;
    border: 1px solid var(--rule);
    background: var(--side);
    color: var(--phosphor);
  }
</style>
