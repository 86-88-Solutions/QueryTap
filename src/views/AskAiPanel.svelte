<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type AskAiPrompt, type AskAiRequest } from '../lib/api';
  import { confirmation } from '../lib/askai.svelte';
  import { parseMarkdown } from '../lib/markdown';
  import { openSettings } from '../lib/nav.svelte';

  let { request, onclose }: { request: AskAiRequest; onclose: () => void } = $props();

  let phase = $state<'preview' | 'loading' | 'done' | 'error'>('loading');
  let prompt = $state<AskAiPrompt>();
  let answer = $state('');
  let failure = $state('');
  let copied = $state<number>();

  const blocks = $derived(parseMarkdown(answer));
  const summary = $derived(
    {
      query: 'Your query, plan and findings',
      index: 'The index, the query shapes it helps and its costs',
      timeline: 'The window: query shapes, slow queries and lock waits',
      replay: 'The replay: shapes that got slower or failed, with their plans',
    }[request.topic?.kind ?? 'query'],
  );

  async function send() {
    phase = 'loading';
    failure = '';
    try {
      answer = await api.askAi($state.snapshot(request));
      phase = 'done';
    } catch (e) {
      failure = String(e);
      phase = 'error';
    }
  }

  async function confirmAndSend() {
    confirmation.done = true;
    await send();
  }

  onMount(async () => {
    if (confirmation.done) return send();
    try {
      prompt = await api.askAiPreview($state.snapshot(request));
      phase = 'preview';
    } catch (e) {
      failure = String(e);
      phase = 'error';
    }
  });

  async function copy(text: string, index: number) {
    await navigator.clipboard.writeText(text);
    copied = index;
    setTimeout(() => (copied = undefined), 1500);
  }
</script>

<aside aria-label="Ask AI">
  <header>
    <h2>Ask AI</h2>
    <button class="small" onclick={onclose}>Close</button>
  </header>

  {#if phase === 'preview' && prompt}
    <p>
      This is exactly what will be sent to your provider. The SQL and the values are already masked
      by your capture settings. The API key goes in a header and is not shown. QueryTap asks once
      per run of the app.
    </p>
    <details open>
      <summary>Instructions</summary>
      <pre>{prompt.system}</pre>
    </details>
    <details open>
      <summary>{summary}</summary>
      <pre>{prompt.user}</pre>
    </details>
    {#if prompt.body}
      <details>
        <summary>Request body, byte for byte</summary>
        <pre>{prompt.body}</pre>
      </details>
    {/if}
    <div class="actions">
      <button onclick={confirmAndSend}>Send</button>
      <button onclick={onclose}>Cancel</button>
    </div>
  {:else if phase === 'loading'}
    <p class="muted" role="status">Waiting for the model...</p>
  {:else if phase === 'error'}
    <div class="error" role="alert">
      <p>{failure}</p>
      <p>
        <button
          class="small"
          onclick={() => {
            openSettings('askai');
            onclose();
          }}
        >
          Open Ask AI settings
        </button>
        {#if prompt || confirmation.done}
          <button class="small" onclick={send}>Try again</button>
        {/if}
      </p>
    </div>
  {:else}
    <div class="answer">
      {#each blocks as block, i (i)}
        {#if block.type === 'heading'}
          <h3>
            {#each block.inline as part, j (j)}{#if part.code}<code>
                  {part.text}
                </code>{:else if part.bold}<strong>
                  {part.text}
                </strong>{:else}{part.text}{/if}{/each}
          </h3>
        {:else if block.type === 'paragraph'}
          <p>
            {#each block.inline as part, j (j)}{#if part.code}<code>
                  {part.text}
                </code>{:else if part.bold}<strong>
                  {part.text}
                </strong>{:else}{part.text}{/if}{/each}
          </p>
        {:else if block.type === 'list'}
          <svelte:element this={block.ordered ? 'ol' : 'ul'}>
            {#each block.items as item, k (k)}
              <li>
                {#each item as part, j (j)}{#if part.code}<code>
                      {part.text}
                    </code>{:else if part.bold}<strong>
                      {part.text}
                    </strong>{:else}{part.text}{/if}{/each}
              </li>
            {/each}
          </svelte:element>
        {:else}
          <div class="code">
            <div class="bar">
              <span class="muted">{block.lang || 'code'}</span>
              <button class="small" onclick={() => copy(block.text, i)}>
                {copied === i ? 'Copied' : 'Copy'}<span class="sr-only">
                  {block.lang || 'code'}
                </span>
              </button>
            </div>
            <pre>{block.text}</pre>
          </div>
        {/if}
      {/each}
      <p class="muted note">AI answers can be wrong. Check a suggested change before you run it.</p>
    </div>
  {/if}
</aside>

<style>
  aside {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    z-index: 40;
    display: flex;
    flex-direction: column;
    gap: 12px;
    width: min(520px, 96vw);
    padding: 16px;
    overflow-y: auto;
    border-left: 1px solid var(--rule);
    background: var(--side);
    box-shadow: -8px 0 24px rgb(0 0 0 / 0.35);
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  h2,
  h3,
  p {
    margin: 0;
  }

  h3 {
    margin-top: 4px;
    font-size: 14px;
  }

  pre {
    margin: 6px 0 0;
    padding: 10px;
    overflow-x: auto;
    white-space: pre-wrap;
    font: 12px/1.5 var(--font-mono);
    background: var(--row);
    border: 1px solid var(--rule);
  }

  .answer {
    display: flex;
    flex-direction: column;
    gap: 10px;
    line-height: 1.5;
  }

  .answer ul,
  .answer ol {
    margin: 0;
    padding-left: 22px;
  }

  code {
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .code .bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .code pre {
    white-space: pre;
    margin-top: 4px;
  }

  .actions {
    display: flex;
    gap: 8px;
  }

  .error {
    padding: 10px;
    border: 1px solid var(--red);
    background: var(--red-bg);
  }

  .error p + p {
    margin-top: 8px;
  }

  .note {
    margin-top: 6px;
  }
</style>
