<script lang="ts">
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import { SHORTCUTS } from '../lib/key_bindings';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();
</script>

{#if store.shortcut_overlay_open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="modal_backdrop"
    onclick={(e) => {
      if (e.target === e.currentTarget) store.shortcut_overlay_open = false;
    }}
  >
    <div class="overlay_card" role="dialog" aria-modal="true" aria-label="Keyboard shortcuts">
      <h2 class="overlay_title">Keyboard shortcuts</h2>
      <dl class="shortcut_list">
        {#each SHORTCUTS as item (item.keys)}
          <dt>{item.label}</dt>
          <dd><kbd>{item.keys}</kbd></dd>
        {/each}
      </dl>
    </div>
  </div>
{/if}

<style>
  .modal_backdrop {
    position: fixed;
    inset: 0;
    background: rgba(20, 20, 19, 0.42);
    display: grid;
    place-items: center;
    padding: 20px;
    z-index: 80;
  }
  .overlay_card {
    width: min(400px, 100%);
    padding: 20px 22px;
    border: 1px solid var(--border);
    border-radius: var(--radius_card);
    background: var(--surface);
    box-shadow: 0 20px 48px rgba(0, 0, 0, 0.28);
  }
  .overlay_title {
    margin: 0 0 12px;
    font-family: var(--font_display);
    font-size: var(--size_title);
    font-weight: 400;
  }
  .shortcut_list {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 8px 16px;
    margin: 0;
    font-size: var(--size_small);
  }
  .shortcut_list dd {
    margin: 0;
  }
  kbd {
    font-family: var(--font_code);
    font-size: var(--size_micro);
    padding: 2px 6px;
    border: 1px solid var(--border);
    border-radius: 5px;
    background: var(--bg);
  }
</style>
