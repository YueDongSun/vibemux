<script lang="ts">
  import { onMount } from 'svelte';

  import { load_backend, type Backend } from './lib/backend';

  type Appearance = 'system' | 'light' | 'dark';
  type Density = 'comfortable' | 'compact';
  type DesktopSettings = {
    appearance?: Appearance;
    density?: Density;
  };
  type AboutInfo = {
    app_version?: string;
    webview_version?: string;
  };

  let backend = $state<Backend | null>(null);
  let backend_error = $state('');
  let appearance = $state<Appearance>('system');
  let density = $state<Density>('comfortable');
  let about = $state<AboutInfo | null>(null);
  let saving = $state(false);

  function apply_document_preferences(next_appearance: Appearance, next_density: Density): void {
    const root = document.documentElement;
    if (next_appearance === 'system') {
      root.removeAttribute('data-theme');
    } else {
      root.setAttribute('data-theme', next_appearance);
    }
    root.setAttribute('data-density', next_density);
  }

  onMount(() => {
    void load_backend()
      .then(async (loaded) => {
        backend = loaded;
        const [settings_res, about_res] = await Promise.allSettled([
          loaded.invoke<DesktopSettings>('settings_get'),
          loaded.invoke<AboutInfo>('about_info'),
        ]);
        if (settings_res.status === 'fulfilled' && settings_res.value) {
          const next_appearance = settings_res.value.appearance;
          const next_density = settings_res.value.density;
          if (next_appearance === 'light' || next_appearance === 'dark' || next_appearance === 'system') {
            appearance = next_appearance;
          }
          if (next_density === 'comfortable' || next_density === 'compact') {
            density = next_density;
          }
          apply_document_preferences(appearance, density);
        }
        if (about_res.status === 'fulfilled' && about_res.value?.app_version) {
          about = about_res.value;
        }
      })
      .catch((error: unknown) => {
        backend_error = error instanceof Error ? error.message : String(error);
      });
  });

  async function update_appearance(next: Appearance): Promise<void> {
    if (saving || next === appearance) return;
    appearance = next;
    apply_document_preferences(appearance, density);
    if (!backend) return;
    saving = true;
    try {
      await backend.invoke('settings_set', { patch: { appearance: next } });
    } catch (error: unknown) {
      backend_error = error instanceof Error ? error.message : String(error);
    } finally {
      saving = false;
    }
  }

  async function update_density(next: Density): Promise<void> {
    if (saving || next === density) return;
    density = next;
    apply_document_preferences(appearance, density);
    if (!backend) return;
    saving = true;
    try {
      await backend.invoke('settings_set', { patch: { density: next } });
    } catch (error: unknown) {
      backend_error = error instanceof Error ? error.message : String(error);
    } finally {
      saving = false;
    }
  }
</script>

<div class="shell" data-density={density}>
  <aside class="sidebar">
    <div class="brand_row">
      <span class="brand_mark" aria-hidden="true">
        <svg width="30" height="30" viewBox="0 0 64 64" fill="none">
          <rect width="64" height="64" rx="15.5" fill="#1F1D1B" />
          <path d="M14.5 17.5L32 48L49.5 17.5" stroke="#E28460" stroke-width="8.7" stroke-linecap="round" stroke-linejoin="round" />
          <path d="M24.4 17.5L32 31.6L39.6 17.5" stroke="#FAF9F5" stroke-width="5.3" stroke-linecap="round" stroke-linejoin="round" />
          <circle cx="32" cy="17.5" r="2.4" fill="#F2B87A" />
        </svg>
      </span>
      <div class="brand">VibeMux</div>
    </div>
    <p class="sidebar_note">
      Projects, chats, tasks, and the console appear here as the desktop screens arrive.
    </p>

    <div class="sidebar_section">
      <span class="section_label">Appearance</span>
      <div class="segmented" role="group" aria-label="Appearance">
        {#each (['system', 'light', 'dark'] as const) as option}
          <button
            type="button"
            class="seg_btn"
            class:active={appearance === option}
            aria-pressed={appearance === option}
            onclick={() => void update_appearance(option)}
          >
            {option}
          </button>
        {/each}
      </div>
    </div>

    <div class="sidebar_section">
      <span class="section_label">Density</span>
      <div class="segmented" role="group" aria-label="Density">
        {#each (['comfortable', 'compact'] as const) as option}
          <button
            type="button"
            class="seg_btn"
            class:active={density === option}
            aria-pressed={density === option}
            onclick={() => void update_density(option)}
          >
            {option}
          </button>
        {/each}
      </div>
    </div>

    <footer class="sidebar_footer">
      <span class="version_line">
        {about?.app_version ? `v${about.app_version}` : 'Desktop shell'}
      </span>
      {#if about?.webview_version}
        <span class="webview_line">WebView {about.webview_version}</span>
      {/if}
    </footer>
  </aside>

  <main class="main">
    <header class="top_bar">
      <span class="breadcrumb">VibeMux · Desktop shell</span>
      <span
        class="status_pill"
        class:has_error={Boolean(backend_error)}
        title={backend_error ? backend_error : 'Desktop bridge ready'}
      >
        <span class="connection_dot" aria-hidden="true"></span>
        <span>{backend_error ? 'Bridge error' : 'Shell ready'}</span>
      </span>
    </header>

    <section class="empty_state">
      <div class="hero_mark" aria-hidden="true">
        <svg width="56" height="56" viewBox="0 0 64 64" fill="none">
          <rect width="64" height="64" rx="15.5" fill="#1F1D1B" />
          <path d="M14.5 17.5L32 48L49.5 17.5" stroke="#E28460" stroke-width="8.7" stroke-linecap="round" stroke-linejoin="round" />
          <path d="M24.4 17.5L32 31.6L39.6 17.5" stroke="#FAF9F5" stroke-width="5.3" stroke-linecap="round" stroke-linejoin="round" />
          <circle cx="32" cy="17.5" r="2.4" fill="#F2B87A" />
        </svg>
      </div>
      <h1 class="greeting">VibeMux</h1>
      <p class="empty_note">
        The desktop shell is running. Appearance and density preferences save through the locked IPC bridge; project, Ask, task, and console screens arrive in the next steps.
      </p>
      {#if backend_error}
        <p class="error_note" role="alert">{backend_error}</p>
      {/if}
    </section>
  </main>
</div>
