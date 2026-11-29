<script lang="ts">
  import type { freshness, task_status } from '../api_client';
  import { display_task_title } from '../presentation_policy';
  import Icon from './icon.svelte';

  let {
    tasks,
    selected_id,
    freshness: data_freshness,
    on_select,
  }: {
    tasks: task_status[];
    selected_id: string | null;
    freshness: freshness | null;
    on_select: (task_id: string) => void;
  } = $props();

  type filter_id = 'all' | 'active' | 'blocked' | 'done' | 'failed';
  let active_filter = $state<filter_id>('all');
  let search_query = $state('');

  const filters: Array<{ id: filter_id; label: string }> = [
    { id: 'all', label: 'All' },
    { id: 'active', label: 'Active' },
    { id: 'blocked', label: 'Needs input' },
    { id: 'done', label: 'Done' },
    { id: 'failed', label: 'Failed' },
  ];

  function matches_filter(task: task_status, filter: filter_id): boolean {
    switch (filter) {
      case 'all':
        return true;
      case 'active':
        return task.state === 'running' || task.state === 'in_progress' || task.state === 'open';
      case 'blocked':
        return task.state === 'blocked' || task.state === 'input_required';
      case 'done':
        return task.state === 'done' || task.state === 'succeeded' || task.state === 'completed';
      case 'failed':
        return task.state === 'failed' || task.state === 'cancelled';
    }
  }

  function count_for(filter: filter_id): number {
    if (filter === 'all') return tasks.length;
    return tasks.filter((task) => matches_filter(task, filter)).length;
  }

  const filtered_tasks = $derived.by(() => {
    const query = search_query.trim().toLowerCase();
    return tasks.filter((task) => {
      if (!matches_filter(task, active_filter)) return false;
      if (!query) return true;
      const title = display_task_title(task.task_id, task.title, data_freshness?.stale ?? false).toLowerCase();
      return title.includes(query) || task.task_id.toLowerCase().includes(query) || task.state.toLowerCase().includes(query);
    });
  });
</script>

<section class="panel task_panel" aria-labelledby="task_list_heading">
  <div class="panel_heading">
    <div>
      <p class="eyebrow">Workspace</p>
      <h2 id="task_list_heading">Tasks</h2>
    </div>
    <span class="count_badge" aria-label={`${tasks.length} tasks`}>{tasks.length}</span>
  </div>

  {#if tasks.length > 0}
    <div class="task_controls">
      <div class="task_search_wrap">
        <Icon name="search" size={14} />
        <input
          class="task_search_input"
          type="search"
          bind:value={search_query}
          placeholder="Filter tasks…"
          aria-label="Filter tasks"
          autocomplete="off"
          spellcheck="false"
        />
      </div>
      <div class="filter_chips" role="group" aria-label="Filter tasks by state">
        {#each filters as filter (filter.id)}
          {@const count = count_for(filter.id)}
          {#if filter.id === 'all' || count > 0 || active_filter === filter.id}
            <button
              type="button"
              class="filter_chip"
              class:active={active_filter === filter.id}
              aria-pressed={active_filter === filter.id}
              onclick={() => (active_filter = filter.id)}
            >
              {filter.label}
              <span class="chip_count">{count}</span>
            </button>
          {/if}
        {/each}
      </div>
    </div>
  {/if}

  {#if tasks.length === 0}
    <p class="empty_state">No tasks are available from the local daemon.</p>
  {:else if filtered_tasks.length === 0}
    <p class="empty_state">No tasks match the current filter.</p>
  {:else}
    <ul class="task_list">
      {#each filtered_tasks as task (task.task_id)}
        <li>
          <button
            class:selected={selected_id === task.task_id}
            class="task_row"
            type="button"
            onclick={() => on_select(task.task_id)}
            aria-current={selected_id === task.task_id ? 'true' : undefined}
          >
            <span class="task_row_top">
              <span class="task_title">{display_task_title(task.task_id, task.title, data_freshness?.stale ?? false)}</span>
              <span class="state_pill" data-state={task.state}>{task.state}</span>
            </span>
            <span class="task_row_meta">{task.kind} · {task.runs.length} run{task.runs.length === 1 ? '' : 's'}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</section>
