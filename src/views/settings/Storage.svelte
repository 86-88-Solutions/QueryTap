<script lang="ts">
  import { onMount } from 'svelte';
  import { api, session, type Retention, type Storage } from '../../lib/api';
  import { storeApi } from '../../lib/store-api';
  import { formatBytes, formatCount } from '../../lib/format';
  import DeleteCaptures from './DeleteCaptures.svelte';

  const GB = 1024 ** 3;
  const ages = [
    { label: '1 day', value: 1 },
    { label: '7 days', value: 7 },
    { label: '30 days', value: 30 },
    { label: 'Until deleted', value: null },
  ];
  const statsAges = [
    { label: '30 days', value: 30 },
    { label: '90 days', value: 90 },
    { label: '1 year', value: 365 },
    { label: 'Until deleted', value: null },
  ];
  const auditAges = [
    { label: '90 days', value: 90 },
    { label: '1 year', value: 365 },
    { label: '2 years', value: 730 },
    { label: 'Until deleted', value: null },
  ];
  const caps = [
    { label: '1 GB', value: GB },
    { label: '10 GB', value: 10 * GB },
    { label: '25 GB', value: 25 * GB },
    { label: 'No cap', value: null },
  ];

  const compactTimes = [
    null,
    ...Array.from({ length: 24 }, (_, h) => `${String(h).padStart(2, '0')}:00`),
  ];

  let storage = $state<Storage>();
  let compacting = $state(false);
  let wiping = $state(false);
  let wipeWord = $state('');
  let confirming = $state(false);
  let status = $state('');
  let rekeying = $state(false);
  let changing = $state(false);
  let keyStatus = $state('');

  const refresh = async () => (storage = await api.storage());
  onMount(refresh);

  async function update(change: Partial<Retention>) {
    if (!storage) return;
    const { queries } = await api.setRetention({ ...storage.retention, ...change });
    status = queries ? `Removed ${formatCount(queries)} old queries.` : '';
    await refresh();
  }

  async function cleanUp() {
    const { queries } = await api.pruneCaptures();
    status = `Removed ${formatCount(queries)} queries.`;
    await refresh();
  }

  async function clearAll() {
    await api.clearCaptures();
    confirming = false;
    status = 'Deleted all captures.';
    await refresh();
  }

  async function compactNow() {
    compacting = true;
    try {
      await api.compactStore();
      status = 'Compacted the store.';
      await refresh();
    } catch (e) {
      status = `Could not compact the store: ${e}`;
    } finally {
      compacting = false;
    }
  }

  async function changeKey() {
    keyStatus = '';
    changing = true;
    try {
      await storeApi.changeKey();
      keyStatus = 'Re-encrypted the store with a new key.';
    } catch (e) {
      keyStatus = `Could not change the key: ${e}`;
    } finally {
      changing = false;
      rekeying = false;
    }
  }

  const used = $derived(
    storage?.retention.maxBytes
      ? Math.min(100, (storage.usage.bytes / storage.retention.maxBytes) * 100)
      : 0,
  );
</script>

{#if storage}
  <section class="panel">
    <h2>Storage</h2>
    <div class="field">
      <span class="label">Capture folder</span>
      <code>{storage.path}</code>
    </div>
    <div class="meter" aria-hidden="true"><div style:width="{used}%"></div></div>
    <p>
      {formatBytes(storage.usage.bytes)} used{storage.retention.maxBytes
        ? ` of ${formatBytes(storage.retention.maxBytes)}`
        : ''}, {formatCount(storage.usage.queries)} queries
    </p>
  </section>

  <section class="panel">
    <h2>Encryption</h2>
    <div class="field">
      <span class="label">Encrypted</span>
      <span>{storage.encrypted ? 'Yes, AES-256' : 'No'}</span>
    </div>
    {#if session.remote}
      <p class="muted">
        The server keeps its own key. Its admin changes it with <code>querytapd store rekey</code>.
      </p>
    {:else}
      <p class="muted">The key lives in the OS keychain. Captures stay unreadable without it.</p>
      <div class="actions">
        {#if rekeying}
          <button onclick={changeKey} disabled={changing}>
            {changing ? 'Re-encrypting…' : 'Re-encrypt with a new key'}
          </button>
          <button onclick={() => (rekeying = false)} disabled={changing}>Cancel</button>
        {:else}
          <button onclick={() => (rekeying = true)}>Change key…</button>
        {/if}
      </div>
      {#if keyStatus}<p role="status" class="muted">{keyStatus}</p>{/if}
    {/if}
  </section>

  <section class="panel">
    <h2>Retention</h2>
    <div class="grid">
      <label class="field">
        <span class="label">Keep queries for</span>
        <select
          value={storage.retention.maxAgeDays}
          onchange={(e) => update({ maxAgeDays: ages[e.currentTarget.selectedIndex].value })}
        >
          {#each ages as age (age.label)}
            <option value={age.value}>{age.label}</option>
          {/each}
        </select>
      </label>
      <label class="field">
        <span class="label">Keep hourly stats for</span>
        <select
          value={storage.retention.statsDays}
          onchange={(e) => update({ statsDays: statsAges[e.currentTarget.selectedIndex].value })}
        >
          {#each statsAges as age (age.label)}
            <option value={age.value}>{age.label}</option>
          {/each}
        </select>
      </label>
      <label class="field">
        <span class="label">Keep audit log for</span>
        <select
          value={storage.retention.auditDays}
          onchange={(e) => update({ auditDays: auditAges[e.currentTarget.selectedIndex].value })}
        >
          {#each auditAges as age (age.label)}
            <option value={age.value}>{age.label}</option>
          {/each}
        </select>
      </label>
      <label class="field">
        <span class="label">Size cap</span>
        <select
          value={storage.retention.maxBytes}
          onchange={(e) => update({ maxBytes: caps[e.currentTarget.selectedIndex].value })}
        >
          {#each caps as cap (cap.label)}
            <option value={cap.value}>{cap.label}</option>
          {/each}
        </select>
      </label>
    </div>
    <p class="muted">
      At the cap, QueryTap removes the oldest queries first. Query groups keep hourly totals per
      query shape after the queries are removed.
    </p>
    <div class="actions">
      <button onclick={cleanUp}>Clean up now</button>
      {#if confirming}
        <button class="danger" onclick={clearAll}>Delete all captures</button>
        <button onclick={() => (confirming = false)}>Cancel</button>
      {:else}
        <button class="danger" onclick={() => (confirming = true)}>Delete all captures…</button>
      {/if}
    </div>
    {#if status}<p role="status" class="muted">{status}</p>{/if}
  </section>

  <section class="panel">
    <h2>Compaction</h2>
    <p class="muted">
      Deleted captures are overwritten in place. Once a day QueryTap also returns their space to
      the disk, at the time you pick on this computer's clock. Capture goes on while it runs.
    </p>
    <div class="actions">
      <label class="field">
        <span class="label">Compact daily at</span>
        <select
          value={storage.retention.compactAt ?? null}
          onchange={(e) => update({ compactAt: compactTimes[e.currentTarget.selectedIndex] })}
        >
          {#each compactTimes as time (time)}
            <option value={time}>{time ?? 'Off'}</option>
          {/each}
        </select>
      </label>
      <button disabled={compacting} onclick={compactNow}>
        {compacting ? 'Compacting…' : 'Compact now'}
      </button>
    </div>
  </section>

  <DeleteCaptures ondeleted={refresh} />

  {#if !session.remote}
    <section class="panel">
      <h2>Wipe all data</h2>
      <p class="muted">
        Overwrites the capture store and replaces its key in the OS keychain, then restarts QueryTap
        with nothing in it. Captures, listeners and settings all go. Data left on disk blocks stays
        unreadable without the old key.
      </p>
      {#if wiping}
        <label class="field">
          <span class="label">Type wipe to confirm</span>
          <input bind:value={wipeWord} autocomplete="off" />
        </label>
        <div class="actions">
          <button
            class="danger"
            disabled={wipeWord.trim().toLowerCase() !== 'wipe'}
            onclick={() => api.wipeAllData()}
          >
            Wipe and restart
          </button>
          <button
            onclick={() => {
              wiping = false;
              wipeWord = '';
            }}
          >
            Cancel
          </button>
        </div>
      {:else}
        <div class="actions">
          <button class="danger" onclick={() => (wiping = true)}>Wipe all data…</button>
        </div>
      {/if}
    </section>
  {/if}
{/if}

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

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 16px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .meter {
    height: 8px;
    border: 1px solid var(--rule);
    background: var(--side);
  }

  .meter div {
    height: 100%;
    background: var(--phosphor);
  }

  .actions {
    display: flex;
    gap: 8px;
  }
</style>
