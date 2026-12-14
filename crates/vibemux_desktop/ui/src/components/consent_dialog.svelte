<script lang="ts">
  import { confirm_body } from '../lib/ask_copy';
  import type { DesktopAppStore } from '../lib/app_state.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();
</script>

{#if store.consent_prompt}
  {@const prompt = store.consent_prompt}
  <div class="modal_backdrop" role="presentation">
    <div class="modal_card" role="dialog" aria-modal="true" aria-labelledby="consent_title">
      <h2 id="consent_title" class="modal_title">Ask {prompt.label}?</h2>
      <p class="modal_body">
        {confirm_body(prompt.label, store.active_project?.name ?? 'this folder')}
      </p>
      <div class="modal_actions">
        <button
          type="button"
          class="btn_secondary"
          onclick={() => {
            store.consent_prompt = null;
          }}
        >
          Cancel
        </button>
        <button
          type="button"
          class="btn_primary"
          onclick={() => void store.confirm_and_send_ask()}
        >
          Send
        </button>
      </div>
    </div>
  </div>
{/if}

{#if store.discard_prompt}
  {@const prompt = store.discard_prompt}
  <div class="modal_backdrop" role="presentation">
    <div class="modal_card" role="dialog" aria-modal="true" aria-labelledby="discard_title">
      <h2 id="discard_title" class="modal_title">Discard current draft?</h2>
      <p class="modal_body">
        Opening a new chat clears the message you typed in the composer.
      </p>
      <div class="modal_actions">
        <button
          type="button"
          class="btn_secondary"
          onclick={() => {
            store.discard_prompt = null;
          }}
        >
          Keep editing
        </button>
        <button type="button" class="btn_primary" onclick={prompt.on_confirm}>
          Discard
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .modal_backdrop {
    position: fixed;
    inset: 0;
    background: rgba(20, 20, 19, 0.45);
    display: grid;
    place-items: center;
    padding: 24px;
    z-index: 70;
  }
  .modal_card {
    width: min(480px, 100%);
    padding: 22px;
    border: 1px solid var(--border);
    border-radius: var(--radius_card);
    background: var(--surface);
    box-shadow: 0 20px 48px rgba(0, 0, 0, 0.28);
  }
  .modal_title {
    margin: 0 0 8px;
    font-family: var(--font_display);
    font-size: var(--size_title);
    font-weight: 400;
  }
  .modal_body {
    margin: 0 0 18px;
    color: var(--muted_text);
    font-size: var(--size_small);
    line-height: 1.55;
  }
  .modal_actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .btn_secondary {
    padding: 7px 14px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: transparent;
  }
  .btn_primary {
    padding: 7px 14px;
    border: none;
    border-radius: 8px;
    background: var(--accent);
    color: var(--on_accent);
    font-weight: 600;
  }
</style>
