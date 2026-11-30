<script lang="ts">
  import { console_views, type console_view_id } from '../console_policy';
  import Icon, { type icon_name } from './icon.svelte';

  let {
    active,
    on_select,
  }: { active: console_view_id; on_select: (view: console_view_id) => void } = $props();

  const icon_for_view: Record<console_view_id, icon_name> = {
    tasks: 'tasks',
    collaborate: 'collaborate',
    daemon: 'daemon',
    sessions: 'sessions',
    decisions: 'decisions',
    device: 'device',
  };
</script>

<nav class="view_tabs" aria-label="Monitor views">
  {#each console_views as view, index (view.id)}
    <button
      type="button"
      class="view_tab"
      class:active={active === view.id}
      aria-current={active === view.id ? 'page' : undefined}
      onclick={() => on_select(view.id)}
    >
      <Icon name={icon_for_view[view.id]} size={15} />
      <span>{view.label}</span>
      <span class="view_key" aria-hidden="true">{index + 1}</span>
    </button>
  {/each}
</nav>
