<script lang="ts">
  import { Check, Copy, ExternalLink, X } from '@lucide/svelte';
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import { local_clock, short_id } from '../lib/format_text';
  import type { TaskView } from '../lib/ui_contract';
  import RunDetails from './run_details.svelte';

  interface Props {
    store: DesktopAppStore;
    task: TaskView;
    standalone?: boolean;
    on_close?: () => void;
  }
  let { store, task, standalone = false, on_close }: Props = $props();

  type PanelTab = 'overview' | 'activity' | 'artifacts' | 'terminal';
  let tab = $state<PanelTab>('overview');
  let copied_id = $state(false);

  function copy_task_id(): void {
    if (typeof navigator === 'undefined' || !navigator.clipboard) return;
    void navigator.clipboard.writeText(task.task_id).then(() => {
      copied_id = true;
      setTimeout(() => {
        copied_id = false;
      }, 1500);
    });
  }
</script>

<div class="task_panel">
  <header class="panel_header">
    <div class="panel_title_group">
      <h2 class="panel_title">{task.title}</h2>
      <div class="panel_meta">
        <code>{short_id(task.task_id)}</code>
        <button type="button" class="copy_pill" onclick={copy_task_id}>
          {#if copied_id}<Check size={11} /> Copied{:else}<Copy size={11} /> Copy ID{/if}
        </button>
        <span class="state_badge">{task.state}</span>
      </div>
    </div>
    <div class="panel_header_actions">
      {#if !standalone}
        <button
          type="button"
          class="quiet_btn"
          title="Open in window"
          onclick={() => void store.open_task_window(task.task_id)}
        >
          <ExternalLink size={13} />
          <span>Open in window</span>
        </button>
        {#if on_close}
          <button type="button" class="close_btn" aria-label="Close panel" onclick={on_close}>
            <X size={15} />
          </button>
        {/if}
      {/if}
    </div>
  </header>

  <div class="tab_row" role="tablist">
    {#each (['overview', 'activity', 'artifacts', 'terminal'] as const) as item}
      <button
        type="button"
        role="tab"
        class="tab_btn"
        class:active={tab === item}
        aria-selected={tab === item}
        onclick={() => {
          tab = item;
        }}
      >
        {item}
      </button>
    {/each}
  </div>

  <div class="panel_body">
    {#if tab === 'overview'}
      {#if task.runs.length === 0}
        <p class="empty_note">No runs recorded for this task yet.</p>
      {:else}
        <div class="stack">
          {#each task.runs as run (run.run_id)}
            <RunDetails {run} />
          {/each}
        </div>
      {/if}
      {#if task.has_more_runs}
        <p class="trunc_note">Older runs are omitted from the bounded snapshot.</p>
      {/if}
    {:else if tab === 'activity'}
      {#if task.recent_events.length === 0}
        <p class="empty_note">No recent events.</p>
      {:else}
        <ul class="event_list">
          {#each task.recent_events as event (event.event_id)}
            <li class="event_row">
              <div class="event_head">
                <code class="event_seq">#{event.sequence}</code>
                <span class="event_kind">{event.kind}</span>
                <span class="event_time">{local_clock(event.occurred_at)}</span>
              </div>
              <div class="event_summary">{event.summary}</div>
            </li>
          {/each}
        </ul>
      {/if}
    {:else if tab === 'artifacts'}
      {@const all_artifacts = task.runs.flatMap((run) => run.artifacts)}
      {#if all_artifacts.length === 0}
        <p class="empty_note">No artifacts recorded.</p>
      {:else}
        <ul class="artifact_list">
          {#each all_artifacts as artifact (artifact.artifact_id)}
            <li class="artifact_row">
              <div>
                <strong>{artifact.name}</strong>
                <span class="muted"> · {artifact.kind} · {artifact.state}</span>
              </div>
              {#if artifact.sha256}
                <code class="digest">{short_id(artifact.sha256)}</code>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    {:else}
      {#if task.runs.length === 0}
        <p class="empty_note">No runs available for terminal observation.</p>
      {:else}
        <div class="stack">
          {#each task.runs as run (run.run_id)}
            <div class="term_card">
              <div class="term_head">
                <span>{run.harness} · {run.role}</span>
                <code>{run.terminal.status || 'unlinked'}</code>
              </div>
              <div class="term_actions">
                <button
                  type="button"
                  class="quiet_btn"
                  onclick={() =>
                    void store.submit_supervisor_action({
                      action: 'inspect_terminal',
                      task_id: task.task_id,
                      run_id: run.run_id,
                    })}
                >
                  Inspect
                </button>
                {#if run.terminal.binding_id}
                  <button
                    type="button"
                    class="quiet_btn"
                    onclick={() =>
                      run.terminal.binding_id &&
                      void store.submit_supervisor_action({
                        action: 'focus_terminal',
                        binding_id: run.terminal.binding_id,
                      })}
                  >
                    Focus
                  </button>
                  <button
                    type="button"
                    class="quiet_btn"
                    onclick={() =>
                      run.terminal.binding_id &&
                      void store.submit_supervisor_action({
                        action: 'unlink_terminal',
                        binding_id: run.terminal.binding_id,
                      })}
                  >
                    Unlink
                  </button>
                {/if}
              </div>
              {#if run.terminal.candidates.length > 0}
                <div class="candidates">
                  {#each run.terminal.candidates as cand (`${cand.instance_id}_${cand.pane_id}`)}
                    <div class="cand_row">
                      <span>{cand.display_name}</span>
                      <button
                        type="button"
                        class="quiet_btn"
                        onclick={() =>
                          void store.submit_supervisor_action({
                            action: 'link_terminal',
                            task_id: task.task_id,
                            run_id: run.run_id,
                            plugin_id: cand.plugin_id,
                            pane_id: cand.pane_id,
                            instance_id: cand.instance_id,
                          })}
                      >
                        Link
                      </button>
                    </div>
                  {/each}
                </div>
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    {/if}
  </div>
</div>

<style>
  .task_panel {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    background: var(--surface);
  }
  .panel_header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 16px;
    border-bottom: 1px solid var(--border);
  }
  .panel_title_group {
    min-width: 0;
  }
  .panel_title {
    margin: 0 0 6px;
    font-size: var(--size_body);
    font-weight: 600;
  }
  .panel_meta {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .panel_meta code {
    font-family: var(--font_code);
    font-size: var(--size_micro);
    color: var(--muted_text);
  }
  .copy_pill,
  .quiet_btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    font-size: var(--size_micro);
  }
  .state_badge {
    padding: 2px 7px;
    border-radius: var(--radius_pill);
    background: var(--surface_alt);
    font-size: var(--size_micro);
    font-weight: 600;
  }
  .panel_header_actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .close_btn {
    border: none;
    background: transparent;
    color: var(--muted_text);
    padding: 4px;
    display: grid;
    place-items: center;
  }
  .tab_row {
    display: flex;
    gap: 4px;
    padding: 8px 16px;
    border-bottom: 1px solid var(--border);
  }
  .tab_btn {
    padding: 5px 10px;
    border: 1px solid transparent;
    border-radius: 7px;
    background: transparent;
    color: var(--muted_text);
    font-size: var(--size_micro);
    font-weight: 600;
    text-transform: capitalize;
  }
  .tab_btn.active {
    border-color: var(--border);
    background: var(--bg);
    color: var(--text_primary);
  }
  .panel_body {
    flex: 1;
    overflow-y: auto;
    padding: 14px 16px;
  }
  .stack,
  .event_list,
  .artifact_list {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .event_row,
  .artifact_row,
  .term_card {
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg);
  }
  .event_head,
  .term_head,
  .cand_row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .event_head {
    margin-bottom: 4px;
    font-size: var(--size_micro);
  }
  .event_seq,
  .digest {
    font-family: var(--font_code);
    color: var(--muted_text);
  }
  .event_time {
    margin-left: auto;
    color: var(--muted_text);
  }
  .event_summary {
    font-size: var(--size_small);
  }
  .term_actions {
    display: flex;
    gap: 6px;
    margin-top: 8px;
  }
  .candidates {
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .empty_note,
  .trunc_note,
  .muted {
    color: var(--muted_text);
    font-size: var(--size_small);
  }
</style>
