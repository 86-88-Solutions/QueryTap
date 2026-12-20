<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type DeleteScope } from '../lib/api';
  import { formatCount } from '../lib/format';

  let {
    scope,
    what,
    onclose,
    ondeleted,
  }: {
    scope: DeleteScope;
    /** Such as "the queries in this view". */
    what: string;
    onclose: () => void;
    ondeleted: (queries: number) => void;
  } = $props();

  let count = $state<number>();
  let busy = $state(false);
  let failure = $state('');

  onMount(async () => {
    try {
      count = await api.countDeletable(scope);
    } catch (e) {
      failure = String(e);
    }
  });

  async function remove() {
    busy = true;
    failure = '';
    try {
      const { queries } = await api.deleteCaptures(scope);
      ondeleted(queries);
    } catch (e) {
      failure = String(e);
      busy = false;
    }
  }
</script>

<div class="backdrop">
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="delete-title">
    <h2 id="delete-title">Delete queries</h2>
    {#if count === undefined && !failure}
      <p class="muted">Counting {what}…</p>
    {:else if count !== undefined}
      <p>
        {count === 1 ? '1 query matches' : `${formatCount(count)} queries match`}: {what}. Their
        issues, plans and hourly stats go too. This can't be undone.
      </p>
    {/if}
    {#if failure}<p role="alert">{failure}</p>{/if}
    <div class="actions">
      <button onclick={onclose} disabled={busy}>Cancel</button>
      <button class="danger" onclick={remove} disabled={busy || !count}>
        {busy ? 'Deleting…' : count ? `Delete ${formatCount(count)}` : 'Delete'}
      </button>
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 10;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 55%);
  }

  .dialog {
    display: flex;
    flex-direction: column;
    gap: 14px;
    width: 420px;
    padding: 20px;
    border: 1px solid var(--rule);
    background: var(--side);
  }

  h2,
  p {
    margin: 0;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
