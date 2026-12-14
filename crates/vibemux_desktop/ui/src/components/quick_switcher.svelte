<script lang="ts">
  import type { DesktopAppStore } from '../lib/app_state.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();
  let selected_index = $state(0);

  $effect(() => {
    void store.switcher_results;
    selected_index = 0;
  });

  function handle_keydown(event: KeyboardEvent): void {
    if (event.isComposing) return;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      if (store.switcher_results.length > 0) {
        selected_index = (selected_index + 1) % store.switcher_results.length;
      }
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      if (store.switcher_results.length > 0) {
        selected_index =
          (selected_index - 1 + store.switcher_results.length) % store.switcher_results.length;
      }
    } else if (event.key === 'Enter') {
      event.preventDefault();
      const chosen = store.switcher_results[selected_index];
      if (chosen) {
        void store.activate_search_entry(chosen);
      }
    }
  }
</script>

{#if store.switcher_open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="modal_backdrop"
    onclick={(e) => {
      if (e.target === e.currentTarget) store.switcher_open = false;
    }}
  >
    <div class="switcher_card" role="dialog" aria-modal="true" aria-label="Quick switcher">
      <!-- svelte-ignore a11y_autofocus -->
      <input
        type="text"
        class="switcher_input"
        placeholder="Jump to a task, project, Ask, or action…"
        autofocus
        value={store.switcher_query}
        oninput={(e) => void store.search_switcher((e.currentTarget as HTMLInputElement).value)}
        onkeydown={handle_keydown}
      />

      <div class="switcher_list" role="listbox">
        {#if store.switcher_results.length === 0}
          <div class="empty_row">No matching entries.</div>
        {:else}
          {#each store.switcher_results as entry, index (`${entry.kind}_${entry.target}_${index}`)}
            <button
              type="button"
              role="option"
              aria-selected={index === selected_index}
              class="result_row"
              class:selected={index === selected_index}
              onclick={() => void store.activate_search_entry(entry)}
            >
              <span class="kind_tag">{entry.kind}</span>
              <span class="result_label">{entry.label}</span>
              <span class="result_detail">{entry.detail}</span>
            </button>
          {/each}
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .modal_backdrop {
    position: fixed;
    inset: 0;
    background: rgba(20, 20, 19, 0.42);
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: 12vh 20px 20px;
    z-index: 80;
  }
  .switcher_card {
    width: min(560px, 100%);
    border: 1px solid var(--border);
    border-radius: var(--radius_card);
    background: var(--surface);
    box-shadow: 0 24px 56px rgba(0, 0, 0, 0.28);
    overflow: hidden;
  }
  .switcher_input {
    width: 100%;
    padding: 14px 16px;
    border: none;
    border-bottom: 1px solid var(--border);
    background: transparent;
    color: var(--text_primary);
    font-size: var(--size_body);
    outline: none;
  }
  .switcher_list {
    display: flex;
    flex-direction: column;
    padding: 6px;
    max-height: 360px;
    overflow-y: auto;
  }
  .result_row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    border: none;
    border-radius: 8px;
    background: transparent;
    text-align: left;
  }
  .result_row:hover,
  .result_row.selected {
    background: var(--surface_alt);
  }
  .kind_tag {
    padding: 2px 6px;
    border-radius: 5px;
    background: var(--bg);
    color: var(--muted_text);
    font-family: var(--font_code);
    font-size: 10px;
    text-transform: uppercase;
  }
  .result_label {
    font-size: var(--size_small);
    font-weight: 600;
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .result_detail {
    font-size: var(--size_micro);
    color: var(--muted_text);
    max-width: 180px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .empty_row {
    padding: 16px;
    text-align: center;
    color: var(--muted_text);
    font-size: var(--size_small);
  }
</style>
