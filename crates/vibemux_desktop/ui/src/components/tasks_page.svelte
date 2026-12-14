<script lang="ts">
  import { RefreshCw } from '@lucide/svelte';
  import { ASK_COPY } from '../lib/ask_copy';
  import type { DesktopAppStore, TaskFilter } from '../lib/app_state.svelte';
  import { local_clock, relative_time } from '../lib/format_text';
  import type { TaskView } from '../lib/ui_contract';
  import TaskPanel from './task_panel.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();
  let panel_width = $state(420);
  let resizing = $state(false);

  function matches_filter(task: TaskView, filter: TaskFilter): boolean {
    const s = task.state.toLowerCase();
    if (filter === 'all') return true;
    if (filter === 'running') return s === 'running' || s === 'preparing' || s === 'admitted';
    if (filter === 'blocked') return s === 'blocked' || s === 'failed' || s === 'stale';
    return s === 'succeeded' || s === 'cancelled' || s === 'done';
  }

  const filtered_tasks = $derived(
    (store.snapshot?.tasks ?? []).filter((task) => matches_filter(task, store.task_filter)),
  );

  const selected_task = $derived(
    (store.snapshot?.tasks ?? []).find((task) => task.task_id === store.selected_task_id) ?? null,
  );

  function on_pointer_move(event: PointerEvent): void {
    if (!resizing || typeof window === 'undefined') return;
    const max_width = Math.max(360, Math.floor(window.innerWidth * 0.5));
    const next = Math.min(max_width, Math.max(360, window.innerWidth - event.clientX));
    panel_width = next;
  }

  function stop_resize(): void {
    resizing = false;
  }
</script>

<svelte:window onpointermove={on_pointer_move} onpointerup={stop_resize} />

<section class="tasks_layout">
  <div class="tasks_main">
    <div class="tasks_toolbar">
      <div class="filter_group" role="group" aria-label="Task filters">
        {#each (['all', 'running', 'blocked', 'done'] as const) as item}
          <button
            type="button"
            class="filter_btn"
            class:active={store.task_filter === item}
            onclick={() => {
              store.task_filter = item;
            }}
          >
            {item}
          </button>
        {/each}
      </div>

      <div class="toolbar_right">
        {#if store.is_demo}
          <span class="demo_pill">DEMO</span>
        {/if}
        {#if store.snapshot?.observed_at}
          <span class="freshness">Updated {local_clock(store.snapshot.observed_at)}</span>
        {/if}
        <button
          type="button"
          class="refresh_btn"
          onclick={() => void store.submit_supervisor_action({ action: 'refresh' })}
        >
          <RefreshCw size={13} />
          <span>Refresh</span>
        </button>
      </div>
    </div>

    {#if store.snapshot?.connection.code === 'control_unsupported_version'}
      <div class="notice_card">{ASK_COPY.tasks_old_daemon_note}</div>
    {:else if store.snapshot?.connection.code === 'daemon_not_running'}
      <div class="notice_card">
        VibeMux is stopped for this folder. Start it from the sidebar or Settings.
      </div>
    {/if}

    {#if filtered_tasks.length === 0}
      <div class="empty_tasks">No tasks match this filter yet.</div>
    {:else}
      <div class="task_list">
        {#each filtered_tasks as task (task.task_id)}
          <button
            type="button"
            class="task_row"
            class:selected={task.task_id === store.selected_task_id}
            onclick={() => {
              store.selected_task_id = task.task_id;
              void store.submit_supervisor_action({ action: 'load_task', task_id: task.task_id });
            }}
          >
            <span class="task_dot" data-state={task.state}></span>
            <div class="task_info">
              <div class="task_title">{task.title}</div>
              <div class="task_sub">{task.executor || 'Supervisor'} · {task.state}</div>
            </div>
            <span class="task_age">{relative_time(task.latest_update)}</span>
          </button>
        {/each}
      </div>
    {/if}

    {#if store.snapshot?.next_cursor}
      <div class="load_more_row">
        <button
          type="button"
          class="load_more_btn"
          onclick={() =>
            store.snapshot?.next_cursor &&
            void store.submit_supervisor_action({
              action: 'load_more_tasks',
              cursor: store.snapshot.next_cursor,
            })}
        >
          Load more
        </button>
      </div>
    {/if}
  </div>

  {#if selected_task}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div
      class="resize_handle"
      role="separator"
      aria-orientation="vertical"
      onpointerdown={() => {
        resizing = true;
      }}
    ></div>
    <div class="panel_container" style={`width:${panel_width}px`}>
      <TaskPanel
        {store}
        task={selected_task}
        on_close={() => {
          store.selected_task_id = null;
        }}
      />
    </div>
  {/if}
</section>

<style>
  .tasks_layout {
    flex: 1;
    display: flex;
    min-height: 0;
  }
  .tasks_main {
    flex: 1;
    min-width: 0;
    overflow-y: auto;
    padding: 18px 22px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .tasks_toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }
  .filter_group {
    display: inline-flex;
    gap: 4px;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: var(--radius_pill);
    background: var(--surface);
  }
  .filter_btn {
    padding: 4px 11px;
    border: none;
    border-radius: var(--radius_pill);
    background: transparent;
    color: var(--muted_text);
    font-size: var(--size_micro);
    font-weight: 600;
    text-transform: capitalize;
  }
  .filter_btn.active {
    background: var(--surface_alt);
    color: var(--text_primary);
  }
  .toolbar_right {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .demo_pill {
    padding: 2px 7px;
    border-radius: var(--radius_pill);
    background: var(--warning_tint);
    color: var(--warning_text);
    font-family: var(--font_code);
    font-size: 10px;
    font-weight: 700;
  }
  .freshness {
    font-size: var(--size_micro);
    color: var(--muted_text);
  }
  .refresh_btn,
  .load_more_btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 5px 10px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface);
    font-size: var(--size_micro);
  }
  .notice_card,
  .empty_tasks {
    padding: 14px 16px;
    border: 1px solid var(--border);
    border-radius: var(--radius_card);
    background: var(--surface);
    color: var(--muted_text);
    font-size: var(--size_small);
  }
  .task_list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .task_row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 14px;
    border: 1px solid var(--border);
    border-radius: 12px;
    background: var(--surface);
    text-align: left;
  }
  .task_row:hover,
  .task_row.selected {
    background: var(--surface_alt);
  }
  .task_dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--muted_text);
    flex-shrink: 0;
  }
  .task_dot[data-state='running'] {
    background: var(--accent);
  }
  .task_dot[data-state='succeeded'] {
    background: var(--success);
  }
  .task_dot[data-state='failed'],
  .task_dot[data-state='blocked'] {
    background: var(--danger);
  }
  .task_info {
    flex: 1;
    min-width: 0;
  }
  .task_title {
    font-weight: 600;
    font-size: var(--size_small);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .task_sub {
    font-size: var(--size_micro);
    color: var(--muted_text);
  }
  .task_age {
    font-size: var(--size_micro);
    color: var(--muted_text);
  }
  .resize_handle {
    width: 5px;
    cursor: col-resize;
    background: var(--border);
  }
  .panel_container {
    min-width: 360px;
    max-width: 50vw;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
</style>
