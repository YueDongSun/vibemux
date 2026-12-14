<script lang="ts">
  import { ChevronDown } from '@lucide/svelte';
  import type { AskTarget } from '../lib/ui_contract';

  interface Props {
    targets: AskTarget[];
    selected: string;
    on_select: (harness: string) => void;
  }
  let { targets, selected, on_select }: Props = $props();
  let open = $state(false);

  const active_label = $derived(
    targets.find((t) => t.harness === selected)?.label ??
      (selected === 'codex' ? 'Codex' : 'Claude Code'),
  );
</script>

<div class="target_wrap">
  <button
    type="button"
    class="target_chip"
    aria-haspopup="listbox"
    aria-expanded={open}
    onclick={() => {
      open = !open;
    }}
  >
    <span>{active_label}</span>
    <ChevronDown size={13} />
  </button>

  {#if open}
    <div class="target_menu" role="listbox">
      {#if targets.length === 0}
        <div class="target_item disabled">
          <span class="target_name">Claude Code</span>
          <span class="target_reason">Open a project folder first</span>
        </div>
      {:else}
        {#each targets as target (target.harness)}
          <button
            type="button"
            class="target_item"
            class:selected={target.harness === selected}
            class:disabled={!target.available}
            disabled={!target.available}
            onclick={() => {
              on_select(target.harness);
              open = false;
            }}
          >
            <span class="target_name">{target.label}</span>
            {#if target.reason}
              <span class="target_reason">{target.reason}</span>
            {/if}
          </button>
        {/each}
      {/if}
    </div>
  {/if}
</div>

<style>
  .target_wrap {
    position: relative;
  }
  .target_chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 5px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius_pill);
    background: var(--bg);
    color: var(--text_primary);
    font-size: var(--size_small);
    font-weight: 500;
  }
  .target_chip:hover {
    background: var(--surface_alt);
  }
  .target_menu {
    position: absolute;
    bottom: calc(100% + 6px);
    left: 0;
    min-width: 260px;
    padding: 6px;
    border: 1px solid var(--border);
    border-radius: 12px;
    background: var(--surface);
    box-shadow: 0 12px 28px rgba(0, 0, 0, 0.16);
    display: flex;
    flex-direction: column;
    gap: 2px;
    z-index: 40;
  }
  .target_item {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    padding: 7px 9px;
    border: none;
    border-radius: 8px;
    background: transparent;
    text-align: left;
  }
  .target_item:hover:not(:disabled),
  .target_item.selected {
    background: var(--surface_alt);
  }
  .target_item.disabled {
    opacity: 0.6;
    cursor: not-allowed;
  }
  .target_name {
    font-size: var(--size_small);
    font-weight: 600;
    color: var(--text_primary);
  }
  .target_reason {
    font-size: var(--size_micro);
    color: var(--muted_text);
  }
</style>
