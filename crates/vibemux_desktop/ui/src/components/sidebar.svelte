<script lang="ts">
  import { FolderPlus, ListChecks, PanelLeftClose, PanelLeftOpen, Plus, Settings, Terminal } from '@lucide/svelte';
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import ProjectRow from './project_row.svelte';
  import SparkMark from './spark_mark.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();
  const collapsed = $derived(store.settings.sidebar_collapsed);
</script>

<aside class="sidebar" class:collapsed>
  <div class="sidebar_top">
    <div class="brand_row">
      <SparkMark size={28} />
      {#if !collapsed}
        <div class="brand">VibeMux</div>
      {/if}
    </div>
    <button
      type="button"
      class="collapse_btn"
      title={collapsed ? 'Expand sidebar (Ctrl+B)' : 'Collapse sidebar (Ctrl+B)'}
      aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}
      onclick={() => void store.update_settings({ sidebar_collapsed: !collapsed })}
    >
      {#if collapsed}
        <PanelLeftOpen size={16} />
      {:else}
        <PanelLeftClose size={16} />
      {/if}
    </button>
  </div>

  <button
    type="button"
    class="new_chat_btn"
    title="New chat (Ctrl+N)"
    onclick={() => store.navigate('welcome')}
  >
    <Plus size={15} />
    {#if !collapsed}
      <span>New chat</span>
      <kbd>Ctrl+N</kbd>
    {/if}
  </button>

  {#if !collapsed}
    <div class="projects_header">
      <span class="section_label">Projects</span>
      <button
        type="button"
        class="pick_btn"
        title="Open a project folder"
        onclick={() => void store.pick_project()}
      >
        <FolderPlus size={14} />
        <span>Open</span>
      </button>
    </div>

    <div class="projects_list">
      {#if store.projects.length === 0}
        <p class="empty_projects">No project folder open yet.</p>
      {:else}
        {#each store.projects as project (project.project_key)}
          <ProjectRow
            {store}
            {project}
            asks={store.asks_by_project[project.project_key] ?? []}
          />
        {/each}
      {/if}
    </div>
  {:else}
    <div class="rail_spacer"></div>
  {/if}

  <nav class="sidebar_nav" aria-label="Primary">
    <button
      type="button"
      class="nav_btn"
      class:active={store.page === 'tasks'}
      title="Tasks"
      onclick={() => store.navigate('tasks')}
    >
      <ListChecks size={15} />
      {#if !collapsed}<span>Tasks</span>{/if}
    </button>
    <button
      type="button"
      class="nav_btn"
      class:active={store.page === 'console'}
      title="Console"
      onclick={() => store.navigate('console')}
    >
      <Terminal size={15} />
      {#if !collapsed}<span>Console</span>{/if}
    </button>
    <button
      type="button"
      class="nav_btn"
      class:active={store.page === 'settings'}
      title="Settings (Ctrl+,)"
      onclick={() => store.navigate('settings')}
    >
      <Settings size={15} />
      {#if !collapsed}<span>Settings</span>{/if}
    </button>
  </nav>
</aside>

<style>
  .sidebar {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px 12px;
    background: var(--surface);
    border-right: 1px solid var(--border);
    min-width: 0;
  }
  .sidebar.collapsed {
    align-items: center;
    padding: 14px 8px;
  }
  .sidebar_top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    width: 100%;
  }
  .sidebar.collapsed .sidebar_top {
    flex-direction: column;
    gap: 10px;
  }
  .collapse_btn {
    border: none;
    background: transparent;
    color: var(--muted_text);
    padding: 5px;
    border-radius: 6px;
    display: grid;
    place-items: center;
  }
  .collapse_btn:hover {
    color: var(--text_primary);
    background: var(--surface_alt);
  }
  .new_chat_btn {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg);
    color: var(--text_primary);
    font-size: var(--size_small);
    font-weight: 500;
  }
  .sidebar.collapsed .new_chat_btn {
    justify-content: center;
    padding: 8px;
  }
  .new_chat_btn:hover {
    background: var(--surface_alt);
  }
  .new_chat_btn kbd {
    margin-left: auto;
    font-family: var(--font_code);
    font-size: 10px;
    color: var(--muted_text);
  }
  .projects_header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 2px 4px;
  }
  .pick_btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 7px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: transparent;
    color: var(--muted_text);
    font-size: var(--size_micro);
  }
  .pick_btn:hover {
    color: var(--text_primary);
    background: var(--surface_alt);
  }
  .projects_list {
    flex: 1;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-height: 0;
  }
  .empty_projects {
    margin: 8px 4px;
    color: var(--muted_text);
    font-size: var(--size_small);
  }
  .rail_spacer {
    flex: 1;
  }
  .sidebar_nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
    width: 100%;
  }
  .nav_btn {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 7px 10px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--muted_text);
    font-size: var(--size_nav);
    font-weight: 500;
  }
  .sidebar.collapsed .nav_btn {
    justify-content: center;
    padding: 8px;
  }
  .nav_btn:hover,
  .nav_btn.active {
    color: var(--text_primary);
    background: var(--surface_alt);
  }
</style>
