<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Rules } from '../../lib/api';
  import Tuning from './Tuning.svelte';

  type Keys<T> = { [K in keyof Rules]: Rules[K] extends T ? K : never }[keyof Rules];
  const shapeRules: {
    toggle: Keys<boolean>;
    title: string;
    text: string;
    limits: { key: Keys<number>; label: string }[];
  }[] = [
    {
      toggle: 'deepOffset',
      title: 'Deep OFFSET pagination',
      text: 'Flags a large OFFSET. The database reads and discards every skipped row, so each page is slower than the last. Page with a keyset instead.',
      limits: [{ key: 'deepOffsetRows', label: 'OFFSET at least (rows)' }],
    },
    {
      toggle: 'largeInList',
      title: 'Huge IN list or too many parameters',
      text: 'Flags IN lists with many values and statements with many bind parameters. They slow parsing and planning, and drivers cap the parameter count.',
      limits: [
        { key: 'largeInListItems', label: 'IN list items' },
        { key: 'largeInListParams', label: 'Bind parameters' },
      ],
    },
    {
      toggle: 'orderByRandom',
      title: 'ORDER BY random()',
      text: 'Flags ORDER BY random() and rand(). The database sorts every matching row to return a few.',
      limits: [],
    },
    {
      toggle: 'cartesianJoin',
      title: 'Join without a condition',
      text: 'Flags a join with no ON or USING, and tables listed with commas and no WHERE. Every row pairs with every row.',
      limits: [],
    },
    {
      toggle: 'notInSubquery',
      title: 'NOT IN with a subquery',
      text: 'Flags NOT IN with a subquery. It returns no rows at all when the subquery yields a NULL. NOT EXISTS does not have that trap.',
      limits: [],
    },
    {
      toggle: 'inlinedLiterals',
      title: 'Literals instead of parameters',
      text: 'Flags columns compared with a number or string written into the SQL. The database cannot reuse the plan, and unescaped input allows SQL injection. Off by default, because queries typed by hand match it.',
      limits: [],
    },
    {
      toggle: 'repeatedQuery',
      title: 'Same query repeated',
      text: 'Flags the same SELECT with the same values run again and again on one connection. The result is a good candidate for a cache.',
      limits: [
        { key: 'repeatedQueryCount', label: 'Repeats' },
        { key: 'repeatedQueryWindowMs', label: 'Within (ms)' },
      ],
    },
    {
      toggle: 'repeatedPrepare',
      title: 'Statement prepared again and again',
      text: 'Flags the same statement parsed over and over on one connection. Reuse the prepared statement or turn on the driver statement cache.',
      limits: [
        { key: 'repeatedPrepareCount', label: 'Prepares' },
        { key: 'repeatedPrepareWindowMs', label: 'Within (ms)' },
      ],
    },
    {
      toggle: 'repeatedCount',
      title: 'Repeated COUNT(*) on one table',
      text: 'Flags COUNT(*) with no filter on the same table, again and again. Count once and reuse the number.',
      limits: [
        { key: 'repeatedCountTimes', label: 'Counts' },
        { key: 'repeatedCountWindowMs', label: 'Within (ms)' },
      ],
    },
  ];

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
      connection. Usually a loop that should be one query. Each burst is one issue with its count
      and total time.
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

  {#each shapeRules as r (r.toggle)}
    <section class="panel">
      <label class="check">
        <input type="checkbox" bind:checked={rules[r.toggle]} onchange={save} />
        <h2>{r.title}</h2>
      </label>
      <p class="muted">{r.text}</p>
      {#if r.limits.length}
        <div class="row">
          {#each r.limits as l (l.key)}
            <label class="field">
              <span class="label">{l.label}</span>
              <input
                type="number"
                min="1"
                bind:value={rules[l.key]}
                onchange={save}
                disabled={!rules[r.toggle]}
              />
            </label>
          {/each}
        </div>
      {/if}
    </section>
  {/each}

  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules.longTransaction} onchange={save} />
      <h2>Long open transaction</h2>
    </label>
    <p class="muted">
      Flags a transaction that stays open too long, or a connection that sits idle inside one. Open
      transactions hold locks and block vacuum.
    </p>
    <div class="row">
      <label class="field">
        <span class="label">Open longer than (ms)</span>
        <input
          type="number"
          min="1"
          bind:value={rules.longTransactionMs}
          onchange={save}
          disabled={!rules.longTransaction}
        />
      </label>
      <label class="field">
        <span class="label">Idle longer than (ms)</span>
        <input
          type="number"
          min="1"
          bind:value={rules.idleInTransactionMs}
          onchange={save}
          disabled={!rules.longTransaction}
        />
      </label>
    </div>
  </section>

  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules.unboundedResult} onchange={save} />
      <h2>Unbounded result</h2>
    </label>
    <p class="muted">
      Flags a <code>SELECT</code> with no <code>LIMIT</code> that returns many rows or a lot of data.
    </p>
    <div class="row">
      <label class="field">
        <span class="label">More than (rows)</span>
        <input
          type="number"
          min="1"
          bind:value={rules.unboundedResultRows}
          onchange={save}
          disabled={!rules.unboundedResult}
        />
      </label>
      <label class="field">
        <span class="label">More than (bytes)</span>
        <input
          type="number"
          min="1"
          bind:value={rules.unboundedResultBytes}
          onchange={save}
          disabled={!rules.unboundedResult}
        />
      </label>
    </div>
  </section>

  <section class="panel">
    <label class="check">
      <input type="checkbox" bind:checked={rules.unknownTraffic} onchange={save} />
      <h2>Unknown traffic</h2>
    </label>
    <p class="muted">
      Flags a connection once when QueryTap cannot decode its protocol, or only forwards it, as with
      <code>COPY</code> and replication.
    </p>
  </section>
  <Tuning {rules} />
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
