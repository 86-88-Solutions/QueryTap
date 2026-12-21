<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type DeleteScope, type ListenerStatus } from '../../lib/api';
  import { formatCount } from '../../lib/format';

  let { ondeleted }: { ondeleted: () => void } = $props();

  let listeners = $state<ListenerStatus[]>([]);
  let from = $state('');
  let to = $state('');
  let listener = $state<number | ''>('');
  /** The count for the scope shown, before the second click deletes. */
  let pending = $state<{ scope: DeleteScope; count: number } | null>(null);
  let busy = $state(false);
  let status = $state('');
  let error = $state('');

  onMount(async () => {
    listeners = (await api.listeners().catch(() => null)) ?? [];
  });

  const ms = (local: string) => (local ? new Date(local).getTime() : undefined);

  const scope = $derived<DeleteScope>({
    kind: 'filter',
    filter: {
      sinceMs: ms(from),
      untilMs: ms(to),
      listener: listener === '' ? undefined : listener,
    },
  });
  const empty = $derived(!from && !to && listener === '');

  // A changed range needs a new count.
  $effect(() => {
    void scope;
    pending = null;
  });

  async function check() {
    error = status = '';
    busy = true;
    try {
      const s = scope;
      pending = { scope: s, count: await api.countDeletable(s) };
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  async function remove() {
    if (!pending) return;
    busy = true;
    try {
      const { queries } = await api.deleteCaptures(pending.scope);
      status = `Deleted ${formatCount(queries)} queries and their stats.`;
      pending = null;
      ondeleted();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<section class="panel">
  <h2>Delete captures</h2>
  <p class="muted">
    Delete a time range, one listener's captures, or both. Hourly stats, plans and connections for
    the range go too. To delete single queries or a search, use the Query log.
  </p>
  <div class="grid">
    <label class="field">
      <span class="label">From</span>
      <input type="datetime-local" bind:value={from} />
    </label>
    <label class="field">
      <span class="label">To</span>
      <input type="datetime-local" bind:value={to} />
    </label>
    <label class="field">
      <span class="label">Listener</span>
      <select bind:value={listener}>
        <option value="">All listeners</option>
        {#each listeners as l (l.id)}
          <option value={l.id}>{l.name}</option>
        {/each}
      </select>
    </label>
  </div>
  <div class="actions">
    {#if pending}
      {#if pending.count > 0}
        <button class="danger" disabled={busy} onclick={remove}>
          Delete {formatCount(pending.count)} queries
        </button>
      {:else}
        <span class="muted">No queries match.</span>
      {/if}
      <button disabled={busy} onclick={() => (pending = null)}>Cancel</button>
    {:else}
      <button disabled={busy || empty} onclick={check}>Delete…</button>
    {/if}
  </div>
  {#if status}<p role="status" class="muted">{status}</p>{/if}
  {#if error}<p role="alert">{error}</p>{/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 720px;
    margin-bottom: 16px;
    padding: 16px;
  }

  p {
    margin: 0;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }
</style>
