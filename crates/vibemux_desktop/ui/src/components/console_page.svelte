<script lang="ts">
  import { RefreshCw } from '@lucide/svelte';
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import type { ConsoleSectionName } from '../lib/ui_contract';
  import ConsoleSectionView from './console_section_view.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();

  const SECTIONS: ReadonlyArray<{ id: ConsoleSectionName; label: string }> = [
    { id: 'overview', label: 'Overview' },
    { id: 'harnesses', label: 'Harnesses' },
    { id: 'workspace', label: 'Workspace' },
    { id: 'tasks', label: 'Tasks' },
    { id: 'daemon', label: 'Daemon' },
    { id: 'sessions', label: 'Sessions' },
    { id: 'decisions', label: 'Decisions' },
  ];
</script>

<section class="console_layout">
  <nav class="console_nav" aria-label="Console sections">
    {#each SECTIONS as item (item.id)}
      <button
        type="button"
        class="sec_btn"
        class:active={store.console_section_name === item.id}
        onclick={() => void store.load_console_section(item.id)}
      >
        {item.label}
      </button>
    {/each}
  </nav>

  <div class="console_body">
    <div class="console_head">
      <h2 class="console_title">
        {SECTIONS.find((s) => s.id === store.console_section_name)?.label ?? 'Console'}
      </h2>
      <button
        type="button"
        class="refresh_btn"
        disabled={store.console_loading || !store.active_project_key}
        onclick={() => void store.load_console_section(store.console_section_name)}
      >
        <RefreshCw size={13} />
        <span>Refresh</span>
      </button>
    </div>

    {#if !store.active_project_key}
      <div class="empty_note">Open a project folder to inspect its daemon, workspace, and harnesses.</div>
    {:else}
      <ConsoleSectionView
        {store}
        data={store.console_data}
        section={store.console_section_name}
      />
    {/if}
  </div>
</section>

<style>
  .console_layout {
    flex: 1;
    display: grid;
    grid-template-columns: 180px 1fr;
    min-height: 0;
  }
  .console_nav {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 16px 12px;
    border-right: 1px solid var(--border);
    background: var(--surface);
  }
  .sec_btn {
    padding: 7px 10px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--muted_text);
    text-align: left;
    font-size: var(--size_small);
    font-weight: 500;
  }
  .sec_btn:hover,
  .sec_btn.active {
    color: var(--text_primary);
    background: var(--surface_alt);
  }
  .console_body {
    padding: 20px 24px;
    overflow-y: auto;
  }
  .console_head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 16px;
  }
  .console_title {
    margin: 0;
    font-family: var(--font_display);
    font-size: var(--size_title);
    font-weight: 400;
  }
  .refresh_btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 5px 10px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface);
    font-size: var(--size_micro);
  }
  .empty_note {
    padding: 16px;
    border: 1px solid var(--border);
    border-radius: var(--radius_card);
    background: var(--surface);
    color: var(--muted_text);
    font-size: var(--size_small);
  }
</style>
