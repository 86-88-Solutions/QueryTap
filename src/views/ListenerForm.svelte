<script lang="ts">
  import { api, type Engine, type ListenerDef } from '../lib/api';
  import { connectionStrings, engines, freePort } from '../lib/engines';
  import { remote } from '../lib/server.svelte';

  let {
    def,
    running,
    taken = [],
    onclose,
  }: {
    def: ListenerDef;
    running: boolean;
    /** Local ports other listeners use. */
    taken?: number[];
    onclose: () => void;
  } = $props();

  // svelte-ignore state_referenced_locally
  let form = $state({ ...def });
  let error = $state('');
  let confirmDelete = $state(false);

  const isNew = $derived(def.id === 0);
  const sqlserver = $derived(form.engine === 'sqlserver');
  // A server older than the app may not know every engine.
  const outdated = $derived(
    remote.connected && !remote.connected.engines.includes('sqlserver')
      ? remote.connected.version
      : '',
  );

  /** Moves the ports and client TLS to the new engine's defaults, unless you changed them. */
  function changeEngine(engine: Engine) {
    const old = form.engine;
    if (form.upstreamPort === engines[old].upstream) form.upstreamPort = engines[engine].upstream;
    if (isNew) {
      if (form.bindPort === freePort(old, taken)) form.bindPort = freePort(engine, taken);
      if (form.clientTls === clientTls(old)) form.clientTls = clientTls(engine);
    }
    form.engine = engine;
  }

  /** SQL Server drivers encrypt unless told not to. */
  function clientTls(engine: Engine) {
    return engine === 'sqlserver' ? 'allow' : 'off';
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    error = '';
    try {
      const status = await api.saveListener($state.snapshot(form));
      if (status.error) {
        form.id = status.id;
        error = status.error;
      } else {
        onclose();
      }
    } catch (e) {
      error = String(e);
    }
  }

  async function remove() {
    await api.deleteListener(def.id);
    onclose();
  }
</script>

<header>
  <div>
    <div class="muted crumb">
      <button class="link" onclick={onclose}>Listeners</button> / {def.name || 'New listener'}
    </div>
    <h1>{isNew ? 'Add listener' : 'Edit listener'}</h1>
  </div>
  <button onclick={onclose}>Cancel</button>
  <button class="primary" type="submit" form="listener-form">
    {isNew ? 'Save and start' : running ? 'Save and restart' : 'Save'}
  </button>
</header>

<div class="body">
  <form id="listener-form" onsubmit={save}>
    {#if error}<p class="pill err" role="alert">{error}</p>{/if}
    <section class="panel">
      <h2>General</h2>
      <label class="field">
        <span class="label">Name</span>
        <input bind:value={form.name} placeholder="orders-db" required />
      </label>
      <label class="field">
        <span class="label">Database engine</span>
        <select
          value={form.engine}
          onchange={(e) => changeEngine((e.currentTarget as HTMLSelectElement).value as Engine)}
        >
          <option value="postgres">PostgreSQL</option>
          <option value="mysql">MySQL or MariaDB</option>
          <option value="sqlserver" disabled={outdated !== ''}>SQL Server</option>
        </select>
      </label>
      {#if outdated}
        <p class="muted">
          This server runs QueryTap {outdated}. Update the server to add SQL Server listeners.
        </p>
      {/if}
    </section>

    <section class="panel">
      <h2>Local side: your app connects here</h2>
      <div class="row">
        <label class="field">
          <span class="label">Bind address</span>
          <select bind:value={form.bindHost}>
            <option value="127.0.0.1">127.0.0.1 (this computer only)</option>
            <option value="::1">::1 (this computer only, IPv6)</option>
            <option value="0.0.0.0">0.0.0.0 (all interfaces)</option>
          </select>
        </label>
        <label class="field port">
          <span class="label">Local port</span>
          <input type="number" min="1" max="65535" bind:value={form.bindPort} required />
        </label>
      </div>
      {#if form.bindHost === '0.0.0.0'}
        <p class="pill warn">Other computers on your network can reach this listener.</p>
      {/if}
    </section>

    <section class="panel">
      <h2>Client TLS</h2>
      <label class="field">
        <span class="label">Encrypt connections from your apps</span>
        <select bind:value={form.clientTls}>
          <option value="off">Off (plain connections only)</option>
          <option value="allow">Allow (TLS when the client asks for it)</option>
          <option value="require">Require (refuse plain connections)</option>
        </select>
      </label>
      {#if form.clientTls !== 'off'}
        <label class="field">
          <span class="label">Certificate</span>
          <select bind:value={form.clientTlsSource}>
            <option value="local">QueryTap's local CA (automatic)</option>
            <option value="ca">Your own CA signs it</option>
            <option value="certificate">Your own server certificate</option>
          </select>
        </label>
        {#if form.clientTlsSource === 'local'}
          <p class="muted">
            QueryTap signs a certificate for localhost with its local CA. Clients that check
            certificates must trust that CA. Open Settings, TLS and local CA to export it.
          </p>
        {:else}
          <div class="row">
            <label class="field">
              <span class="label">
                {form.clientTlsSource === 'ca'
                  ? 'CA certificate'
                  : 'Certificate (PEM, chain allowed)'}
              </span>
              <input
                aria-label="Certificate file"
                bind:value={form.clientTlsCert}
                placeholder={form.clientTlsSource === 'ca'
                  ? '/path/to/my-ca.pem'
                  : '/path/to/server.crt'}
              />
            </label>
            <label class="field">
              <span class="label">Private key (PEM)</span>
              <input
                aria-label="Private key file"
                bind:value={form.clientTlsKey}
                placeholder="/path/to/key.pem"
              />
            </label>
          </div>
          <p class="muted">
            {#if form.clientTlsSource === 'ca'}
              QueryTap issues the listener certificate from this CA each time the listener starts.
            {:else}
              QueryTap shows this certificate as it is. It must name the address your apps use.
            {/if}
            QueryTap reads the files from disk and saves only their paths.
          </p>
        {/if}
      {/if}
    </section>

    <section class="panel">
      <h2>Upstream {engines[form.engine].server}</h2>
      <div class="row">
        <label class="field">
          <span class="label">Host</span>
          <input bind:value={form.upstreamHost} placeholder="db.internal" required />
        </label>
        <label class="field port">
          <span class="label">Port</span>
          <input type="number" min="1" max="65535" bind:value={form.upstreamPort} required />
        </label>
      </div>
      {#if sqlserver}
        <p class="muted">
          For a named instance, such as HOST\SQLEXPRESS, enter the host and the TCP port of the
          instance. SQL Server Configuration Manager shows the port.
        </p>
      {/if}
    </section>

    <section class="panel">
      <h2>Upstream TLS</h2>
      <label class="field">
        <span class="label">TLS mode</span>
        <select bind:value={form.tlsMode}>
          <option value="verify">TLS, verify (certificate and host name)</option>
          <option value="no-verify">TLS, no verify (encrypted, certificate not checked)</option>
          <option value="off">Off (plain connection)</option>
        </select>
      </label>
      {#if form.tlsMode === 'no-verify'}
        <p class="pill warn">
          The server certificate is not checked, so anyone in the middle could read your traffic.
        </p>
      {/if}
      {#if form.tlsMode !== 'off'}
        {#if form.tlsMode === 'verify'}
          <label class="field">
            <span class="label">CA bundle (optional, PEM file)</span>
            <input bind:value={form.tlsCaFile} placeholder="/path/to/rds-global-bundle.pem" />
          </label>
        {/if}
        <div class="row">
          <label class="field">
            <span class="label">Client certificate (optional)</span>
            <input bind:value={form.tlsClientCert} placeholder="/path/to/client.crt" />
          </label>
          <label class="field">
            <span class="label">Client key</span>
            <input bind:value={form.tlsClientKey} placeholder="/path/to/client.key" />
          </label>
        </div>
      {/if}
    </section>

    <section class="panel">
      <h2>Capture</h2>
      <label class="field">
        <span class="label">What to keep</span>
        <select bind:value={form.capture}>
          <option value="statements">Statements only</option>
          <option value="parameters">Statements and parameters</option>
          <option value="responses">Statements, parameters and responses</option>
        </select>
      </label>
      <p class="muted">
        Responses keep the first 100 rows of each result. Masking rules in Settings apply before
        anything is saved.
      </p>
    </section>

    <section class="panel">
      <label class="check">
        <input type="checkbox" bind:checked={form.autoStart} /> Start when QueryTap opens
      </label>
    </section>
  </form>

  <aside>
    <section class="panel">
      <h2>App connection string</h2>
      <p class="muted">Change only the host and port your app uses.</p>
      {#each connectionStrings(form.engine, form.bindHost, form.bindPort) as { client, text } (client)}
        {#if client}<span class="label">{client}</span>{/if}
        <code>{text}</code>
      {/each}
      {#if sqlserver && form.clientTls !== 'off'}
        <p class="muted">
          Drivers check the listener's certificate. Trust its CA on your computer, or add
          TrustServerCertificate=true while you develop.
        </p>
      {/if}
    </section>
    {#if !isNew}
      <section class="panel">
        <h2>Delete listener</h2>
        <p class="muted">Queries this listener captured stay in the log.</p>
        {#if confirmDelete}
          <div class="buttons">
            <button class="danger" onclick={remove}>Delete {def.name}</button>
            <button onclick={() => (confirmDelete = false)}>Cancel</button>
          </div>
        {:else}
          <div class="buttons">
            <button class="danger" onclick={() => (confirmDelete = true)}>Delete listener…</button>
          </div>
        {/if}
      </section>
    {/if}
  </aside>
</div>

<style>
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 16px 24px;
    border-bottom: 1px solid var(--rule);
  }

  header > div {
    flex: 1;
  }

  .crumb {
    font-size: 12px;
  }

  .link {
    height: auto;
    padding: 0;
    border: 0;
    background: none;
    color: var(--phosphor);
    font-weight: 400;
    text-decoration: underline;
  }

  .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 320px;
    gap: 16px;
    padding: 24px;
  }

  form,
  aside {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px;
  }

  p {
    margin: 0;
  }

  .row {
    display: flex;
    gap: 16px;
  }

  .field {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 6px;
  }

  .field.port {
    flex: 0 0 120px;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  code {
    padding: 8px 10px;
    border: 1px solid var(--rule);
    background: var(--side);
    color: var(--phosphor);
    word-break: break-all;
  }

  .buttons {
    display: flex;
    gap: 8px;
  }
</style>
