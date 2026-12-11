<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type MaskConfig, type MaskMode } from '../../lib/api';

  const modes: { value: MaskMode; label: string; hint: string }[] = [
    {
      value: 'rules',
      label: 'Mask by rule',
      hint: 'Hide values that match a column or pattern below.',
    },
    {
      value: 'all',
      label: 'Mask everything',
      hint: 'Hide every literal, parameter and response value.',
    },
    { value: 'off', label: 'Off', hint: 'Keep values as they are.' },
  ];

  let config = $state<MaskConfig>();
  let columns = $state('');
  let patterns = $state('');
  let error = $state('');
  let saved = $state(false);

  const lines = (text: string) =>
    text
      .split('\n')
      .map((line) => line.trim())
      .filter(Boolean);

  onMount(async () => {
    config = await api.masking();
    columns = config.columns.join('\n');
    patterns = config.patterns.join('\n');
  });

  async function save() {
    if (!config) return;
    error = '';
    saved = false;
    try {
      await api.setMasking({
        mode: config.mode,
        columns: lines(columns),
        patterns: lines(patterns),
      });
      saved = true;
    } catch (e) {
      error = String(e);
    }
  }
</script>

{#if config}
  <p class="muted intro">
    Masking runs inside the proxy, before a query reaches the query log or the capture file. Saving
    restarts running listeners. Choose what each listener keeps in its settings.
  </p>

  <section class="panel">
    <h2>Masking</h2>
    <div class="modes" role="radiogroup" aria-label="Masking">
      {#each modes as mode (mode.value)}
        <label class="check">
          <input
            type="radio"
            name="mode"
            value={mode.value}
            bind:group={config.mode}
            onchange={save}
          />
          <span><strong>{mode.label}</strong> <span class="muted">{mode.hint}</span></span>
        </label>
      {/each}
    </div>
  </section>

  <section class="panel" class:off={config.mode !== 'rules'}>
    <h2>Rules</h2>
    <label class="field">
      <span class="label">Column names</span>
      <textarea rows="8" bind:value={columns} onchange={save} disabled={config.mode !== 'rules'}
      ></textarea>
    </label>
    <p class="muted">
      One per line. A value is masked when it is compared with, assigned to or inserted into a
      column whose name contains the entry, ignoring case. The same applies to a column in a result.
    </p>
    <label class="field">
      <span class="label">Patterns</span>
      <textarea rows="3" bind:value={patterns} onchange={save} disabled={config.mode !== 'rules'}
      ></textarea>
    </label>
    <p class="muted">
      One regular expression per line. A value that matches is masked in any column. The default
      finds card numbers.
    </p>
  </section>

  {#if error}<p class="pill err" role="alert">{error}</p>{/if}
  {#if saved}<p role="status" class="muted">Saved.</p>{/if}
{/if}

<style>
  .intro {
    max-width: 720px;
    margin: 0 0 16px;
  }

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

  .modes {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  textarea {
    font-family: var(--font-mono);
  }
</style>
