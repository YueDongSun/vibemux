<script lang="ts">
  import { ASK_COPY } from '../lib/ask_copy';
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import Composer from './composer.svelte';
  import ReplyBody from './reply_body.svelte';
  import SetupCard from './setup_card.svelte';
  import SparkMark from './spark_mark.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();

  const availability_note = $derived.by(() => {
    const targets = store.ask_targets_data;
    if (!targets) return null;
    if (targets.code === 'control_unsupported_version') {
      return ASK_COPY.old_daemon_note;
    }
    if (targets.code && !targets.setup_offered) {
      return `Ask is unavailable in this folder (${targets.code}).`;
    }
    return null;
  });
</script>

<section class="chat_screen">
  <div class="chat_scroll">
    <div class="chat_column">
      {#if store.ask_targets_data?.setup_offered}
        <SetupCard {store} />
      {/if}

      {#if availability_note}
        <div class="availability_banner">
          <span>{availability_note}</span>
          {#if store.active_project_key}
            <button
              type="button"
              class="quiet_link"
              onclick={() =>
                store.active_project_key && void store.refresh_ask_targets(store.active_project_key)}
            >
              Check again
            </button>
          {/if}
        </div>
      {/if}

      {#each store.active_asks as entry (entry.ask_id)}
        <article class="ask_card" class:highlighted={store.active_ask_id === entry.ask_id}>
          <div class="user_bubble">
            <div class="user_meta">You asked {entry.label} · read-only</div>
            <div class="user_text">{entry.prompt}</div>
          </div>

          <div class="assistant_block">
            <div class="assistant_header">
              <SparkMark
                size={22}
                spin={!entry.status.end && entry.status.phase !== 'finished'}
              />
              <span class="harness_line">{entry.label} · read-only · one turn</span>
              {#if !entry.status.end && entry.status.phase !== 'cancelling'}
                <button
                  type="button"
                  class="cancel_btn"
                  onclick={() => void store.cancel_ask(entry.ask_id)}
                >
                  Cancel
                </button>
              {/if}
            </div>

            {#if entry.reply?.reply}
              <ReplyBody {store} markdown={entry.reply.reply} />
            {:else if !entry.status.end}
              <p class="working_note">
                {entry.status.phase === 'submitting'
                  ? `Sending to ${entry.label}…`
                  : entry.status.phase === 'cancelling'
                    ? 'Cancelling…'
                    : `${entry.label} is working…`}
              </p>
            {/if}

            {#if entry.status.truncated || entry.reply?.truncated}
              <p class="cut_note">The reply was truncated at the daemon buffer limit.</p>
            {/if}

            {#if entry.status.end === 'completed'}
              <div class="end_badge end_ok">Completed</div>
            {:else if entry.status.end === 'unverified'}
              <div class="end_badge end_warn">{ASK_COPY.unverified_end}</div>
            {:else if entry.status.end === 'cancelled'}
              <div class="end_badge end_muted">{ASK_COPY.cancelled_end}</div>
            {:else if entry.status.end === 'failed'}
              <div class="end_badge end_err">
                Failed: <code>{entry.status.end_code ?? 'dispatch_failed'}</code>
              </div>
            {/if}
          </div>
        </article>
      {/each}

      {#if store.active_asks.length > 0}
        <p class="memory_note">{ASK_COPY.replies_memory_note}</p>
      {/if}
    </div>
  </div>

  <div class="chat_composer_dock">
    <Composer {store} placeholder="Reply…" />
  </div>
</section>

<style>
  .chat_screen {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .chat_scroll {
    flex: 1;
    overflow-y: auto;
    padding: 24px 24px 12px;
  }
  .chat_column {
    width: 100%;
    max-width: 760px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }
  .availability_banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 14px;
    border-radius: 10px;
    background: var(--warning_tint);
    color: var(--warning_text);
    font-size: var(--size_small);
  }
  .quiet_link {
    border: 1px solid currentColor;
    border-radius: 6px;
    padding: 3px 9px;
    background: transparent;
    font-size: var(--size_micro);
  }
  .ask_card {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .user_bubble {
    align-self: flex-end;
    max-width: 85%;
    padding: 12px 16px;
    border-radius: 16px;
    background: var(--surface_alt);
    border: 1px solid var(--border);
  }
  .user_meta {
    font-size: var(--size_micro);
    color: var(--muted_text);
    margin-bottom: 4px;
  }
  .user_text {
    white-space: pre-wrap;
    line-height: 1.5;
  }
  .assistant_block {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 4px 2px;
  }
  .assistant_header {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .harness_line {
    font-size: var(--size_small);
    color: var(--muted_text);
    font-weight: 500;
  }
  .cancel_btn {
    margin-left: auto;
    padding: 4px 10px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface);
    font-size: var(--size_micro);
  }
  .working_note,
  .cut_note,
  .memory_note {
    margin: 0;
    color: var(--muted_text);
    font-size: var(--size_small);
  }
  .memory_note {
    text-align: center;
    padding-bottom: 8px;
  }
  .end_badge {
    align-self: flex-start;
    padding: 3px 9px;
    border-radius: var(--radius_pill);
    font-size: var(--size_micro);
    font-weight: 600;
  }
  .end_ok {
    background: var(--success_tint);
    color: var(--success_text);
  }
  .end_warn {
    background: var(--warning_tint);
    color: var(--warning_text);
  }
  .end_err {
    background: var(--danger_tint);
    color: var(--danger_text);
  }
  .end_muted {
    background: var(--surface_alt);
    color: var(--muted_text);
  }
  .chat_composer_dock {
    padding: 12px 24px 18px;
    border-top: 1px solid var(--border);
    background: var(--bg);
  }
</style>
