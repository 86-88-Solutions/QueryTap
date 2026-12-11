<script lang="ts">
  import { onMount } from 'svelte';
  import { updatesApi, type UpdateCheck, type UpdateSettings } from '../../lib/updates-api';

  let settings = $state<UpdateSettings>();
  let result = $state<UpdateCheck>();
  let error = $state('');
  let checking = $state(false);

  onMount(async () => (settings = await updatesApi.settings()));

  async function toggle() {
    if (!settings) return;
    settings = { checkOnLaunch: !settings.checkOnLaunch };
    await updatesApi.setSettings(settings);
  }

  async function check() {
    checking = true;
    error = '';
    try {
      result = (await updatesApi.check(true)) ?? undefined;
    } catch {
      result = undefined;
      error = 'Could not reach GitHub. Check your connection and try again.';
    } finally {
      checking = false;
    }
  }
</script>

{#if settings}
  <section class="panel">
    <h2>Updates</h2>
    <p class="muted">
      QueryTap asks GitHub for the latest release and tells you when a newer one exists. It never
      downloads or installs anything.
    </p>
    <label class="row">
      <input type="checkbox" checked={settings.checkOnLaunch} onchange={toggle} />
      Check for updates when QueryTap starts
    </label>
    <div class="row">
      <button onclick={check} disabled={checking}>Check now</button>
      {#if error}
        <span role="alert">{error}</span>
      {:else if result?.available}
        <span role="status">
          QueryTap {result.available.version} is available.
          <button
            class="link"
            onclick={() => result?.available && updatesApi.open(result.available.url)}
          >
            View release
          </button>
        </span>
      {:else if result}
        <span role="status" class="muted">QueryTap {result.current} is up to date.</span>
      {/if}
    </div>
  </section>
{/if}

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 720px;
    padding: 16px;
  }

  p,
  h2 {
    margin: 0;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .link {
    border: none;
    background: none;
    color: var(--phosphor);
    text-decoration: underline;
    cursor: pointer;
  }
</style>
