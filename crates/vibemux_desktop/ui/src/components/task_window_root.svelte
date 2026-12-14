<script lang="ts">
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import TaskPanel from './task_panel.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();

  const task = $derived(
    (store.snapshot?.tasks ?? []).find((item) => item.task_id === store.selected_task_id) ?? null,
  );
</script>

<main class="task_window_shell">
  {#if task}
    <TaskPanel {store} {task} standalone={true} />
  {:else}
    <div class="task_missing">Loading task details…</div>
  {/if}
</main>

<style>
  .task_window_shell {
    height: 100%;
    display: flex;
    flex-direction: column;
  }
  .task_missing {
    margin: auto;
    color: var(--muted_text);
  }
</style>
