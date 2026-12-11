<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Rules } from '../../lib/api';

  let rules = $state<Rules>();
  onMount(async () => (rules = await api.rules()));

  async function save() {
    if (rules) await api.setRules($state.snapshot(rules));
  }
</script>

{#if rules}
  <p class="muted intro">Rules run on every query as it is stored. Changes apply to new queries.</p>

  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules.slowQuery} onchange={save} />
      <h2>Slow query</h2>
    </label>
    <p class="muted">Flags queries that take longer than a limit.</p>
    <label class="field">
      <span class="label">Slower than (ms)</span>
      <input
        type="number"
        min="1"
        bind:value={rules.slowQueryMs}
        onchange={save}
        disabled={!rules.slowQuery}
      />
    </label>
  </section>

  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules.nPlusOne} onchange={save} />
      <h2>N+1 pattern</h2>
    </label>
    <p class="muted">
      Flags the same SELECT, with only its values changed, run many times in a row on one
      connection. Usually a loop that should be one query.
    </p>
    <div class="row">
      <label class="field">
        <span class="label">Repeats</span>
        <input
          type="number"
          min="2"
          bind:value={rules.nPlusOneCount}
          onchange={save}
          disabled={!rules.nPlusOne}
        />
      </label>
      <label class="field">
        <span class="label">Within (ms)</span>
        <input
          type="number"
          min="1"
          bind:value={rules.nPlusOneWindowMs}
          onchange={save}
          disabled={!rules.nPlusOne}
        />
      </label>
    </div>
  </section>

  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules.selectStar} onchange={save} />
      <h2>SELECT * without LIMIT</h2>
    </label>
    <p class="muted">
      Flags <code>SELECT *</code> with no <code>LIMIT</code> or <code>FETCH</code>. It reads every
      column of every matching row.
    </p>
  </section>

  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules.writeWithoutWhere} onchange={save} />
      <h2>UPDATE or DELETE without WHERE</h2>
    </label>
    <p class="muted">
      Flags <code>UPDATE</code> and <code>DELETE</code> with no <code>WHERE</code>, or a
      <code>WHERE</code>
      that is always true such as <code>1 = 1</code>. They change every row.
    </p>
  </section>

  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules.leadingWildcardLike} onchange={save} />
      <h2>LIKE with a leading wildcard</h2>
    </label>
    <p class="muted">
      Flags <code>LIKE</code> and <code>ILIKE</code> patterns that start with <code>%</code> or
      <code>_</code>. An index cannot serve them, so the database scans the table.
    </p>
  </section>

  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules.limitWithoutOrder} onchange={save} />
      <h2>LIMIT without ORDER BY</h2>
    </label>
    <p class="muted">
      Flags <code>LIMIT</code> with no <code>ORDER BY</code>. The database returns an arbitrary set
      of rows.
    </p>
  </section>
{/if}

<style>
  .intro {
    margin: 0 0 16px;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 10px;
    max-width: 720px;
    margin-bottom: 16px;
    padding: 16px;
  }

  p {
    margin: 0;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .row {
    display: flex;
    gap: 16px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 160px;
  }
</style>
