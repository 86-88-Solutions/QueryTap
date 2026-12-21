<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    type CertificateFile,
    type ServerAuth,
    type ServerProbe,
    type ServerProfile,
    type Servers,
  } from '../../lib/api';
  import { remote, syncSession } from '../../lib/server.svelte';

  let servers = $state<Servers>();
  let status = $state('');
  let error = $state('');
  let busy = $state(false);

  // Adding a server
  let url = $state('');
  let probe = $state<ServerProbe>();
  let name = $state('');
  let auth = $state<ServerAuth>('token');
  let token = $state('');
  let trusted = $state(false);
  // A client certificate, for a server with client_auth on
  let certPath = $state('');
  let certPassword = $state('');
  /** The saved server whose certificate is being replaced. */
  let editingCert = $state<number | null>(null);

  const certificate = (): CertificateFile | null =>
    certPath.trim() ? { path: certPath.trim(), password: certPassword } : null;

  const refresh = async () => (servers = await api.servers());
  onMount(refresh);

  async function run(work: () => Promise<unknown>, done = '') {
    busy = true;
    error = '';
    status = '';
    try {
      await work();
      status = done;
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
      await refresh();
      await syncSession();
    }
  }

  async function check() {
    probe = undefined;
    await run(async () => {
      probe = await api.probeServer(url, certificate());
      name = name || new URL(probe.url).hostname;
      auth = probe.sso ? 'sso' : 'token';
      trusted = false;
    });
  }

  async function add() {
    if (!probe) return;
    const p = probe;
    await run(async () => {
      const profile: ServerProfile = {
        id: 0,
        name,
        url: p.url,
        auth,
        ca: p.ca?.der ?? null,
        caFingerprint: p.ca?.fingerprint ?? null,
        clientCert: null,
      };
      const saved = await api.saveServer(profile, auth === 'token' ? token : null, certificate());
      if (auth === 'sso') await api.signInServer(saved.id);
      else await api.connectServer(saved.id);
      probe = undefined;
      url = name = token = certPath = certPassword = '';
    }, 'Connected.');
  }

  const replaceCert = (p: ServerProfile) =>
    run(async () => {
      await api.saveServer(p, null, certificate());
      editingCert = null;
      certPath = certPassword = '';
    }, `Saved the client certificate for ${p.name}. Connect again to use it.`);

  const removeCert = (p: ServerProfile) =>
    run(
      () => api.saveServer({ ...p, clientCert: null }, null),
      `Removed the client certificate for ${p.name}.`,
    );

  const connect = (p: ServerProfile) =>
    run(
      () => (p.auth === 'sso' ? api.signInServer(p.id) : api.connectServer(p.id)),
      `Connected to ${p.name}.`,
    );
  const canAdd = $derived(
    !!probe && !!name.trim() && (!probe.ca || trusted) && (auth === 'sso' || !!token.trim()),
  );
</script>

<section class="panel">
  <h2>Server</h2>
  {#if remote.connected}
    <p>
      Showing <strong>{remote.connected.name}</strong> (<code>{remote.connected.url}</code>, version {remote
        .connected.version}) as {remote.connected.caller.name}, with the
      {remote.connected.caller.role} role.
    </p>
    <div class="actions">
      <button
        disabled={busy}
        onclick={() => run(() => api.disconnectServer(), 'Back to Local mode.')}
      >
        Back to Local mode
      </button>
      {#if servers?.profiles.find((p) => p.id === remote.connected?.id)?.auth === 'sso'}
        <button disabled={busy} onclick={() => run(() => api.signOutServer(), 'Signed out.')}>
          Sign out
        </button>
      {/if}
    </div>
  {:else}
    <p>Local mode: this app shows its own listeners and captures.</p>
  {/if}
  {#if remote.error}<p class="error">{remote.error}</p>{/if}
</section>

{#if servers?.profiles.length}
  <section class="panel">
    <h2>Saved servers</h2>
    <ul>
      {#each servers.profiles as p (p.id)}
        <li>
          <div>
            <strong>{p.name}</strong> <code>{p.url}</code>
            <span class="muted">{p.auth === 'sso' ? 'Sign-in' : 'Token'}</span>
            {#if p.caFingerprint}
              <div class="muted fp">Pinned CA {p.caFingerprint}</div>
            {/if}
            {#if p.clientCert}
              <div class="muted">
                Client certificate {p.clientCert.name}, serial
                <code>{p.clientCert.serial}</code>, expires
                {new Date(p.clientCert.expiresAtMs).toLocaleDateString()}
              </div>
            {/if}
            {#if editingCert === p.id}
              <div class="cert">
                {@render certFields()}
                <div class="actions">
                  <button
                    class="primary"
                    disabled={busy || !certPath.trim()}
                    onclick={() => replaceCert(p)}
                  >
                    Save certificate
                  </button>
                  <button disabled={busy} onclick={() => (editingCert = null)}>Cancel</button>
                </div>
              </div>
            {/if}
          </div>
          <div class="actions">
            {#if remote.connected?.id !== p.id}
              <button disabled={busy} onclick={() => connect(p)}>
                {p.auth === 'sso' ? 'Sign in' : 'Connect'}
              </button>
            {/if}
            {#if editingCert !== p.id}
              <button
                disabled={busy}
                onclick={() => {
                  editingCert = p.id;
                  certPath = certPassword = '';
                }}
              >
                {p.clientCert ? 'Replace certificate' : 'Add certificate'}
              </button>
            {/if}
            {#if p.clientCert}
              <button disabled={busy} onclick={() => removeCert(p)}>Remove certificate</button>
            {/if}
            <button
              class="danger"
              disabled={busy}
              onclick={() => run(() => api.deleteServer(p.id))}
            >
              Remove
            </button>
          </div>
        </li>
      {/each}
    </ul>
  </section>
{/if}

<section class="panel">
  <h2>Add a server</h2>
  <div class="row">
    <label class="field grow">
      <span class="label">Address</span>
      <input bind:value={url} placeholder="https://querytap.example.com:7420" />
    </label>
    <button disabled={busy || !url.trim()} onclick={check}>Check</button>
  </div>
  {#if editingCert === null}
    <details class="cert" open={!!certPath}>
      <summary>Client certificate (only if the server asks for one)</summary>
      {@render certFields()}
    </details>
  {/if}
  {#if probe}
    <p>QueryTap server {probe.version} answered at <code>{probe.url}</code>.</p>
    {#if probe.ca}
      <div class="warn">
        <p>
          This server uses its own CA. Compare this fingerprint with the one in the server's log
          before you trust it:
        </p>
        <code class="fp">{probe.ca.fingerprint}</code>
        <label>
          <input type="checkbox" bind:checked={trusted} /> The fingerprints match. Trust this CA.
        </label>
      </div>
    {/if}
    <label class="field">
      <span class="label">Name</span>
      <input bind:value={name} />
    </label>
    {#if probe.sso}
      <div class="field">
        <span class="label">Connect with</span>
        <label><input type="radio" bind:group={auth} value="sso" /> Sign in with {probe.sso}</label>
        <label><input type="radio" bind:group={auth} value="token" /> An API token</label>
      </div>
    {/if}
    {#if auth === 'token'}
      <label class="field">
        <span class="label">API token</span>
        <input type="password" bind:value={token} placeholder="qtp_…" autocomplete="off" />
      </label>
      <p class="muted">The token goes to the OS keychain.</p>
    {/if}
    <div class="actions">
      <button class="primary" disabled={busy || !canAdd} onclick={add}>
        {auth === 'sso' ? 'Save and sign in' : 'Save and connect'}
      </button>
    </div>
  {/if}
</section>

{#snippet certFields()}
  <label class="field">
    <span class="label">Certificate file (.p12)</span>
    <input bind:value={certPath} placeholder="/path/to/laptop.p12" />
  </label>
  <label class="field">
    <span class="label">File password</span>
    <input type="password" bind:value={certPassword} autocomplete="off" />
  </label>
  <p class="muted">
    From <code>querytapd cert issue</code>. The key goes to the OS keychain. A certificate never
    replaces the token or sign-in.
  </p>
{/snippet}

{#if status}<p role="status" class="muted">{status}</p>{/if}
{#if error}<p role="alert" class="error">{error}</p>{/if}

<style>
  .cert {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 8px;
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

  ul {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li,
  .row {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 12px;
  }

  .grow {
    flex: 1;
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

  .fp {
    font-size: 12px;
    word-break: break-all;
  }

  .warn {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border: 1px solid var(--rule);
  }

  .error {
    color: var(--red);
  }
</style>
