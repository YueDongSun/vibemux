<script lang="ts">
  import { Check, Copy } from '@lucide/svelte';
  import { short_id } from '../lib/format_text';
  import type { RunView } from '../lib/ui_contract';

  interface Props {
    run: RunView;
  }
  let { run }: Props = $props();
  let copied_field = $state<string | null>(null);

  function copy_value(field: string, value: string): void {
    if (!value || typeof navigator === 'undefined' || !navigator.clipboard) return;
    void navigator.clipboard.writeText(value).then(() => {
      copied_field = field;
      setTimeout(() => {
        if (copied_field === field) copied_field = null;
      }, 1500);
    });
  }
</script>

<div class="run_card">
  <div class="run_header">
    <span class="run_title">{run.harness} · {run.role}</span>
    <span class="run_state">{run.state}</span>
  </div>
  <dl class="detail_grid">
    <dt>Run ID</dt>
    <dd>
      <code>{short_id(run.run_id)}</code>
      <button type="button" class="copy_btn" onclick={() => copy_value('run_id', run.run_id)}>
        {#if copied_field === 'run_id'}<Check size={11} /> Copied{:else}<Copy size={11} />{/if}
      </button>
    </dd>

    <dt>Branch</dt>
    <dd>
      <code>{run.branch || '-'}</code>
      {#if run.branch}
        <button type="button" class="copy_btn" onclick={() => copy_value('branch', run.branch)}>
          {#if copied_field === 'branch'}<Check size={11} /> Copied{:else}<Copy size={11} />{/if}
        </button>
      {/if}
    </dd>

    <dt>Worktree</dt>
    <dd>
      <code class="path_val">{run.worktree || '-'}</code>
      {#if run.worktree}
        <button type="button" class="copy_btn" onclick={() => copy_value('worktree', run.worktree)}>
          {#if copied_field === 'worktree'}<Check size={11} /> Copied{:else}<Copy size={11} />{/if}
        </button>
      {/if}
    </dd>
  </dl>
</div>

<style>
  .run_card {
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg);
  }
  .run_header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 8px;
  }
  .run_title {
    font-size: var(--size_small);
    font-weight: 600;
  }
  .run_state {
    font-family: var(--font_code);
    font-size: var(--size_micro);
    color: var(--muted_text);
  }
  .detail_grid {
    display: grid;
    grid-template-columns: 84px 1fr;
    gap: 6px 10px;
    margin: 0;
    align-items: center;
  }
  .detail_grid dt {
    font-size: var(--size_micro);
    color: var(--muted_text);
  }
  .detail_grid dd {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .detail_grid code {
    font-family: var(--font_code);
    font-size: var(--size_micro);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .copy_btn {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 2px 6px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--surface);
    color: var(--muted_text);
    font-size: 10px;
    flex-shrink: 0;
  }
</style>
