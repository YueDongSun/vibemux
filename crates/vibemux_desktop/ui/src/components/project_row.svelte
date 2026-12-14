<script lang="ts">
  import { ChevronDown, ChevronRight, Play, Square, Trash2 } from '@lucide/svelte';
  import type { AskThreadItem, DesktopAppStore } from '../lib/app_state.svelte';
  import type { ProjectRow } from '../lib/ui_contract';

  interface Props {
    store: DesktopAppStore;
    project: ProjectRow;
    asks: AskThreadItem[];
  }
  let { store, project, asks }: Props = $props();
  let expanded = $state(true);

  const dot_class = $derived(
    project.missing
      ? 'dot_missing'
      : project.daemon === 'running'
        ? 'dot_running'
        : project.daemon === 'starting' || project.daemon === 'stopping'
          ? 'dot_busy'
          : project.daemon === 'recoverable' || project.daemon === 'unreachable'
            ? 'dot_warn'
            : 'dot_stopped',
  );
</script>

<div class="project_group">
  <div class="project_row" class:active={project.active}>
    <button
      type="button"
      class="expand_btn"
      aria-label={expanded ? 'Collapse project' : 'Expand project'}
      onclick={() => {
        expanded = !expanded;
      }}
    >
      {#if expanded}
        <ChevronDown size={13} />
      {:else}
        <ChevronRight size={13} />
      {/if}
    </button>

    <button
      type="button"
      class="project_select_btn"
      onclick={() => void store.select_project(project.project_key)}
      title={project.missing ? 'Folder missing from disk' : project.daemon}
    >
      <span class={`state_dot ${dot_class}`} aria-hidden="true"></span>
      <span class="project_name">{project.name}</span>
      {#if project.missing}
        <span class="missing_tag">missing</span>
      {/if}
    </button>

    <div class="project_actions">
      {#if !project.missing}
        {#if project.daemon === 'running'}
          <button
            type="button"
            class="icon_btn"
            title="Stop daemon"
            aria-label={`Stop ${project.name} daemon`}
            onclick={() => void store.daemon_stop(project.project_key)}
          >
            <Square size={12} />
          </button>
        {:else if project.daemon === 'stopped'}
          <button
            type="button"
            class="icon_btn"
            title="Start daemon"
            aria-label={`Start ${project.name} daemon`}
            onclick={() => void store.daemon_start(project.project_key)}
          >
            <Play size={12} />
          </button>
        {/if}
      {/if}
      <button
        type="button"
        class="icon_btn"
        title="Forget folder"
        aria-label={`Forget ${project.name}`}
        onclick={() => void store.forget_project(project.project_key)}
      >
        <Trash2 size={12} />
      </button>
    </div>
  </div>

  {#if expanded && asks.length > 0}
    <div class="ask_list">
      {#each asks as item (item.ask_id)}
        <button
          type="button"
          class="ask_row"
          class:active={store.active_ask_id === item.ask_id && store.page === 'chat'}
          onclick={() => {
            store.active_ask_id = item.ask_id;
            store.navigate('chat');
          }}
        >
          <span class="ask_title">{item.prompt}</span>
          <span class="ask_sub">one-shot · not saved</span>
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .project_group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .project_row {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 5px 6px;
    border-radius: 8px;
  }
  .project_row:hover {
    background: var(--surface_alt);
  }
  .project_row.active {
    background: var(--surface_alt);
  }
  .project_row .project_actions {
    opacity: 0;
    transition: opacity 0.14s;
  }
  .project_row:hover .project_actions,
  .project_row:focus-within .project_actions {
    opacity: 1;
  }
  .expand_btn {
    border: none;
    background: transparent;
    color: var(--muted_text);
    padding: 2px;
    display: grid;
    place-items: center;
  }
  .project_select_btn {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 7px;
    border: none;
    background: transparent;
    text-align: left;
    padding: 2px 0;
  }
  .project_name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--size_small);
    font-weight: 500;
  }
  .state_dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex-shrink: 0;
  }
  .dot_running {
    background: var(--success);
  }
  .dot_stopped {
    background: var(--muted_text);
    opacity: 0.45;
  }
  .dot_busy {
    background: var(--accent);
  }
  .dot_warn,
  .dot_missing {
    background: var(--warning);
  }
  .missing_tag {
    font-size: 10px;
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--warning_tint);
    color: var(--warning_text);
  }
  .project_actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .icon_btn {
    border: none;
    background: transparent;
    color: var(--muted_text);
    padding: 3px;
    border-radius: 5px;
    display: grid;
    place-items: center;
  }
  .icon_btn:hover {
    color: var(--text_primary);
    background: var(--bg);
  }
  .ask_list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-left: 20px;
  }
  .ask_row {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 1px;
    padding: 4px 8px;
    border: none;
    border-radius: 6px;
    background: transparent;
    text-align: left;
  }
  .ask_row:hover,
  .ask_row.active {
    background: var(--surface_alt);
  }
  .ask_title {
    font-size: var(--size_micro);
    color: var(--text_primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 100%;
  }
  .ask_sub {
    font-size: 10px;
    color: var(--muted_text);
  }
</style>
