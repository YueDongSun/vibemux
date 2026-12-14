<script lang="ts">
  import { X } from '@lucide/svelte';
  import type { DesktopAppStore } from '../lib/app_state.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();
</script>

{#if store.toasts.length > 0}
  <div class="toast_stack" aria-live="polite" aria-label="Notifications">
    {#each store.toasts as toast (toast.id)}
      <div class="toast_card" role="status">
        <div class="toast_header">
          <code class="toast_code">{toast.code}</code>
          <button
            type="button"
            class="toast_close"
            aria-label="Dismiss"
            onclick={() => store.dismiss_toast(toast.id)}
          >
            <X size={13} />
          </button>
        </div>
        <div class="toast_message">{toast.message}</div>
      </div>
    {/each}
  </div>
{/if}

<style>
  .toast_stack {
    position: fixed;
    right: 18px;
    bottom: 18px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: min(360px, calc(100vw - 36px));
    z-index: 60;
  }
  .toast_card {
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius_card);
    background: var(--surface);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.16);
  }
  .toast_header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 4px;
  }
  .toast_code {
    font-family: var(--font_code);
    font-size: var(--size_micro);
    color: var(--danger_text);
    background: var(--danger_tint);
    padding: 1px 6px;
    border-radius: 6px;
  }
  .toast_close {
    border: none;
    background: transparent;
    color: var(--muted_text);
    padding: 2px;
    display: grid;
    place-items: center;
  }
  .toast_message {
    font-size: var(--size_small);
    color: var(--text_primary);
    line-height: 1.4;
  }
</style>
