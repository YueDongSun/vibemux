<script lang="ts">
  import { Search } from '@lucide/svelte';
  import type { DesktopAppStore } from '../lib/app_state.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();

  const page_title = $derived(
    store.page === 'welcome'
      ? 'New chat'
      : store.page === 'chat'
        ? 'Ask'
        : store.page === 'tasks'
          ? 'Tasks'
          : store.page === 'console'
            ? 'Console'
            : 'Settings',
  );

  const connection_label = $derived.by(() => {
    const conn = store.snapshot?.connection;
    if (!store.active_project) return 'No project';
    if (!conn) return 'Connecting';
    if (conn.status === 'connected') return 'Connected';
    if (conn.status === 'connecting') return 'Connecting';
    if (conn.code === 'daemon_not_running') return 'Stopped';
    return conn.code ?? 'Unavailable';
  });

  const is_connected = $derived(store.snapshot?.connection.status === 'connected');
  const is_unavailable = $derived(
    Boolean(store.active_project) &&
      store.snapshot?.connection.status !== 'connected' &&
      store.snapshot?.connection.status !== 'connecting',
  );
</script>

<header class="top_bar">
  <div class="breadcrumbs">
    <span class="crumb_root">{store.active_project?.name ?? 'VibeMux'}</span>
    <span class="crumb_sep" aria-hidden="true">/</span>
    <span class="crumb_page">{page_title}</span>
    {#if store.is_demo}
      <span class="demo_badge">DEMO</span>
    {/if}
  </div>
  <div class="top_bar_actions">
    <button
      type="button"
      class="switcher_btn"
      onclick={() => void store.open_switcher()}
      title="Quick switcher (Ctrl+K)"
    >
      <Search size={14} />
      <span>Search</span>
      <kbd>Ctrl+K</kbd>
    </button>
    <span
      class="status_pill"
      class:connected={is_connected}
      class:unavailable={is_unavailable}
      title={store.snapshot?.connection.detail ?? connection_label}
    >
      <span class="connection_dot" aria-hidden="true"></span>
      <span>{connection_label}</span>
    </span>
  </div>
</header>

<style>
  .breadcrumbs {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .crumb_root {
    font-weight: 600;
    color: var(--text_primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .crumb_sep {
    color: var(--muted_text);
  }
  .crumb_page {
    color: var(--muted_text);
    font-size: var(--size_nav);
  }
  .demo_badge {
    padding: 2px 7px;
    border-radius: var(--radius_pill);
    background: var(--warning_tint);
    color: var(--warning_text);
    font-family: var(--font_code);
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.06em;
  }
  .top_bar_actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .switcher_btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius_pill);
    background: var(--surface);
    color: var(--muted_text);
    font-size: var(--size_micro);
  }
  .switcher_btn:hover {
    color: var(--text_primary);
    background: var(--surface_alt);
  }
  .switcher_btn kbd {
    font-family: var(--font_code);
    font-size: 10px;
    opacity: 0.75;
  }
  .status_pill.unavailable {
    color: var(--warning_text);
    background: var(--warning_tint);
  }
  .status_pill.unavailable .connection_dot {
    background: var(--warning);
  }
  .status_pill.connected {
    color: var(--success_text);
    background: var(--success_tint);
  }
  .status_pill.connected .connection_dot {
    background: var(--success);
  }
</style>
