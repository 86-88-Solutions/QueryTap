<script lang="ts">
  import type { Rules } from '../../lib/api';

  let { rules, save }: { rules: Rules; save: () => void } = $props();

  type Entry = {
    toggle: keyof Rules;
    title: string;
    text: string;
    limits: { key: keyof Rules; label: string }[];
  };
  const entries: Entry[] = [
    {
      toggle: 'idleInTransaction',
      title: 'Idle in transaction',
      text: 'Flags a statement that arrives after the connection sat idle inside a transaction. The transaction held its locks the whole time.',
      limits: [{ key: 'idleInTransactionMs', label: 'Idle longer than (ms)' }],
    },
    {
      toggle: 'chattyTransaction',
      title: 'Chatty transaction',
      text: 'Flags a transaction that runs many statements. Each one is a round trip while locks stay held.',
      limits: [{ key: 'chattyTransactionStatements', label: 'Statements' }],
    },
    {
      toggle: 'connectionChurn',
      title: 'Connection churn',
      text: 'Flags a client that keeps opening connections and closing them after a few queries. A connection pool avoids the setup cost.',
      limits: [
        { key: 'connectionChurnCount', label: 'Connections' },
        { key: 'connectionChurnWindowMs', label: 'Within (ms)' },
        { key: 'connectionChurnQueries', label: 'Queries or fewer' },
      ],
    },
    {
      toggle: 'tooManyConnections',
      title: 'Too many connections',
      text: 'Flags a client address that holds many connections open at once.',
      limits: [{ key: 'maxConnectionsPerClient', label: 'Open per client' }],
    },
    {
      toggle: 'errorSpike',
      title: 'Error spike',
      text: 'Flags a query that fails again and again, or a listener where many statements fail in a short time.',
      limits: [
        { key: 'errorSpikeCount', label: 'Errors' },
        { key: 'errorSpikeWindowMs', label: 'Within (ms)' },
      ],
    },
    {
      toggle: 'lockConflict',
      title: 'Deadlock or lock conflict',
      text: 'Flags deadlocks, lock timeouts and serialization failures, from the error code the server returns.',
      limits: [],
    },
  ];
</script>

{#each entries as e (e.toggle)}
  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules[e.toggle] as boolean} onchange={save} />
      <h2>{e.title}</h2>
    </label>
    <p class="muted">{e.text}</p>
    {#if e.limits.length}
      <div class="row">
        {#each e.limits as l (l.key)}
          <label class="field">
            <span class="label">{l.label}</span>
            <input
              type="number"
              min="1"
              bind:value={rules[l.key] as number}
              onchange={save}
              disabled={!rules[e.toggle]}
            />
          </label>
        {/each}
      </div>
    {/if}
  </section>
{/each}

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 10px;
    max-width: 720px;
    margin-bottom: 16px;
    padding: 16px;
  }

  p {
    margin: 0;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .row {
    display: flex;
    gap: 16px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 160px;
  }
</style>
