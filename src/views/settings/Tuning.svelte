<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    type ListenerStatus,
    type Rule,
    type Rules,
    type RulesOverride,
    type Tuning,
  } from '../../lib/api';
  import { ruleTitle } from '../../lib/rules';

  let { rules }: { rules: Rules } = $props();

  type Group = {
    toggle: keyof Rules;
    title: string;
    limits: { key: keyof Rules; label: string }[];
  };
  const groups: Group[] = [
    {
      toggle: 'slowQuery',
      title: 'Slow query',
      limits: [{ key: 'slowQueryMs', label: 'Slower than (ms)' }],
    },
    {
      toggle: 'nPlusOne',
      title: 'N+1 pattern',
      limits: [
        { key: 'nPlusOneCount', label: 'Repeats' },
        { key: 'nPlusOneWindowMs', label: 'Within (ms)' },
      ],
    },
    { toggle: 'selectStar', title: 'SELECT * without LIMIT', limits: [] },
    { toggle: 'writeWithoutWhere', title: 'UPDATE or DELETE without WHERE', limits: [] },
    { toggle: 'leadingWildcardLike', title: 'LIKE with a leading wildcard', limits: [] },
    { toggle: 'limitWithoutOrder', title: 'LIMIT without ORDER BY', limits: [] },
    {
      toggle: 'deepOffset',
      title: 'Deep OFFSET pagination',
      limits: [{ key: 'deepOffsetRows', label: 'OFFSET at least (rows)' }],
    },
    {
      toggle: 'largeInList',
      title: 'Huge IN list or too many parameters',
      limits: [
        { key: 'largeInListItems', label: 'IN list items' },
        { key: 'largeInListParams', label: 'Bind parameters' },
      ],
    },
    { toggle: 'orderByRandom', title: 'ORDER BY random()', limits: [] },
    { toggle: 'cartesianJoin', title: 'Join without a condition', limits: [] },
    { toggle: 'notInSubquery', title: 'NOT IN with a subquery', limits: [] },
    { toggle: 'inlinedLiterals', title: 'Literals instead of parameters', limits: [] },
    {
      toggle: 'repeatedQuery',
      title: 'Same query repeated',
      limits: [
        { key: 'repeatedQueryCount', label: 'Repeats' },
        { key: 'repeatedQueryWindowMs', label: 'Within (ms)' },
      ],
    },
    {
      toggle: 'repeatedPrepare',
      title: 'Statement prepared again and again',
      limits: [
        { key: 'repeatedPrepareCount', label: 'Prepares' },
        { key: 'repeatedPrepareWindowMs', label: 'Within (ms)' },
      ],
    },
    {
      toggle: 'repeatedCount',
      title: 'Repeated COUNT(*) on one table',
      limits: [
        { key: 'repeatedCountTimes', label: 'Counts' },
        { key: 'repeatedCountWindowMs', label: 'Within (ms)' },
      ],
    },
    {
      toggle: 'longTransaction',
      title: 'Long open transaction',
      limits: [{ key: 'longTransactionMs', label: 'Open longer than (ms)' }],
    },
    {
      toggle: 'unboundedResult',
      title: 'Unbounded result',
      limits: [
        { key: 'unboundedResultRows', label: 'More than (rows)' },
        { key: 'unboundedResultBytes', label: 'More than (bytes)' },
      ],
    },
    { toggle: 'unknownTraffic', title: 'Unknown traffic', limits: [] },
    {
      toggle: 'idleInTransaction',
      title: 'Idle in transaction',
      limits: [{ key: 'idleInTransactionMs', label: 'Idle longer than (ms)' }],
    },
    {
      toggle: 'chattyTransaction',
      title: 'Chatty transaction',
      limits: [{ key: 'chattyTransactionStatements', label: 'Statements' }],
    },
    {
      toggle: 'connectionChurn',
      title: 'Connection churn',
      limits: [
        { key: 'connectionChurnCount', label: 'Connections' },
        { key: 'connectionChurnWindowMs', label: 'Within (ms)' },
        { key: 'connectionChurnQueries', label: 'Queries or fewer' },
      ],
    },
    {
      toggle: 'tooManyConnections',
      title: 'Too many connections',
      limits: [{ key: 'maxConnectionsPerClient', label: 'Open per client' }],
    },
    {
      toggle: 'errorSpike',
      title: 'Error spike',
      limits: [
        { key: 'errorSpikeCount', label: 'Errors' },
        { key: 'errorSpikeWindowMs', label: 'Within (ms)' },
      ],
    },
    { toggle: 'lockConflict', title: 'Deadlock or lock conflict', limits: [] },
  ];
  const excludable = (Object.keys(ruleTitle) as Rule[]).filter((r) => r !== 'unknown_traffic');

  let tuning = $state<Tuning>({ listeners: {}, muted: [], exclusions: [] });
  let listeners = $state<ListenerStatus[]>([]);
  let listener = $state<number>();
  let rule = $state<Rule>('select_star');
  let table = $state('');

  onMount(async () => {
    tuning = (await api.tuning()) ?? tuning;
    listeners = (await api.listeners()) ?? [];
  });

  const save = () => api.setTuning($state.snapshot(tuning));
  const current = $derived<RulesOverride>(
    listener === undefined ? {} : (tuning.listeners[listener] ?? {}),
  );

  async function set(key: keyof Rules, value: boolean | number | undefined) {
    if (listener === undefined) return;
    const next = { ...current };
    if (value === undefined || (typeof value === 'number' && Number.isNaN(value))) delete next[key];
    else next[key] = value;
    if (Object.keys(next).length === 0) delete tuning.listeners[listener];
    else tuning.listeners[listener] = next;
    await save();
  }

  const choice = (key: keyof Rules) => (key in current ? String(current[key]) : 'global');

  async function addExclusion(event: SubmitEvent) {
    event.preventDefault();
    const name = table.trim();
    if (!name || tuning.exclusions.some((e) => e.rule === rule && e.table === name)) return;
    tuning.exclusions.push({ rule, table: name });
    table = '';
    await save();
  }

  async function removeExclusion(index: number) {
    tuning.exclusions.splice(index, 1);
    await save();
  }
</script>

<h2 class="heading">Per listener</h2>
<section class="panel">
  <p class="muted">
    Give one listener its own limits, or turn a rule off for it. Anything you leave on
    <em>Same as above</em> follows the settings above.
  </p>
  <label class="field">
    <span class="label">Listener</span>
    <select bind:value={listener}>
      <option value={undefined}>Choose a listener</option>
      {#each listeners as l (l.id)}
        <option value={l.id}>{l.name}</option>
      {/each}
    </select>
  </label>
  {#if listener !== undefined}
    {#each groups as group (group.toggle)}
      <div class="override">
        <label class="field">
          <span class="label">{group.title}</span>
          <select
            aria-label="Override: {group.title}"
            value={choice(group.toggle)}
            onchange={(e) => {
              const v = e.currentTarget.value;
              void set(group.toggle, v === 'global' ? undefined : v === 'true');
            }}
          >
            <option value="global">Same as above</option>
            <option value="true">On</option>
            <option value="false">Off</option>
          </select>
        </label>
        {#each group.limits as limit (limit.key)}
          <label class="field">
            <span class="label">{limit.label}</span>
            <input
              type="number"
              min="1"
              aria-label="Override: {limit.label}"
              placeholder={String(rules[limit.key])}
              value={current[limit.key] ?? ''}
              onchange={(e) => void set(limit.key, e.currentTarget.valueAsNumber)}
            />
          </label>
        {/each}
      </div>
    {/each}
  {/if}
</section>

<h2 class="heading">Excluded tables</h2>
<section class="panel">
  <p class="muted">
    A rule skips every query that touches one of its excluded tables, such as
    <code>schema_migrations</code>. A name without a schema matches that table in every schema.
  </p>
  <form class="row" onsubmit={addExclusion}>
    <label class="field">
      <span class="label">Rule</span>
      <select bind:value={rule}>
        {#each excludable as r (r)}
          <option value={r}>{ruleTitle[r]}</option>
        {/each}
      </select>
    </label>
    <label class="field">
      <span class="label">Table</span>
      <input type="text" bind:value={table} placeholder="schema_migrations" />
    </label>
    <button class="add" type="submit">Exclude</button>
  </form>
  {#if tuning.exclusions.length > 0}
    <ul>
      {#each tuning.exclusions as e, i (e.rule + e.table)}
        <li>
          <span class="mono">{e.table}</span>
          <span class="muted">{ruleTitle[e.rule]}</span>
          <button class="small" onclick={() => removeExclusion(i)}>
            Remove<span class="sr-only"> {e.table} from {ruleTitle[e.rule]}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .heading {
    margin: 24px 0 12px;
    font-size: 15px;
  }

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

  .override,
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 16px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 200px;
  }

  ul {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: 12px;
  }
</style>
