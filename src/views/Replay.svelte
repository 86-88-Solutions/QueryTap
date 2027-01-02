<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onDestroy, onMount } from 'svelte';
  import {
    api,
    type ListenerStatus,
    type ReplayFrom,
    type ReplayPace,
    type ReplayPreview,
    type ReplayRequest,
    type ReplayStatus,
    type SkipReason,
  } from '../lib/api';
  import { session } from '../lib/api/transport.svelte';
  import { formatCount, formatDuration, formatTime } from '../lib/format';
  import AskAiButton from './AskAiButton.svelte';

  let { initial = {} }: { initial?: ReplayFrom } = $props();

  const reasons: Record<SkipReason, string> = {
    masked: 'A value was masked when it was captured',
    no_parameters: 'Parameters were not captured',
    writes: 'Writes data or calls a procedure, and the target is not disposable',
    copy: 'COPY, LOAD DATA or INSERT BULK streams data that was not captured',
  };

  let listeners = $state<ListenerStatus[]>([]);
  // svelte-ignore state_referenced_locally
  let listener = $state<number | undefined>(initial.listener);
  let target = $state<number>();
  // svelte-ignore state_referenced_locally
  let connection = $state<number | undefined>(initial.connection);
  let since = $state('');
  let until = $state('');
  // svelte-ignore state_referenced_locally
  let text = $state(initial.text ?? '');
  // svelte-ignore state_referenced_locally
  let fingerprint = $state<string | undefined>(initial.fingerprint);
  // svelte-ignore state_referenced_locally
  let tag = $state(initial.tag ?? '');
  let user = $state('');
  let database = $state('');
  let password = $state('');
  let pace = $state<ReplayPace>('original');
  let disposable = $state(false);
  let preview = $state<ReplayPreview>();
  let status = $state<ReplayStatus>();
  let error = $state('');
  let starting = $state(false);
  let timer: ReturnType<typeof setInterval> | undefined;

  const source = $derived(listeners.find((l) => l.id === listener));
  const targets = $derived(listeners.filter((l) => l.engine === source?.engine));
  const time = (value: string) => (value ? new Date(value).getTime() : undefined);

  function request(): ReplayRequest | undefined {
    if (listener === undefined) return undefined;
    return {
      listener,
      target: target ?? listener,
      connection: connection || undefined,
      sinceMs: time(since),
      untilMs: time(until),
      text: text || undefined,
      fingerprint,
      tag: tag || undefined,
      user,
      database,
      pace,
      disposable,
    };
  }

  let previewTimer: ReturnType<typeof setTimeout>;
  $effect(() => {
    const r = request();
    clearTimeout(previewTimer);
    if (!r) return;
    previewTimer = setTimeout(async () => {
      preview = await api.replayPreview(r).catch(() => undefined);
    }, 250);
  });

  $effect(() => {
    if (connection) {
      api
        .explainLogin(connection)
        .then((login) => {
          if (!user) user = login.user;
          if (!database) database = login.database;
        })
        .catch(() => {});
    }
  });

  async function poll() {
    status = await api.replayStatus().catch(() => status);
    if (!status?.running) stopPolling();
  }

  // Progress arrives as events. Polling only covers a missed one.
  function startPolling() {
    stopPolling();
    timer = setInterval(poll, 2000);
  }

  /** A server's status names who started it, this computer's doesn't. */
  function arrived(next: ReplayStatus) {
    if (session.remote !== (next.startedBy != null)) return;
    status = next;
    if (status.running && !timer) startPolling();
    if (!status.running) stopPolling();
  }

  function stopPolling() {
    if (timer) clearInterval(timer);
    timer = undefined;
  }

  async function run() {
    const r = request();
    if (!r) return;
    error = '';
    starting = true;
    try {
      await api.replayStart(r, password);
      await poll();
      startPolling();
    } catch (e) {
      error = String(e);
    } finally {
      starting = false;
    }
  }

  let unlisten: (() => void) | undefined;
  onMount(async () => {
    unlisten = await listen<ReplayStatus>('replay', (e) => arrived(e.payload));
    listeners = await api.listeners();
    listener ??= listeners[0]?.id;
    status = await api.replayStatus().catch(() => undefined);
    if (status?.running) startPolling();
  });

  onDestroy(() => {
    stopPolling();
    unlisten?.();
  });

  const mean = (us: number, calls: number) => formatDuration(calls ? us / calls : 0);
  function change(before: number, after: number) {
    if (!before) return { text: '–', cls: '' };
    const pct = Math.round(((after - before) / before) * 100);
    return {
      text: `${pct > 0 ? '+' : ''}${pct}%`,
      cls: pct <= -10 ? 'faster' : pct >= 10 ? 'slower' : '',
    };
  }
  const running = $derived(status?.running ?? false);
  const report = $derived(status?.report);
</script>

<header>
  <div>
    <h1>Replay</h1>
    <p class="muted">Send captured statements to a database again and compare the timings.</p>
  </div>
</header>

<div class="body">
  <section class="panel" aria-label="What to replay">
    <h2>What to replay</h2>
    <div class="grid">
      <label>
        Captured on
        <select bind:value={listener} aria-label="Captured on">
          {#each listeners as l (l.id)}
            <option value={l.id}>{l.name}</option>
          {/each}
        </select>
      </label>
      <label>
        Connection
        <input
          type="number"
          min="1"
          bind:value={connection}
          placeholder="Any"
          aria-label="Connection"
        />
      </label>
      <label>
        From
        <input type="datetime-local" bind:value={since} aria-label="From" />
      </label>
      <label>
        To
        <input type="datetime-local" bind:value={until} aria-label="To" />
      </label>
      <label>
        Text contains
        <input bind:value={text} placeholder="Any" aria-label="Text contains" />
      </label>
      <label>
        Request tag
        <input bind:value={tag} placeholder="key or key=value" aria-label="Request tag" />
      </label>
    </div>
    {#if fingerprint}
      <p>
        <button class="small" onclick={() => (fingerprint = undefined)}>
          Only <span class="mono">{fingerprint}</span> ✕
        </button>
      </p>
    {/if}
    {#if preview}
      <p class="muted" role="status">
        {formatCount(preview.statements)} statements from {formatCount(preview.connections)}
        connections{preview.truncated ? ', the latest only' : ''}.
        {#if preview.masked}{formatCount(preview.masked)} with masked values,{/if}
        {#if preview.noParameters}{formatCount(preview.noParameters)} without parameters,{/if}
        {#if preview.writes}{formatCount(preview.writes)} that write,{/if}
        {#if preview.copy}{formatCount(preview.copy)} that stream data,{/if}
        {formatCount(preview.masked + preview.noParameters + preview.writes + preview.copy)} skipped.
      </p>
    {/if}
  </section>

  <section class="panel" aria-label="Target">
    <h2>Target</h2>
    <div class="grid">
      <label>
        Upstream of
        <select
          value={target ?? listener}
          onchange={(e) => (target = Number(e.currentTarget.value))}
          aria-label="Target listener"
        >
          {#each targets as l (l.id)}
            <option value={l.id}>{l.name} ({l.upstreamHost}:{l.upstreamPort})</option>
          {/each}
        </select>
      </label>
      <label>
        User
        <input bind:value={user} aria-label="User" autocomplete="off" />
      </label>
      <label>
        Database
        <input bind:value={database} aria-label="Database" autocomplete="off" />
      </label>
      <label>
        Password
        <input type="password" bind:value={password} aria-label="Password" autocomplete="off" />
      </label>
    </div>
    <p class="muted">The password is used for this run only and is not saved.</p>
    <fieldset>
      <legend>Pace</legend>
      <label class="inline">
        <input type="radio" bind:group={pace} value="original" /> Keep the original gaps
      </label>
      <label class="inline">
        <input type="radio" bind:group={pace} value="fast" /> As fast as possible
      </label>
    </fieldset>
    <label class="inline">
      <input type="checkbox" bind:checked={disposable} /> This target is disposable: also run statements
      that write
    </label>
    {#if disposable}
      <p class="warn">
        Writes run for real and are not rolled back. Only use a copy of the data you can throw away.
      </p>
    {:else}
      <p class="muted">
        {#if source?.engine === 'sqlserver'}
          Statements that write and procedure calls are skipped. Every other statement runs in a
          transaction that is rolled back.
        {:else}
          Statements that write are skipped, and every session is read only, so the server refuses a
          write that gets through.
        {/if}
      </p>
    {/if}
    <div class="actions">
      {#if running}
        <button onclick={() => api.replayCancel()}>Stop</button>
      {:else}
        <button
          class="primary"
          onclick={run}
          disabled={starting || listener === undefined || !preview?.statements}
        >
          Replay
        </button>
      {/if}
      {#if error}<span class="error" role="alert">{error}</span>{/if}
    </div>
    {#if running && status}
      <progress max={status.total} value={status.done} aria-label="Replay progress"></progress>
      <span class="muted">{formatCount(status.done)} of {formatCount(status.total)}</span>
    {/if}
    {#if session.remote}
      <p class="muted">
        The server runs one replay at a time, and the audit log records who started it.
        {#if status?.startedBy}
          Last run: {status.startedBy}, {formatTime(status.startedAtMs)}, on {status.target}.
        {/if}
      </p>
    {/if}
  </section>

  {#if status?.error}
    <section class="panel">
      <h2>Replay failed</h2>
      <p class="error">{status.error}</p>
    </section>
  {/if}

  {#if report}
    <section class="panel" aria-label="Result">
      <h2>Result</h2>
      <p class="muted">
        Replayed {formatCount(report.replayed)} of {formatCount(report.statements)} statements in
        {formatDuration(report.elapsedMs * 1000)}, {formatCount(report.skipped)} skipped.
        {#if report.cancelled}Stopped before the end.{/if}
        {#if status?.truncated}Only the latest statements were replayed.{/if}
      </p>
      {#if !status?.running}
        <AskAiButton
          label="Ask AI why queries got slower or failed"
          request={{ topic: { kind: 'replay' } }}
        />
      {/if}
      {#if report.shapes.length}
        <table>
          <thead>
            <tr>
              <th>Query shape</th>
              <th class="num">Calls</th>
              <th class="num">Before</th>
              <th class="num">After</th>
              <th class="num">Change</th>
              <th class="num">Errors</th>
              <th class="num">Row counts differ</th>
            </tr>
          </thead>
          <tbody>
            {#each report.shapes as s (s.fingerprint)}
              {const c = $derived(change(s.beforeUs, s.afterUs))}
              <tr>
                <td class="mono sql" title={s.fingerprint}>{s.fingerprint}</td>
                <td class="num">{formatCount(s.calls)}</td>
                <td class="num">{mean(s.beforeUs, s.calls)}</td>
                <td class="num">{mean(s.afterUs, s.calls)}</td>
                <td class="num {c.cls}">{c.text}</td>
                <td class="num" title={s.firstError ?? ''}>
                  {s.errorsBefore} →
                  <span class={{ error: s.errorsAfter > s.errorsBefore }}>{s.errorsAfter}</span>
                </td>
                <td class="num">{formatCount(s.rowDifferences)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
        <p class="muted">Before and after are mean times per call.</p>
      {/if}
      {#if report.skips.length}
        <h3>Skipped</h3>
        <table>
          <thead>
            <tr><th>Query shape</th><th>Why</th><th class="num">Statements</th></tr>
          </thead>
          <tbody>
            {#each report.skips as s (s.fingerprint + s.reason)}
              <tr>
                <td class="mono sql" title={s.fingerprint}>{s.fingerprint}</td>
                <td>{reasons[s.reason]}</td>
                <td class="num">{formatCount(s.count)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </section>
  {/if}
</div>

<style>
  header {
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  header p {
    margin: 4px 0 0;
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 16px 24px;
    overflow: auto;
  }

  .panel {
    padding: 16px;
  }

  .panel h2 {
    margin-bottom: 12px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
    gap: 8px 12px;
  }

  .grid label {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  fieldset {
    border: 0;
    margin: 8px 0;
    padding: 0;
    display: flex;
    gap: 16px;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 12px;
  }

  progress {
    width: 240px;
    margin-top: 8px;
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    padding: 4px 8px;
    border-bottom: 1px solid var(--rule);
    text-align: left;
  }

  .num {
    text-align: right;
    white-space: nowrap;
  }

  .sql {
    max-width: 480px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .faster {
    color: var(--phosphor);
  }

  .slower,
  .error {
    color: var(--red);
  }

  .warn {
    color: var(--amber);
  }
</style>
