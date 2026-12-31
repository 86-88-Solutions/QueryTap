<script lang="ts">
  import { onMount } from 'svelte';
  import { api, session, type AuditCheck, type AuditEntry, type AuditFormat } from '../../lib/api';
  import { formatCount } from '../../lib/format';
  import ExportPassword, { passwordReady } from '../../lib/ExportPassword.svelte';

  const PAGE = 100;

  let entries = $state<AuditEntry[]>([]);
  let actions = $state<string[]>([]);
  let action = $state<string | null>(null);
  let more = $state(false);
  let check = $state<AuditCheck>();
  let verifying = $state(false);
  let format = $state<AuditFormat>('csv');
  let exporting = $state(false);
  let password = $state<string | null>(null);
  let status = $state('');
  let error = $state('');

  // Action families, such as "listener" for listener.add and listener.delete.
  const families = $derived([...new Set(actions.map((a) => a.split('.')[0]))]);

  async function load(reset: boolean) {
    error = '';
    try {
      const before = reset ? null : (entries.at(-1)?.id ?? null);
      const page = await api.auditLog(before, PAGE, action);
      entries = reset ? page : [...entries, ...page];
      more = page.length === PAGE;
    } catch (e) {
      error = String(e);
    }
  }

  onMount(async () => {
    await load(true);
    actions = await api.auditActions().catch(() => []);
  });

  async function verify() {
    verifying = true;
    error = '';
    try {
      check = await api.verifyAudit();
      // Show the rows as they are now, edits included.
      await load(true);
    } catch (e) {
      error = String(e);
    } finally {
      verifying = false;
    }
  }

  async function exportLog() {
    exporting = true;
    status = '';
    error = '';
    try {
      const stamp = new Date().toISOString().slice(0, 10);
      const path = await api.exportAudit(
        action,
        format,
        `querytap-audit-${stamp}.${format}`,
        password,
      );
      status = `Saved to ${path}`;
    } catch (e) {
      error = String(e);
    } finally {
      exporting = false;
    }
  }

  const time = (ms: number) => new Date(ms).toLocaleString();
</script>

<section class="panel">
  <h2>Audit log</h2>
  <p class="muted">
    {session.remote
      ? `Sensitive actions on ${session.server}, by token or signed-in person.`
      : 'Sensitive actions taken in this app: setting changes, exports, deletes, replays, Ask AI sends, MCP calls and Remote mode sign-ins.'}
    Each entry holds a hash of the one before it, so an edited or removed entry breaks the chain.
  </p>
  <div class="row">
    <button onclick={verify} disabled={verifying}>{verifying ? 'Verifying…' : 'Verify'}</button>
    {#if check}
      {#if check.brokenAt === null}
        <span role="status" class="ok">
          Chain intact: {formatCount(check.checked)} entries checked{check.unhashed
            ? `, ${formatCount(check.unhashed)} older entries from before the chain`
            : ''}.
        </span>
      {:else}
        <span role="alert" class="bad">
          The chain breaks at entry {check.brokenAt}. That entry, or one before it, was changed or
          removed outside QueryTap.
        </span>
      {/if}
    {/if}
  </div>
</section>

<section class="panel">
  <div class="row">
    <label class="field">
      <span class="label">Action</span>
      <select
        value={action ?? ''}
        onchange={(e) => {
          action = e.currentTarget.value || null;
          load(true);
        }}
      >
        <option value="">All actions</option>
        {#each families as family (family)}
          <option value={family}>{family}</option>
        {/each}
      </select>
    </label>
    <span class="spacer"></span>
    <label class="field">
      <span class="label">Export as</span>
      <select bind:value={format}>
        <option value="csv">CSV</option>
        <option value="json">JSON</option>
      </select>
    </label>
    <button onclick={exportLog} disabled={exporting || !passwordReady(password)}>
      {exporting ? 'Exporting…' : 'Export'}
    </button>
  </div>
  <ExportPassword bind:password />
  {#if status}<p role="status" class="muted">{status}</p>{/if}
  {#if error}<p role="alert" class="bad">{error}</p>{/if}
  {#if entries.length}
    <table>
      <thead>
        <tr><th>Time</th><th>Action</th><th>By</th><th>Detail</th></tr>
      </thead>
      <tbody>
        {#each entries as entry (entry.id)}
          <tr class={{ broken: check?.brokenAt === entry.id }}>
            <td class="time">{time(entry.atMs)}</td>
            <td><code>{entry.action}</code></td>
            <td>{entry.actor}{entry.address ? ` (${entry.address})` : ''}</td>
            <td class="detail">{entry.detail}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if more}<button onclick={() => load(false)}>Show older</button>{/if}
  {:else if !error}
    <p class="muted">No entries yet.</p>
  {/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 960px;
    margin-bottom: 16px;
    padding: 16px;
  }

  p {
    margin: 0;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 12px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .spacer {
    flex: 1;
  }

  .ok {
    color: var(--phosphor);
  }

  .bad {
    color: var(--red);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    padding: 6px 8px;
    border-bottom: 1px solid var(--rule);
    text-align: left;
    vertical-align: top;
  }

  .time {
    white-space: nowrap;
  }

  .detail {
    word-break: break-word;
  }

  tr.broken td {
    background: var(--red-bg);
  }
</style>
