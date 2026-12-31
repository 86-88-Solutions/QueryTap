<script lang="ts">
  import { onMount } from 'svelte';
  import { api, expiresSoon, type ApiToken, type Role } from '../../lib/api';
  import { remote } from '../../lib/server.svelte';

  const DAY_MS = 24 * 60 * 60 * 1000;

  let tokens = $state<ApiToken[]>([]);
  let loaded = $state(false);
  let error = $state('');
  let busy = $state(false);
  let name = $state('');
  let role = $state<Role>('viewer');
  /** '' takes the server's default. */
  let expiry = $state('');
  /** The secret just made, shown once. */
  let shown = $state<{ label: string; token: string } | null>(null);
  /** The token waiting for a second click to rotate or revoke. */
  let confirming = $state<{ id: number; action: 'rotate' | 'revoke' } | null>(null);
  let now = $state(Date.now());

  onMount(load);

  async function load() {
    try {
      tokens = await api.tokens();
      now = Date.now();
      remote.expiringTokens = tokens.filter((t) => expiresSoon(t, now));
      error = '';
    } catch (e) {
      error = String(e);
    }
    loaded = true;
  }

  async function run(work: () => Promise<void>) {
    busy = true;
    error = '';
    try {
      await work();
      await load();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
      confirming = null;
    }
  }

  function create(event: SubmitEvent) {
    event.preventDefault();
    const days = expiry === '' ? null : Number(expiry);
    return run(async () => {
      const issued = await api.createToken(name.trim(), role, days);
      shown = { label: `Token ${issued.record.name} created.`, token: issued.token };
      name = '';
    });
  }

  function act(token: ApiToken, action: 'rotate' | 'revoke') {
    if (confirming?.id !== token.id || confirming.action !== action) {
      confirming = { id: token.id, action };
      return;
    }
    return run(async () => {
      if (action === 'rotate') {
        const issued = await api.rotateToken(token.id);
        const until = issued.record.oldSecretUntilMs;
        shown = {
          label:
            `Token ${token.name} has a new secret.` +
            (until && until > Date.now()
              ? ` The old one works until ${new Date(until).toLocaleString()}.`
              : ' The old one has stopped working.'),
          token: issued.token,
        };
      } else {
        await api.revokeToken(token.id);
        if (shown?.label.includes(` ${token.name} `)) shown = null;
      }
    });
  }

  function ago(ms: number): string {
    const minutes = Math.floor((now - ms) / 60_000);
    if (minutes < 1) return 'Just now';
    if (minutes < 60) return `${minutes} min ago`;
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return hours === 1 ? '1 hour ago' : `${hours} hours ago`;
    const days = Math.floor(hours / 24);
    return days === 1 ? '1 day ago' : `${days} days ago`;
  }

  function expires(token: ApiToken): { text: string; warn: boolean } {
    if (token.expiresAtMs === null) return { text: 'Never. Set an expiry.', warn: true };
    const left = token.expiresAtMs - now;
    if (left <= 0) return { text: 'Expired', warn: true };
    const days = Math.ceil(left / DAY_MS);
    const text = days === 1 ? 'In 1 day' : `In ${days} days`;
    return { text, warn: expiresSoon(token, now) };
  }
</script>

<section class="panel">
  <h2>API tokens</h2>
  <p class="muted">
    Tokens let scripts, dashboards and the app reach {remote.connected?.name ?? 'this server'}.
    Rotating gives a token a new secret and keeps the old one working for a grace period, so you can
    update the client in time.
  </p>

  <form class="row" onsubmit={create}>
    <label>
      Name
      <input bind:value={name} placeholder="ci, grafana, alice laptop" required />
    </label>
    <label>
      Role
      <select bind:value={role}>
        <option value="viewer">Viewer</option>
        <option value="operator">Operator</option>
        <option value="admin">Admin</option>
      </select>
    </label>
    <label>
      Expires
      <select bind:value={expiry}>
        <option value="">Server default</option>
        <option value="7">In 7 days</option>
        <option value="30">In 30 days</option>
        <option value="90">In 90 days</option>
        <option value="365">In 1 year</option>
        <option value="0">Never</option>
      </select>
    </label>
    <button type="submit" disabled={busy || !name.trim()}>Create token</button>
  </form>

  {#if shown}
    <div class="token" role="status">
      <p>{shown.label} Copy the secret now. QueryTap shows it only once.</p>
      <code>{shown.token}</code>
    </div>
  {/if}

  {#if error}
    <p role="alert">{error}</p>
  {/if}

  {#if loaded && tokens.length === 0 && !error}
    <p class="muted">No tokens yet.</p>
  {:else if tokens.length > 0}
    <table>
      <thead>
        <tr>
          <th>Name</th>
          <th>Role</th>
          <th>Expires</th>
          <th>Last used</th>
          <th></th>
        </tr>
      </thead>
      <tbody>
        {#each tokens as token (token.id)}
          {const expiry = $derived(expires(token))}
          <tr>
            <td>
              {token.name}
              {#if token.oldSecretUntilMs && token.oldSecretUntilMs > now}
                <span class="muted small">
                  Old secret works until {new Date(token.oldSecretUntilMs).toLocaleString()}
                </span>
              {/if}
            </td>
            <td>{token.role}</td>
            <td class={{ warn: expiry.warn }}>{expiry.text}</td>
            <td>
              {#if token.lastUsedAtMs}
                {ago(token.lastUsedAtMs)}
                {#if token.lastUsedFrom}<span class="muted">from {token.lastUsedFrom}</span>{/if}
              {:else}
                <span class="muted">Never</span>
              {/if}
            </td>
            <td class="actions">
              <button disabled={busy} onclick={() => act(token, 'rotate')}>
                {confirming?.id === token.id && confirming.action === 'rotate'
                  ? 'Confirm rotate'
                  : 'Rotate'}
              </button>
              <button class="danger" disabled={busy} onclick={() => act(token, 'revoke')}>
                {confirming?.id === token.id && confirming.action === 'revoke'
                  ? 'Confirm revoke'
                  : 'Revoke'}
              </button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 960px;
    padding: 16px;
  }

  p,
  h2 {
    margin: 0;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 12px;
  }

  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .token {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  code {
    word-break: break-all;
    user-select: all;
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

  th {
    color: var(--muted);
    font-weight: 400;
  }

  .small {
    display: block;
    font-size: 12px;
  }

  .warn {
    color: var(--amber);
  }

  .actions {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
  }
</style>
