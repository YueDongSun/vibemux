<script lang="ts">
  import { onDestroy, onMount } from 'svelte';

  import ChatView from './components/chat_view.svelte';
  import ConsentDialog from './components/consent_dialog.svelte';
  import ConsolePage from './components/console_page.svelte';
  import QuickSwitcher from './components/quick_switcher.svelte';
  import SettingsPage from './components/settings_page.svelte';
  import ShortcutOverlay from './components/shortcut_overlay.svelte';
  import Sidebar from './components/sidebar.svelte';
  import TaskWindowRoot from './components/task_window_root.svelte';
  import TasksPage from './components/tasks_page.svelte';
  import ToastStack from './components/toast_stack.svelte';
  import TopBar from './components/top_bar.svelte';
  import WelcomeView from './components/welcome_view.svelte';
  import { DesktopAppStore } from './lib/app_state.svelte';
  import { shortcut_for } from './lib/key_bindings';

  const store = new DesktopAppStore();

  onMount(() => {
    void store.init();
  });

  onDestroy(() => {
    store.destroy();
  });

  function handle_keydown(event: KeyboardEvent): void {
    const action = shortcut_for({
      key: event.key,
      ctrlKey: event.ctrlKey,
      shiftKey: event.shiftKey,
      isComposing: event.isComposing,
    });
    if (!action) return;
    event.preventDefault();
    if (action === 'close_overlay') {
      if (store.switcher_open) store.switcher_open = false;
      else if (store.shortcut_overlay_open) store.shortcut_overlay_open = false;
      else if (store.consent_prompt) store.consent_prompt = null;
      else if (store.discard_prompt) store.discard_prompt = null;
      return;
    }
    if (action === 'quick_switcher') {
      void store.open_switcher();
    } else if (action === 'new_chat') {
      store.navigate('welcome');
    } else if (action === 'toggle_sidebar') {
      void store.update_settings({ sidebar_collapsed: !store.settings.sidebar_collapsed });
    } else if (action === 'settings') {
      store.navigate('settings');
    } else if (action === 'shortcut_overlay') {
      store.shortcut_overlay_open = !store.shortcut_overlay_open;
    }
  }
</script>

<svelte:window onkeydown={handle_keydown} />

{#if store.task_window_route}
  <TaskWindowRoot {store} />
{:else}
  <div class="shell" class:collapsed={store.settings.sidebar_collapsed} data-density={store.settings.density}>
    <Sidebar {store} />

    <main class="main">
      <TopBar {store} />

      {#if store.page === 'welcome'}
        <WelcomeView {store} />
      {:else if store.page === 'chat'}
        <ChatView {store} />
      {:else if store.page === 'tasks'}
        <TasksPage {store} />
      {:else if store.page === 'console'}
        <ConsolePage {store} />
      {:else}
        <SettingsPage {store} />
      {/if}
    </main>
  </div>
{/if}

<ConsentDialog {store} />
<QuickSwitcher {store} />
<ShortcutOverlay {store} />
<ToastStack {store} />
