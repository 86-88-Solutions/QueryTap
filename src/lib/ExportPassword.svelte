<script lang="ts" module>
  /** The shortest password the app accepts for an encrypted export. */
  export const MIN_EXPORT_PASSWORD = 12;

  /** Whether an export can go: no password, or one long enough. */
  export function passwordReady(password: string | null) {
    return password === null || password.length >= MIN_EXPORT_PASSWORD;
  }
</script>

<script lang="ts">
  const MIN_LENGTH = MIN_EXPORT_PASSWORD;
  // No look-alike characters, so a password read off the screen types back the same.
  const ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789';

  /** Null when the export goes out without a password. */
  let { password = $bindable(null) }: { password?: string | null } = $props();

  let on = $state(false);
  let typed = $state('');

  $effect(() => {
    password = on ? typed : null;
  });

  function generate() {
    const bytes = crypto.getRandomValues(new Uint8Array(20));
    typed = Array.from(bytes, (b) => ALPHABET[b % ALPHABET.length]).join('');
  }
</script>

<div class="password">
  <label class="check">
    <input type="checkbox" bind:checked={on} /> Protect with a password
  </label>
  {#if on}
    <div class="row">
      <input
        aria-label="Export password"
        class="mono"
        autocomplete="off"
        spellcheck="false"
        bind:value={typed}
      />
      <button type="button" onclick={generate}>Generate</button>
    </div>
    {#if typed.length < MIN_LENGTH}
      <span class="muted">At least {MIN_LENGTH} characters.</span>
    {/if}
    <span class="muted">
      Saved as an AES-256 ZIP. Keep the password somewhere safe: QueryTap doesn't store it. 7-Zip
      opens the file on Windows and Linux, Keka or The Unarchiver on macOS. The macOS Archive
      Utility can't.
    </span>
  {/if}
</div>

<style>
  .password,
  .row {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .row {
    flex-direction: row;
  }

  .row input {
    flex: 1;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .mono {
    font-family: var(--font-mono);
  }
</style>
