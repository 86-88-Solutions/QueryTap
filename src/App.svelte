<script lang="ts">
  import Mark from './lib/Mark.svelte';
  import UpdateNotice from './lib/UpdateNotice.svelte';
  import type { QueryFilter } from './lib/api';
  import { nav } from './lib/nav.svelte';
  import Issues from './views/Issues.svelte';
  import Listeners from './views/Listeners.svelte';
  import QueryGroups from './views/QueryGroups.svelte';
  import QueryLog from './views/QueryLog.svelte';
  import Settings from './views/Settings.svelte';

  type View = { id: string; label: string };

  const views: View[] = [
    { id: 'listeners', label: 'Listeners' },
    { id: 'log', label: 'Query log' },
    { id: 'groups', label: 'Query groups' },
    { id: 'issues', label: 'Issues' },
    { id: 'settings', label: 'Settings' },
  ];
  let current = $state('listeners');
  let logFilter = $state<QueryFilter>({});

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
    {#each views as view (view.id)}
      <button
        class="nav"
        class:on={current === view.id}
        aria-current={current === view.id ? 'page' : undefined}
        onclick={() => (current = view.id)}
      >
        {view.label}
      </button>
    {/each}
  </nav>
  <main>
    <UpdateNotice />
    {#if current === 'listeners'}
      <Listeners />
    {:else if current === 'log'}
      {#key logFilter}
        <QueryLog initial={logFilter} />
      {/key}
    {:else if current === 'groups'}
      <QueryGroups
        onshow={(fingerprint, listener) => {
          logFilter = { fingerprint, listener };
          current = 'log';
        }}
      />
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
    {:else if current === 'settings'}
      <Settings />
    {/if}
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

  main {
    display: flex;
    flex-direction: column;
    min-width: 0;
    overflow: auto;
  }
</style>
