<script lang="ts">
  import { ASK_COPY } from '../lib/ask_copy';
  import type { DesktopAppStore } from '../lib/app_state.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();
</script>

<div class="setup_card">
  <h2 class="setup_title">{ASK_COPY.setup_title}</h2>
  <p class="setup_body">{ASK_COPY.setup_body}</p>
  <div class="setup_actions">
    <button
      type="button"
      class="accent_btn"
      disabled={store.ask_setup_running}
      onclick={() => void store.run_ask_setup()}
    >
      {store.ask_setup_running ? ASK_COPY.setup_running : ASK_COPY.setup_button}
    </button>
    {#if store.active_project_key}
      <button
        type="button"
        class="quiet_btn"
        onclick={() => store.active_project_key && void store.refresh_ask_targets(store.active_project_key)}
      >
        Check again
      </button>
    {/if}
  </div>
</div>

<style>
  .setup_card {
    width: 100%;
    max-width: 760px;
    margin: 0 auto 16px;
    padding: 18px 20px;
    border: 1px solid var(--border);
    border-radius: var(--radius_card);
    background: var(--surface);
  }
  .setup_title {
    margin: 0 0 6px;
    font-family: var(--font_display);
    font-size: var(--size_title);
    font-weight: 400;
  }
  .setup_body {
    margin: 0 0 14px;
    color: var(--muted_text);
    font-size: var(--size_small);
    line-height: 1.55;
  }
  .setup_actions {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .accent_btn {
    padding: 7px 14px;
    border: none;
    border-radius: 8px;
    background: var(--accent);
    color: var(--on_accent);
    font-size: var(--size_small);
    font-weight: 600;
  }
  .accent_btn:disabled {
    opacity: 0.6;
  }
  .quiet_btn {
    padding: 7px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: transparent;
    color: var(--text_primary);
    font-size: var(--size_small);
  }
</style>
