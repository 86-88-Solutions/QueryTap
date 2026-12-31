<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    presetLabels,
    type ListenerStatus,
    type MaskAction,
    type MaskConfig,
    type MaskMatch,
    type MaskMode,
    type MaskPreset,
    type MaskRule,
    type MaskTrace,
    type Rewritten,
  } from '../../lib/api';
  import { formatCount } from '../../lib/format';

  const modes: { value: MaskMode; label: string; hint: string }[] = [
    {
      value: 'rules',
      label: 'Mask by rule',
      hint: 'Apply the rules below.',
    },
    {
      value: 'all',
      label: 'Mask everything',
      hint: 'Hide every literal, parameter and response value.',
    },
    { value: 'off', label: 'Off', hint: 'Keep values as they are.' },
  ];

  const kinds: { value: MaskMatch['kind']; label: string }[] = [
    { value: 'column_contains', label: 'Column name contains' },
    { value: 'column_equals', label: 'Column name is' },
    { value: 'column_regex', label: 'Column name matches regex' },
    { value: 'value_regex', label: 'Value matches regex' },
    { value: 'preset', label: 'Value is a' },
    { value: 'comment', label: 'Comment or tag contains' },
  ];

  const actions: { value: MaskAction; label: string }[] = [
    { value: 'mask', label: 'Mask fully' },
    { value: 'keep_last4', label: 'Keep last 4' },
    { value: 'hash', label: 'Keyed hash' },
    { value: 'drop', label: 'Drop the query' },
  ];

  const presets = Object.entries(presetLabels) as [MaskPreset, string][];

  let config = $state<MaskConfig>();
  let listeners = $state<ListenerStatus[]>([]);
  let dirty = $state(false);
  let saving = $state(false);
  let error = $state('');
  let saved = $state(false);

  let testSql = $state('');
  let testParams = $state('');
  let testListener = $state<number | null>(null);
  let trace = $state<MaskTrace>();
  let testError = $state('');

  let confirmApply = $state(false);
  let applying = $state(false);
  let applied = $state<Rewritten>();

  onMount(async () => {
    config = await api.masking();
    listeners = await api.listeners().catch(() => []);
  });

  function changed() {
    dirty = true;
    saved = false;
  }

  async function save() {
    if (!config) return;
    error = '';
    saved = false;
    saving = true;
    try {
      await api.setMasking($state.snapshot(config));
      dirty = false;
      saved = true;
    } catch (e) {
      error = String(e);
    } finally {
      saving = false;
    }
  }

  async function setMode(mode: MaskMode) {
    if (!config) return;
    config.mode = mode;
    await save();
  }

  function addRule(match: MaskMatch) {
    config?.rules.push({ name: '', enabled: true, match, action: 'mask', listeners: [] });
    changed();
  }

  function setKind(rule: MaskRule, kind: MaskMatch['kind']) {
    rule.match =
      kind === 'preset'
        ? { kind, value: 'email' }
        : { kind, value: rule.match.kind === 'preset' ? '' : rule.match.value };
    changed();
  }

  function move(i: number, by: number) {
    if (!config) return;
    const [rule] = config.rules.splice(i, 1);
    config.rules.splice(i + by, 0, rule);
    changed();
  }

  function remove(i: number) {
    config?.rules.splice(i, 1);
    changed();
  }

  function toggleListener(rule: MaskRule, id: number, on: boolean) {
    rule.listeners = on ? [...rule.listeners, id] : rule.listeners.filter((l) => l !== id);
    changed();
  }

  async function test() {
    if (!config) return;
    testError = '';
    try {
      const params = testParams
        .split('\n')
        .filter((line, i, all) => line !== '' || i < all.length - 1)
        .map((line) => (line === 'NULL' ? null : line));
      trace = await api.testMasking($state.snapshot(config), testSql, params, testListener);
    } catch (e) {
      testError = String(e);
    }
  }

  async function apply() {
    applying = true;
    error = '';
    try {
      applied = await api.applyMasking();
      confirmApply = false;
    } catch (e) {
      error = String(e);
    } finally {
      applying = false;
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
            checked={config.mode === mode.value}
            onchange={() => setMode(mode.value)}
          />
          <span><strong>{mode.label}</strong> <span class="muted">{mode.hint}</span></span>
        </label>
      {/each}
    </div>
  </section>

  <section class={['panel', { off: config.mode !== 'rules' }]}>
    <h2>Rules</h2>
    <p class="muted">
      The first rule that matches a value decides what happens to it. A column rule covers values
      compared with, assigned to or inserted into that column, and the column in results. A keyed
      hash keeps equal values equal, so they still group. Drop keeps the whole query out of the log.
    </p>
    <fieldset class="rules" disabled={config.mode !== 'rules'}>
      {#each config.rules as rule, i (i)}
        <div
          class={['rule', { disabled: !rule.enabled }]}
          aria-label={`Rule ${i + 1}`}
          role="group"
        >
          <div class="line">
            <input type="checkbox" aria-label="On" bind:checked={rule.enabled} onchange={changed} />
            <select
              aria-label="Match"
              value={rule.match.kind}
              onchange={(e) => setKind(rule, e.currentTarget.value as MaskMatch['kind'])}
            >
              {#each kinds as kind (kind.value)}
                <option value={kind.value}>{kind.label}</option>
              {/each}
            </select>
            {#if rule.match.kind === 'preset'}
              <select aria-label="Preset" bind:value={rule.match.value} onchange={changed}>
                {#each presets as [value, label] (value)}
                  <option {value}>{label}</option>
                {/each}
              </select>
            {:else}
              <input
                class="mono grow"
                aria-label="Text"
                bind:value={rule.match.value}
                oninput={changed}
              />
            {/if}
            <select aria-label="Action" bind:value={rule.action} onchange={changed}>
              {#each actions as action (action.value)}
                <option value={action.value}>{action.label}</option>
              {/each}
            </select>
            <button aria-label="Move up" disabled={i === 0} onclick={() => move(i, -1)}>↑</button>
            <button
              aria-label="Move down"
              disabled={i === config.rules.length - 1}
              onclick={() => move(i, 1)}
            >
              ↓
            </button>
            <button aria-label="Remove" onclick={() => remove(i)}>×</button>
          </div>
          <div class="line small">
            <input
              class="grow"
              aria-label="Name"
              placeholder="Name (optional)"
              bind:value={rule.name}
              oninput={changed}
            />
            {#if listeners.length}
              <span class="muted">Listeners:</span>
              <label class="check">
                <input
                  type="checkbox"
                  checked={rule.listeners.length === 0}
                  onchange={() => {
                    rule.listeners = [];
                    changed();
                  }}
                />
                All
              </label>
              {#each listeners as l (l.id)}
                <label class="check">
                  <input
                    type="checkbox"
                    checked={rule.listeners.includes(l.id)}
                    onchange={(e) => toggleListener(rule, l.id, e.currentTarget.checked)}
                  />
                  {l.name}
                </label>
              {/each}
            {/if}
          </div>
        </div>
      {:else}
        <p class="muted">No rules. Nothing is masked in this mode.</p>
      {/each}
      <div class="line">
        <button onclick={() => addRule({ kind: 'column_contains', value: '' })}>Add rule</button>
        <select
          aria-label="Add a preset"
          value=""
          onchange={(e) => {
            if (e.currentTarget.value) {
              addRule({ kind: 'preset', value: e.currentTarget.value as MaskPreset });
              e.currentTarget.value = '';
            }
          }}
        >
          <option value="">Add a preset…</option>
          {#each presets as [value, label] (value)}
            <option {value}>{label}</option>
          {/each}
        </select>
        <span class="grow"></span>
        <button class="primary" onclick={save} disabled={!dirty || saving}>
          {saving ? 'Saving…' : 'Save rules'}
        </button>
      </div>
    </fieldset>
    {#if error}<p class="pill err" role="alert">{error}</p>{/if}
    {#if saved}<p role="status" class="muted">Saved. New captures use these rules.</p>{/if}
  </section>

  <section class="panel">
    <h2>Test</h2>
    <p class="muted">See what the rules on screen would store, saved or not.</p>
    <label class="field">
      <span class="label">SQL</span>
      <textarea class="mono" rows="3" bind:value={testSql}></textarea>
    </label>
    <div class="line">
      <label class="field grow">
        <span class="label">Parameters, one per line</span>
        <textarea class="mono" rows="2" bind:value={testParams}></textarea>
      </label>
      {#if listeners.length}
        <label class="field">
          <span class="label">As listener</span>
          <select bind:value={testListener}>
            <option value={null}>Any</option>
            {#each listeners as l (l.id)}
              <option value={l.id}>{l.name}</option>
            {/each}
          </select>
        </label>
      {/if}
    </div>
    <div class="line"><button onclick={test} disabled={!testSql.trim()}>Test</button></div>
    {#if testError}<p class="pill err" role="alert">{testError}</p>{/if}
    {#if trace}
      <div class="result" aria-label="Test result" role="region">
        {#if trace.dropped}
          <p><strong>Dropped.</strong> This query would not be stored.</p>
        {:else}
          <code class="mono">{trace.sql}</code>
          {#if trace.params.length}
            <code class="mono">{trace.params.map((p) => p ?? 'NULL').join(', ')}</code>
          {/if}
        {/if}
        <p class="muted">
          {trace.fired.length ? `Rules that fired: ${trace.fired.join('; ')}` : 'No rule fired.'}
        </p>
      </div>
    {/if}
  </section>

  <section class="panel">
    <h2>Stored captures</h2>
    <p class="muted">
      Rules apply to new captures. To mask what is already stored with the saved rules, apply them
      once. Values masked before stay masked, and queries a drop rule matches are deleted. The audit
      log records it.
    </p>
    <div class="line">
      {#if confirmApply}
        <button class="danger" onclick={apply} disabled={applying || dirty}>
          {applying ? 'Applying…' : 'Rewrite stored captures'}
        </button>
        <button onclick={() => (confirmApply = false)} disabled={applying}>Cancel</button>
        {#if dirty}<span class="muted">Save the rules first.</span>{/if}
      {:else}
        <button onclick={() => (confirmApply = true)}>Apply to stored captures…</button>
      {/if}
    </div>
    {#if applied}
      <p role="status" class="muted">
        Checked {formatCount(applied.checked)} queries: {formatCount(applied.changed)} masked again,
        {formatCount(applied.dropped)} deleted.
      </p>
    {/if}
  </section>
{/if}

<style>
  .intro {
    max-width: 820px;
    margin: 0 0 16px;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 820px;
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

  .rules {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin: 0;
    padding: 0;
    border: 0;
  }

  .rule {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px;
    border: 1px solid var(--rule);
  }

  .rule.disabled {
    opacity: 0.6;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .small {
    font-size: 12px;
  }

  .grow {
    flex: 1;
    min-width: 120px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .mono,
  textarea {
    font-family: var(--font-mono);
  }

  .result {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px;
    border: 1px solid var(--rule);
    background: var(--side);
  }

  .result code {
    white-space: pre-wrap;
    word-break: break-word;
  }
</style>
