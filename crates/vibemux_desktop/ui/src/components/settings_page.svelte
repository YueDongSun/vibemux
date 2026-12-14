<script lang="ts">
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import { SHORTCUTS } from '../lib/key_bindings';

  interface Props {
    store: DesktopAppStore;
  }
  let { store }: Props = $props();

  type SettingsTab = 'general' | 'appearance' | 'connection' | 'shortcuts' | 'about';
  let tab = $state<SettingsTab>('general');
</script>

<section class="settings_layout">
  <nav class="settings_nav" aria-label="Settings sections">
    {#each (['general', 'appearance', 'connection', 'shortcuts', 'about'] as const) as item}
      <button
        type="button"
        class="sec_btn"
        class:active={tab === item}
        onclick={() => {
          tab = item;
        }}
      >
        {item}
      </button>
    {/each}
  </nav>

  <div class="settings_body">
    {#if tab === 'general'}
      <div class="settings_card">
        <h2>Start page</h2>
        <p class="hint">Choose which view opens when VibeMux starts.</p>
        <div class="segmented" role="group" aria-label="Start page">
          {#each (['chat', 'tasks', 'console'] as const) as opt}
            <button
              type="button"
              class="seg_btn"
              class:active={store.settings.start_page === opt}
              onclick={() => void store.update_settings({ start_page: opt })}
            >
              {opt}
            </button>
          {/each}
        </div>
      </div>
    {:else if tab === 'appearance'}
      <div class="stack">
        <div class="settings_card">
          <h2>Theme</h2>
          <div class="segmented" role="group" aria-label="Appearance">
            {#each (['system', 'light', 'dark'] as const) as opt}
              <button
                type="button"
                class="seg_btn"
                class:active={store.settings.appearance === opt}
                onclick={() => void store.update_settings({ appearance: opt })}
              >
                {opt === 'system' ? 'Match system' : opt}
              </button>
            {/each}
          </div>
        </div>

        <div class="settings_card">
          <h2>Text size</h2>
          <div class="segmented" role="group" aria-label="Text size">
            {#each (['small', 'default', 'large'] as const) as opt}
              <button
                type="button"
                class="seg_btn"
                class:active={store.settings.text_size === opt}
                onclick={() => void store.update_settings({ text_size: opt })}
              >
                {opt}
              </button>
            {/each}
          </div>
        </div>

        <div class="settings_card">
          <h2>Density</h2>
          <div class="segmented" role="group" aria-label="Density">
            {#each (['comfortable', 'compact'] as const) as opt}
              <button
                type="button"
                class="seg_btn"
                class:active={store.settings.density === opt}
                onclick={() => void store.update_settings({ density: opt })}
              >
                {opt}
              </button>
            {/each}
          </div>
        </div>

        <div class="settings_card row_between">
          <div>
            <h2>Reduce motion</h2>
            <p class="hint">Stops spinning indicators and transitions.</p>
          </div>
          <input
            type="checkbox"
            checked={store.settings.reduce_motion}
            onchange={(e) =>
              void store.update_settings({ reduce_motion: (e.currentTarget as HTMLInputElement).checked })}
          />
        </div>
      </div>
    {:else if tab === 'connection'}
      <div class="stack">
        {#if store.projects.length === 0}
          <div class="settings_card hint">No remembered projects yet.</div>
        {:else}
          {#each store.projects as project (project.project_key)}
            <div class="settings_card row_between">
              <div>
                <strong>{project.name}</strong>
                <div class="hint">
                  State: <code>{project.daemon}</code>
                  {#if project.code} · <code>{project.code}</code>{/if}
                </div>
                {#if project.daemon === 'recoverable'}
                  <div class="recover_hint">
                    Run <code>vibemuxctl daemon inspect</code> then <code>vibemuxctl daemon recover</code> in a terminal.
                  </div>
                {/if}
              </div>
              {#if !project.missing}
                {#if project.daemon === 'running'}
                  <button
                    type="button"
                    class="quiet_btn"
                    onclick={() => void store.daemon_stop(project.project_key)}
                  >
                    Stop
                  </button>
                {:else if project.daemon === 'stopped'}
                  <button
                    type="button"
                    class="quiet_btn"
                    onclick={() => void store.daemon_start(project.project_key)}
                  >
                    Start
                  </button>
                {/if}
              {/if}
            </div>
          {/each}
        {/if}
      </div>
    {:else if tab === 'shortcuts'}
      <div class="settings_card">
        <h2>Keyboard shortcuts</h2>
        <dl class="shortcut_grid">
          {#each SHORTCUTS as item (item.keys)}
            <dt>{item.label}</dt>
            <dd><kbd>{item.keys}</kbd></dd>
          {/each}
        </dl>
      </div>
    {:else}
      <div class="settings_card">
        <h2>About VibeMux</h2>
        <dl class="shortcut_grid">
          <dt>App version</dt>
          <dd><code>{store.about?.app_version ?? '0.2.0-alpha.1'}</code></dd>
          <dt>WebView</dt>
          <dd><code>{store.about?.webview_version ?? 'unknown'}</code></dd>
        </dl>
      </div>
    {/if}
  </div>
</section>

<style>
  .settings_layout {
    flex: 1;
    display: grid;
    grid-template-columns: 180px 1fr;
    min-height: 0;
  }
  .settings_nav {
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
    text-transform: capitalize;
  }
  .sec_btn:hover,
  .sec_btn.active {
    color: var(--text_primary);
    background: var(--surface_alt);
  }
  .settings_body {
    padding: 22px 26px;
    overflow-y: auto;
    max-width: 720px;
  }
  .stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .settings_card {
    padding: 16px 18px;
    border: 1px solid var(--border);
    border-radius: var(--radius_card);
    background: var(--surface);
  }
  .settings_card h2 {
    margin: 0 0 8px;
    font-size: var(--size_body);
    font-weight: 600;
  }
  .hint,
  .recover_hint {
    margin: 0 0 10px;
    color: var(--muted_text);
    font-size: var(--size_small);
  }
  .recover_hint {
    margin-top: 6px;
    color: var(--warning_text);
  }
  .row_between {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .quiet_btn {
    padding: 6px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg);
    font-size: var(--size_small);
  }
  .shortcut_grid {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 8px 16px;
    margin: 0;
    font-size: var(--size_small);
  }
  .shortcut_grid dd {
    margin: 0;
  }
  .shortcut_grid kbd,
  code {
    font-family: var(--font_code);
    font-size: var(--size_micro);
  }
</style>
