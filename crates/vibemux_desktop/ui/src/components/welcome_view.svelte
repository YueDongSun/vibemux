<script lang="ts">
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import { greeting } from '../lib/key_bindings';
  import Composer from './composer.svelte';
  import SetupCard from './setup_card.svelte';
  import SparkMark from './spark_mark.svelte';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();
</script>

<section class="welcome_screen">
  <div class="welcome_hero">
    <SparkMark size={52} />
    <h1 class="greeting">{greeting()}</h1>
  </div>

  {#if store.ask_targets_data?.setup_offered}
    <SetupCard {store} />
  {/if}

  <Composer {store} />
</section>

<style>
  .welcome_screen {
    flex: 1;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 24px;
    padding: 32px 24px 48px;
    overflow-y: auto;
  }
  .welcome_hero {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 14px;
    text-align: center;
  }
</style>
