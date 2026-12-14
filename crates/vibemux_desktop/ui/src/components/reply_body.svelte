<script lang="ts">
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import { render_markdown } from '../lib/markdown_render';

  interface Props {
    store: DesktopAppStore;
    markdown: string;
  }
  let { store, markdown }: Props = $props();
  let container: HTMLDivElement | null = $state(null);

  const rendered_html = $derived(render_markdown(markdown));

  function handle_click(event: MouseEvent): void {
    const target = event.target as HTMLElement | null;
    if (!target) return;
    const anchor = target.closest('a');
    if (anchor instanceof HTMLAnchorElement && anchor.href) {
      event.preventDefault();
      void store.open_external_link(anchor.href);
      return;
    }
    const copy_btn = target.closest('.code_copy_btn');
    if (copy_btn instanceof HTMLButtonElement) {
      const block = copy_btn.closest('.code_block_wrap')?.querySelector('code');
      const text = block?.textContent ?? '';
      if (text && typeof navigator !== 'undefined' && navigator.clipboard) {
        void navigator.clipboard.writeText(text).then(() => {
          copy_btn.textContent = 'Copied';
          setTimeout(() => {
            copy_btn.textContent = 'Copy';
          }, 1500);
        });
      }
    }
  }

  $effect(() => {
    void rendered_html;
    if (!container) return;
    for (const pre of Array.from(container.querySelectorAll('pre.code_block'))) {
      if (pre.parentElement?.classList.contains('code_block_wrap')) continue;
      const wrap = document.createElement('div');
      wrap.className = 'code_block_wrap';
      const header = document.createElement('div');
      header.className = 'code_block_header';
      const lang = document.createElement('span');
      lang.className = 'code_lang';
      lang.textContent = pre.getAttribute('data-lang') || 'text';
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'code_copy_btn';
      btn.textContent = 'Copy';
      header.append(lang, btn);
      pre.parentNode?.insertBefore(wrap, pre);
      wrap.append(header, pre);
    }
  });
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="reply_markdown" bind:this={container} onclick={handle_click}>
  {@html rendered_html}
</div>

<style>
  .reply_markdown {
    color: var(--text_primary);
    font-size: var(--size_body);
    line-height: 1.6;
    word-break: break-word;
  }
  .reply_markdown :global(p) {
    margin: 0 0 10px;
  }
  .reply_markdown :global(p:last-child) {
    margin-bottom: 0;
  }
  .reply_markdown :global(a) {
    color: var(--accent_text);
    text-decoration: underline;
  }
  .reply_markdown :global(code:not(pre code)) {
    font-family: var(--font_code);
    font-size: 0.9em;
    padding: 1px 5px;
    border-radius: 5px;
    background: var(--surface_alt);
  }
  .reply_markdown :global(.code_block_wrap) {
    margin: 10px 0;
    border: 1px solid var(--border);
    border-radius: 10px;
    overflow: hidden;
    background: var(--surface);
  }
  .reply_markdown :global(.code_block_header) {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 5px 10px;
    background: var(--surface_alt);
    border-bottom: 1px solid var(--border);
    font-family: var(--font_code);
    font-size: var(--size_micro);
    color: var(--muted_text);
  }
  .reply_markdown :global(.code_copy_btn) {
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 2px 8px;
    background: var(--bg);
    color: var(--text_primary);
    font-size: 11px;
    cursor: pointer;
  }
  .reply_markdown :global(pre.code_block) {
    margin: 0;
    padding: 12px;
    overflow-x: auto;
    font-family: var(--font_code);
    font-size: var(--size_small);
    line-height: 1.5;
  }
</style>
