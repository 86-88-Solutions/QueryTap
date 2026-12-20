<script lang="ts">
  import { api, exportExtension, type ExportFormat, type QueryFilter } from '../lib/api';
  import ExportPassword, { passwordReady } from '../lib/ExportPassword.svelte';

  let {
    filter,
    selectedId,
    onclose,
  }: { filter: QueryFilter; selectedId?: number; onclose: () => void } = $props();

  // svelte-ignore state_referenced_locally
  let scope = $state<'view' | 'selected'>(selectedId === undefined ? 'view' : 'selected');
  let format = $state<ExportFormat>('json');
  let base = $state('querytap-log');
  let busy = $state(false);
  let saved = $state('');
  let failure = $state('');
  let password = $state<string | null>(null);

  const fileName = $derived(`${base}.${exportExtension[format]}`);

  async function save() {
    busy = true;
    failure = '';
    try {
      const ids = scope === 'selected' && selectedId !== undefined ? [selectedId] : [];
      saved = await api.exportLog(filter, ids, format, fileName, password);
    } catch (e) {
      failure = String(e);
    }
    busy = false;
  }
</script>

<div class="backdrop">
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="export-title">
    <h2 id="export-title">Export queries</h2>
    <fieldset>
      <legend class="label">What to export</legend>
      <label>
        <input type="radio" bind:group={scope} value="view" /> The current view, with its filters
      </label>
      {#if selectedId !== undefined}
        <label><input type="radio" bind:group={scope} value="selected" /> The selected query</label>
      {/if}
    </fieldset>
    <label>
      <span class="label">Format</span>
      <select bind:value={format}>
        <option value="json">JSON</option>
        <option value="csv">CSV</option>
        <option value="markdown">Markdown</option>
      </select>
    </label>
    <label>
      <span class="label">File name</span>
      <input bind:value={base} aria-label="File name" />
      <span class="muted">
        .{exportExtension[format]}{password === null ? '' : '.zip'}, saved in your Downloads folder
      </span>
    </label>
    <ExportPassword bind:password />
    <p class="muted">
      Values masked at capture time stay masked. Exports hold the statement, parameters, row count,
      error and issues, not result rows.
    </p>
    {#if saved}<p role="status">Saved to {saved}</p>{/if}
    {#if failure}<p role="alert">{failure}</p>{/if}
    <div class="actions">
      <button onclick={onclose}>{saved ? 'Close' : 'Cancel'}</button>
      <button
        class="primary"
        disabled={busy || !base.trim() || !passwordReady(password)}
        onclick={save}
      >
        Export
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

  fieldset {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0;
    padding: 0;
    border: 0;
  }

  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  fieldset label {
    flex-direction: row;
    align-items: center;
    gap: 8px;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
