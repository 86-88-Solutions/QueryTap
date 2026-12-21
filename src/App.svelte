<script lang="ts">
  import Mark from './lib/Mark.svelte';
  import UpdateNotice from './lib/UpdateNotice.svelte';
  import type { QueryFilter, ReplayFrom } from './lib/api';
  import { nav } from './lib/nav.svelte';
  import { can, session } from './lib/api';
  import { remote, startSession } from './lib/server.svelte';
  import { onMount } from 'svelte';
  import Indexes from './views/Indexes.svelte';
  import Issues from './views/Issues.svelte';
  import Listeners from './views/Listeners.svelte';
  import QueryGroups from './views/QueryGroups.svelte';
  import QueryLog from './views/QueryLog.svelte';
  import Settings from './views/Settings.svelte';
  import Replay from './views/Replay.svelte';
  import Timeline from './views/Timeline.svelte';

  type View = { id: string; label: string };

  const views: View[] = [
    { id: 'listeners', label: 'Listeners' },
    { id: 'log', label: 'Query log' },
    { id: 'groups', label: 'Query groups' },
    { id: 'timeline', label: 'Timeline' },
    { id: 'replay', label: 'Replay' },
    { id: 'issues', label: 'Issues' },
    { id: 'indexes', label: 'Indexes' },
    { id: 'settings', label: 'Settings' },
  ];
  let current = $state('listeners');
  let logFilter = $state<QueryFilter>({});
  let replayFrom = $state<ReplayFrom>({});
  // On a server, replay needs the operator role.
  const shown = $derived(views.filter((v) => v.id !== 'replay' || can('operator')));

  onMount(() => {
    startSession().catch(() => {});
  });

  $effect(() => {
    if (nav.view) {
      current = nav.view;
      nav.view = '';
    }
  });
</script>

<div class="app">
  <nav aria-label="Main">
    <div class="brand"><Mark size={22} /><span>QueryTap</span></div>
    {#each shown as view (view.id)}
      <button
        class="nav"
        class:on={current === view.id}
        aria-current={current === view.id ? 'page' : undefined}
        onclick={() => (current = view.id)}
      >
        {view.label}
      </button>
    {/each}
    {#if session.remote && session.role === 'admin' && remote.expiringTokens.length > 0}
      <button
        class="expiring"
        onclick={() => {
          nav.settingsSection = 'tokens';
          current = 'settings';
        }}
      >
        {remote.expiringTokens.length === 1
          ? '1 API token expires'
          : `${remote.expiringTokens.length} API tokens expire`} this week
      </button>
    {/if}
    <button
      class="mode"
      class:remote={session.remote}
      title={session.remote ? `Connected as ${remote.connected?.caller.name}` : 'Local mode'}
      onclick={() => {
        nav.settingsSection = 'server';
        current = 'settings';
      }}
    >
      {#if session.remote}
        <span class="label">Server</span>
        <span class="name">{session.server}</span>
        <span class="muted">{session.role}</span>
      {:else}
        <span class="label">Local mode</span>
      {/if}
    </button>
  </nav>
  <main>
    <UpdateNotice />
    {#key `${session.remote}:${session.server}:${session.role}`}
      {#if current === 'listeners'}
        <Listeners />
      {:else if current === 'log'}
        {#key logFilter}
          <QueryLog
            initial={logFilter}
            onreplay={(from) => {
              replayFrom = from;
              current = 'replay';
            }}
          />
        {/key}
      {:else if current === 'groups'}
        <QueryGroups
          onshow={(fingerprint, listener) => {
            logFilter = { fingerprint, listener };
            current = 'log';
          }}
        />
      {:else if current === 'timeline'}
        <Timeline
          onconnection={(connection) => {
            logFilter = { connection };
            current = 'log';
          }}
        />
      {:else if current === 'replay' && can('operator')}
        {#key replayFrom}
          <Replay initial={replayFrom} />
        {/key}
      {:else if current === 'issues'}
        <Issues
          onshow={(g) => {
            logFilter = { rule: g.rule, fingerprint: g.fingerprint };
            current = 'log';
          }}
          onburst={(g) => {
            logFilter = {
              fingerprint: g.fingerprint,
              after: (g.firstQuery ?? 1) - 1,
              before: (g.lastQuery ?? 0) + 1,
            };
            current = 'log';
          }}
        />
      {:else if current === 'indexes'}
        <Indexes
          onshow={(fingerprint, listener) => {
            logFilter = { fingerprint, listener };
            current = 'log';
          }}
        />
      {:else if current === 'settings'}
        <Settings />
      {/if}
    {/key}
  </main>
</div>

<style>
  .app {
    display: grid;
    grid-template-columns: 200px 1fr;
    height: 100%;
  }

  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 14px 10px;
    background: var(--side);
    border-right: 1px solid var(--rule);
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 8px 16px;
    font: 700 15px var(--font-display);
    letter-spacing: 0.16em;
    text-transform: uppercase;
  }

  .nav {
    justify-content: flex-start;
    height: 32px;
    border-color: transparent;
    background: none;
    color: var(--muted);
    font-weight: 400;
  }

  .nav:hover {
    color: var(--text);
  }

  .nav.on {
    border-color: var(--rule);
    background: var(--row);
    color: var(--phosphor);
  }

  .mode {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    height: auto;
    margin-top: auto;
    padding: 8px;
    border-color: var(--rule);
    background: none;
    color: var(--muted);
    font-weight: 400;
    text-align: left;
  }

  .expiring {
    height: auto;
    margin-top: auto;
    padding: 8px;
    border-color: var(--amber);
    background: var(--amber-bg);
    color: var(--amber);
    font-weight: 400;
    line-height: 1.4;
    text-align: left;
    white-space: normal;
  }

  .expiring + .mode {
    margin-top: 8px;
  }

  .mode.remote {
    color: var(--phosphor);
  }

  .mode .label {
    font-size: 11px;
    letter-spacing: 0.08em;
    text-transform: uppercase;
  }

  .mode .name {
    max-width: 160px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  main {
    display: flex;
    flex-direction: column;
    min-width: 0;
    overflow: auto;
  }
</style>
