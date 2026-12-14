<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    DEFAULT_ANTHROPIC_MODEL,
    presets,
    type AskAiKind,
    type AskAiSettings,
    type AskAiSettingsView,
  } from '../../lib/api';
  import { refreshAskAi } from '../../lib/askai.svelte';

  const kinds: { id: AskAiKind; label: string }[] = [
    { id: 'anthropic', label: 'Anthropic (API key)' },
    { id: 'openai', label: 'OpenAI-compatible host (API key)' },
    { id: 'local', label: 'Local runner (no key)' },
  ];

  let kind = $state<AskAiKind>('anthropic');
  let preset = $state('');
  let baseUrl = $state('');
  let model = $state(DEFAULT_ANTHROPIC_MODEL);
  let apiKey = $state('');
  let hasKey = $state(false);
  let keychainError = $state<string | null>(null);
  let models = $state<string[]>([]);
  let error = $state('');
  let status = $state('');
  let busy = $state(false);
  let server = $state<AskAiSettingsView['server']>(null);

  const options = $derived(presets.filter((p) => p.kind === kind));
  const settings = $derived<AskAiSettings>({ kind, preset, baseUrl, model });

  onMount(async () => {
    const saved = await api.askAiSettings();
    server = saved.server ?? null;
    keychainError = saved.keychainError;
    hasKey = saved.hasKey;
    if (saved.kind) {
      kind = saved.kind;
      preset = saved.preset;
      baseUrl = saved.baseUrl;
      model = saved.model;
    }
  });

  function chooseKind(next: AskAiKind) {
    kind = next;
    error = status = '';
    models = [];
    preset = next === 'anthropic' ? '' : (presets.find((p) => p.kind === next)?.id ?? '');
    baseUrl = presets.find((p) => p.id === preset)?.baseUrl ?? '';
    model = next === 'anthropic' ? DEFAULT_ANTHROPIC_MODEL : '';
  }

  function choosePreset(id: string) {
    preset = id;
    baseUrl = presets.find((p) => p.id === id)?.baseUrl ?? '';
    models = [];
  }

  async function loadModels() {
    error = status = '';
    try {
      models = await api.askAiModels(baseUrl, kind !== 'local' && (hasKey || apiKey !== ''));
      if (!models.length) status = 'The runner lists no models.';
    } catch (e) {
      models = [];
      error = String(e);
    }
  }

  async function save() {
    error = status = '';
    busy = true;
    try {
      const saved = await api.setAskAiSettings($state.snapshot(settings), apiKey || null);
      hasKey = saved.hasKey;
      keychainError = saved.keychainError;
      apiKey = '';
      status = 'Saved.';
      await refreshAskAi();
    } catch (e) {
      error = String(e);
      if (String(e).includes('keychain')) keychainError = String(e);
    }
    busy = false;
  }

  async function test() {
    error = status = '';
    busy = true;
    try {
      await api.testAskAi($state.snapshot(settings), apiKey || null);
      status = 'The provider answered. The connection works.';
    } catch (e) {
      error = String(e);
    }
    busy = false;
  }
</script>

<p class="muted intro">
  Ask AI sends a query, its plan and its findings to a language model and shows an explanation and a
  suggested fix. It runs only when you press the button, and QueryTap shows you exactly what is sent
  first. The SQL and values are already masked by your capture settings. If masking is off,
  parameter values are not sent.
</p>

{#if server}
  <section class="panel">
    <h2>Team key</h2>
    <p>
      The connected server lends its key ({server.model}): {server.usedToday} of {server.dailyLimit}
      questions used today. A provider set up below takes its place.
    </p>
  </section>
{/if}

<section class="panel">
  <label class="field">
    <span class="label">Provider</span>
    <select value={kind} onchange={(e) => chooseKind(e.currentTarget.value as AskAiKind)}>
      {#each kinds as k (k.id)}<option value={k.id}>{k.label}</option>{/each}
    </select>
  </label>

  {#if kind !== 'anthropic'}
    <label class="field">
      <span class="label">{kind === 'local' ? 'Runner' : 'Host'}</span>
      <select value={preset} onchange={(e) => choosePreset(e.currentTarget.value)}>
        {#each options as p (p.id)}<option value={p.id}>{p.label}</option>{/each}
      </select>
    </label>
    <label class="field">
      <span class="label">Base URL</span>
      <input bind:value={baseUrl} autocomplete="off" spellcheck="false" />
    </label>
  {/if}

  {#if kind !== 'local'}
    <label class="field">
      <span class="label">API key</span>
      <input
        type="password"
        bind:value={apiKey}
        autocomplete="new-password"
        disabled={keychainError !== null}
        placeholder={hasKey ? 'Saved in the OS keychain. Type to replace it.' : ''}
      />
    </label>
  {/if}

  <label class="field">
    <span class="label">Model</span>
    <input bind:value={model} autocomplete="off" spellcheck="false" list="ask-ai-models" />
    <datalist id="ask-ai-models">
      {#each models as m (m)}<option value={m}></option>{/each}
    </datalist>
  </label>
  {#if kind !== 'anthropic'}
    <div>
      <button class="small" onclick={loadModels} disabled={!baseUrl.trim()}>List models</button>
      {#if models.length}<span class="muted"> {models.length} found. Pick one above.</span>{/if}
    </div>
  {/if}

  {#if keychainError}
    <p class="pill err" role="alert">
      {keychainError}
    </p>
  {/if}

  <div class="actions">
    <button onclick={save} disabled={busy}>Save</button>
    <button onclick={test} disabled={busy}>Test connection</button>
  </div>
  <p class="muted">
    API keys are kept in the OS keychain (macOS Keychain, Windows Credential Manager, or the Secret
    Service on Linux) and never in QueryTap's database or settings.
  </p>
</section>

{#if error}<p class="pill err" role="alert">{error}</p>{/if}
{#if status}<p role="status" class="muted">{status}</p>{/if}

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

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .actions {
    display: flex;
    gap: 8px;
  }
</style>
