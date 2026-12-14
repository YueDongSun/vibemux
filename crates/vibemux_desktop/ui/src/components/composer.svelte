<script lang="ts">
  import { ArrowUp } from '@lucide/svelte';
  import { ASK_COPY } from '../lib/ask_copy';
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import { composer_key } from '../lib/key_bindings';
  import TargetChip from './target_chip.svelte';

  interface Props {
    store: DesktopAppStore;
    placeholder?: string;
    caption?: string;
  }
  let {
    store,
    placeholder = 'How can I help today?',
    caption = ASK_COPY.composer_caption,
  }: Props = $props();

  const can_send = $derived(
    Boolean(store.active_project_key) && store.composer_draft.trim().length > 0,
  );

  function handle_keydown(event: KeyboardEvent): void {
    const action = composer_key({
      key: event.key,
      ctrlKey: event.ctrlKey,
      shiftKey: event.shiftKey,
      isComposing: event.isComposing,
    });
    if (action === 'send') {
      event.preventDefault();
      if (can_send) {
        void store.send_ask();
      }
    }
  }
</script>

<div class="composer_wrap">
  <div class="composer_box">
    <textarea
      class="composer_input"
      rows="3"
      {placeholder}
      bind:value={store.composer_draft}
      onkeydown={handle_keydown}
    ></textarea>
    <div class="composer_footer">
      <TargetChip
        targets={store.ask_targets_data?.targets ?? []}
        selected={store.selected_harness}
        on_select={(harness) => {
          store.selected_harness = harness;
        }}
      />
      <button
        type="button"
        class="send_btn"
        aria-label="Send"
        disabled={!can_send}
        onclick={() => void store.send_ask()}
      >
        <ArrowUp size={16} />
      </button>
    </div>
  </div>
  {#if caption}
    <p class="composer_caption">{caption}</p>
  {/if}
</div>

<style>
  .composer_wrap {
    width: 100%;
    max-width: 760px;
    margin: 0 auto;
  }
  .composer_box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: 20px;
    background: var(--surface);
    box-shadow: 0 8px 24px rgba(20, 20, 19, 0.08);
  }
  .composer_input {
    width: 100%;
    border: none;
    background: transparent;
    color: var(--text_primary);
    font-family: var(--font_ui);
    font-size: var(--size_body);
    line-height: 1.5;
    resize: none;
    outline: none;
  }
  .composer_input::placeholder {
    color: var(--muted_text);
  }
  .composer_footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }
  .send_btn {
    width: 34px;
    height: 34px;
    border: none;
    border-radius: 50%;
    background: var(--accent);
    color: var(--on_accent);
    display: grid;
    place-items: center;
    transition: opacity 0.15s;
  }
  .send_btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
  .composer_caption {
    margin: 8px 4px 0;
    color: var(--muted_text);
    font-size: var(--size_micro);
    text-align: center;
  }
</style>
