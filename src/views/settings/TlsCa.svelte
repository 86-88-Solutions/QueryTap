<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type CaStatus } from '../../lib/api';

  let ca = $state<CaStatus | null>(null);
  let loaded = $state(false);
  let message = $state('');
  let error = $state('');
  let confirming = $state(false);
  let busy = $state(false);

  const expires = (seconds: number) =>
    new Date(seconds * 1000).toLocaleDateString(undefined, { dateStyle: 'medium' });

  async function load() {
    try {
      ca = await api.caStatus();
    } catch (e) {
      error = String(e);
    }
    loaded = true;
  }
  onMount(load);

  async function run(work: () => Promise<string>) {
    busy = true;
    message = '';
    error = '';
    try {
      message = await work();
    } catch (e) {
      error = String(e);
    }
    busy = false;
  }

  const generate = () =>
    run(async () => {
      ca = await api.regenerateCa();
      confirming = false;
      return 'Created a new CA. Trust it again and export it again wherever you used the old one.';
    });
  const trust = () =>
    run(async () => {
      await api.trustCa();
      await load();
      return 'Added the CA to the system trust store.';
    });
  const untrust = () =>
    run(async () => {
      await api.untrustCa();
      await load();
      return 'Removed the CA from the system trust store.';
    });
  const save = (format: 'pem' | 'jks') =>
    run(async () => {
      const { path, password } = await api.exportCa(format);
      return password ? `Saved ${path}. Truststore password: ${password}` : `Saved ${path}`;
    });
</script>

<section class="panel">
  <h2>Local CA</h2>
  <p class="muted">
    QueryTap signs a certificate for localhost, 127.0.0.1 and ::1 with this CA when a listener
    accepts TLS. The CA can sign those names only. Its private key stays in the OS keychain.
  </p>
  {#if ca}
    <dl>
      <dt>Name</dt>
      <dd>{ca.name}</dd>
      <dt>Expires</dt>
      <dd>{expires(ca.expires)}</dd>
      <dt>SHA-256</dt>
      <dd><code>{ca.fingerprint}</code></dd>
      <dt>Certificate</dt>
      <dd><code>{ca.certPath}</code></dd>
      <dt>System store</dt>
      <dd>{ca.trusted ? 'Trusted' : 'Not trusted'}</dd>
    </dl>
    <div class="actions">
      {#if ca.trusted}
        <button disabled={busy} onclick={untrust}>Remove from system store</button>
      {:else}
        <button class="primary" disabled={busy} onclick={trust}>Trust in system store</button>
      {/if}
      <button disabled={busy} onclick={() => save('pem')}>Export PEM</button>
      <button disabled={busy} onclick={() => save('jks')}>Export Java truststore</button>
    </div>
    <p class="muted">
      Trusting and removing ask for administrator rights. Exports go to your Downloads folder. Each
      Java truststore export shows its password once.
    </p>
    <div class="actions">
      {#if confirming}
        <button class="danger" disabled={busy} onclick={generate}>Replace the CA</button>
        <button onclick={() => (confirming = false)}>Cancel</button>
        <span class="muted">Clients that trust the old CA stop trusting QueryTap.</span>
      {:else}
        <button class="danger" onclick={() => (confirming = true)}>Regenerate CA…</button>
      {/if}
    </div>
  {:else if loaded}
    <p>
      There is no CA yet. QueryTap creates one when you turn on client TLS for a listener, or you
      can create it now.
    </p>
    <div class="actions">
      <button class="primary" disabled={busy} onclick={generate}>Create CA</button>
    </div>
  {/if}
  {#if message}<p role="status">{message}</p>{/if}
  {#if error}<p class="pill err" role="alert">{error}</p>{/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 720px;
    padding: 16px;
  }

  p {
    margin: 0;
  }

  dl {
    display: grid;
    grid-template-columns: 110px 1fr;
    gap: 6px 12px;
    margin: 0;
  }

  dt {
    color: var(--muted);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
</style>
