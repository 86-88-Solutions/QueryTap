<script lang="ts" generics="T">
  import type { Snippet } from 'svelte';

  let {
    items,
    rowHeight,
    key,
    row,
    onscroll,
    onend,
  }: {
    items: T[];
    rowHeight: number;
    key: (item: T) => number | string;
    row: Snippet<[T]>;
    onscroll?: (top: number) => void;
    onend?: () => void;
  } = $props();

  const OVERSCAN = 10;
  let scrollTop = $state(0);
  let height = $state(0);

  const start = $derived(Math.max(0, Math.floor(scrollTop / rowHeight) - OVERSCAN));
  const end = $derived(
    Math.min(items.length, Math.ceil((scrollTop + height) / rowHeight) + OVERSCAN),
  );

  function scrolled(event: Event) {
    scrollTop = (event.currentTarget as HTMLElement).scrollTop;
    onscroll?.(scrollTop);
    if (scrollTop + height >= (items.length - OVERSCAN * 5) * rowHeight) onend?.();
  }
</script>

<div class="viewport" bind:clientHeight={height} onscroll={scrolled}>
  <div class="track" style:height="{items.length * rowHeight}px">
    <div style:transform="translateY({start * rowHeight}px)">
      {#each items.slice(start, end) as item (key(item))}
        {@render row(item)}
      {/each}
    </div>
  </div>
</div>

<style>
  .viewport {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .track {
    position: relative;
  }
</style>
