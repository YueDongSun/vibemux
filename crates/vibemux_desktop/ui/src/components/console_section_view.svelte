<script lang="ts">
  import type { DesktopAppStore } from '../lib/app_state.svelte';
  import type { ConsoleSection, ConsoleSectionName, SectionDto } from '../lib/ui_contract';

  interface Props {
    store: DesktopAppStore;
    data: ConsoleSection | null;
    section: ConsoleSectionName;
  }
  let { store, data, section }: Props = $props();

  function as_section<T>(value: unknown): SectionDto<T> {
    if (typeof value === 'object' && value !== null && 'state' in value) {
      return value as SectionDto<T>;
    }
    return { state: 'waiting' };
  }

  function format_value(val: unknown): string {
    if (val === null || val === undefined) return '-';
    if (typeof val === 'string' || typeof val === 'number' || typeof val === 'boolean') {
      return String(val);
    }
    return JSON.stringify(val);
  }
</script>

{#if !data}
  <div class="card">Reading content-free state…</div>
{:else if section === 'overview'}
  {@const body = data.body}
  {@const ws = as_section<Record<string, unknown>>(body.workspace)}
  <div class="stack">
    <div class="card">
      <h3>This folder</h3>
      <dl class="kv">
        <dt>Folder</dt>
        <dd>{format_value(body.folder_name)}</dd>
        <dt>Daemon</dt>
        <dd>{format_value((body.daemon as Record<string, unknown> | undefined)?.status)}</dd>
      </dl>
    </div>

    <div class="card">
      <h3>Harnesses</h3>
      {#if body.harnesses}
        {@const h = body.harnesses as Record<string, unknown>}
        <dl class="kv">
          <dt>Detected</dt>
          <dd>{format_value(h.detected)} of {format_value(h.total)}</dd>
          <dt>Ask ready</dt>
          <dd>{Array.isArray(h.ask_ready) && h.ask_ready.length ? h.ask_ready.join(', ') : 'Not set up'}</dd>
          <dt>Probed</dt>
          <dd>{format_value(h.probed)}</dd>
        </dl>
      {:else}
        <p class="muted">Running initial read-only probe…</p>
      {/if}
    </div>

    <div class="card">
      <h3>Workspace</h3>
      {#if ws.state === 'loaded'}
        <dl class="kv">
          <dt>Branch</dt>
          <dd>{format_value(ws.data.current_branch)}</dd>
          <dt>HEAD</dt>
          <dd><code>{format_value(ws.data.head)}</code></dd>
          <dt>Baseline</dt>
          <dd>{ws.data.ahead} ahead, {ws.data.behind} behind {format_value(ws.data.baseline)}</dd>
          <dt>Changes</dt>
          <dd>{ws.data.staged} staged, {ws.data.unstaged} unstaged, {ws.data.untracked} untracked</dd>
        </dl>
      {:else if ws.state === 'unavailable'}
        <p class="muted">{ws.code} — {ws.hint}</p>
      {:else}
        <p class="muted">Reading Git inventory…</p>
      {/if}
    </div>
  </div>
{:else if section === 'harnesses'}
  {@const agents = (data.body.agents as Array<Record<string, unknown>> | undefined) ?? []}
  <div class="stack">
    <div class="toolbar_line">
      <span class="muted">
        {data.body.probing
          ? 'Probing…'
          : data.body.observed_at
            ? `Probed ${String(data.body.observed_at)}`
            : 'Probe pending'}
      </span>
      <button type="button" class="quiet_btn" onclick={() => void store.rerun_probe()}>
        Re-probe
      </button>
    </div>
    {#if data.body.probe_error}
      <div class="err_line">Probe failed: <code>{String(data.body.probe_error)}</code></div>
    {/if}
    {#if agents.length === 0}
      <div class="card muted">No probe results yet.</div>
    {:else}
      {#each agents as agent (String(agent.name))}
        <div class="card">
          <div class="row_head">
            <strong>{String(agent.name)}</strong>
            {#if agent.ask_ready}
              <span class="ok_pill">Ask ready</span>
            {/if}
          </div>
          <dl class="kv">
            <dt>Launcher</dt>
            <dd>{format_value(agent.launcher_state)}</dd>
            <dt>Auth</dt>
            <dd>{format_value(agent.authentication_state)}</dd>
            <dt>Version</dt>
            <dd><code>{format_value(agent.version)}</code></dd>
            <dt>Route</dt>
            <dd>{format_value(agent.route)}</dd>
            <dt>Adapter</dt>
            <dd>{format_value(agent.adapter_summary)}</dd>
          </dl>
        </div>
      {/each}
    {/if}
  </div>
{:else if section === 'workspace'}
  {@const ws = as_section<Record<string, unknown>>(data.body.workspace)}
  <div class="card">
    {#if ws.state === 'loaded'}
      {@const branches = (ws.data.branches as Array<Record<string, unknown>> | undefined) ?? []}
      {@const worktrees = (ws.data.worktrees as Array<string> | undefined) ?? []}
      <dl class="kv">
        <dt>Branch</dt>
        <dd>{format_value(ws.data.current_branch)}</dd>
        <dt>HEAD</dt>
        <dd><code>{format_value(ws.data.head)}</code></dd>
        <dt>Baseline</dt>
        <dd>{ws.data.ahead} ahead, {ws.data.behind} behind {format_value(ws.data.baseline)}</dd>
        <dt>Changes</dt>
        <dd>{ws.data.staged} staged, {ws.data.unstaged} unstaged, {ws.data.untracked} untracked</dd>
      </dl>
      <h4>Branches ({branches.length})</h4>
      {#each branches as br (String(br.name))}
        <div class="list_line">
          <span>{String(br.name)}</span>
          <span class="muted">{String(br.role)} · {String(br.commit)}</span>
        </div>
      {/each}
      <h4>Worktrees ({worktrees.length})</h4>
      {#each worktrees as wt (wt)}
        <div class="list_line"><code>{wt}</code></div>
      {/each}
    {:else if ws.state === 'unavailable'}
      <p class="muted">{ws.code} — {ws.hint}</p>
    {:else}
      <p class="muted">Reading Git inventory…</p>
    {/if}
  </div>
{:else}
  <div class="stack">
    {#each Object.entries(data.body) as [key, value] (key)}
      <div class="card">
        <h3>{key.replaceAll('_', ' ')}</h3>
        {#if typeof value === 'object' && value !== null && 'state' in value}
          {@const sec = as_section<unknown>(value)}
          {#if sec.state === 'waiting'}
            <p class="muted">Waiting…</p>
          {:else if sec.state === 'unavailable'}
            <p class="muted"><code>{sec.code}</code> — {sec.hint}</p>
          {:else}
            <pre class="json_block">{JSON.stringify(sec.data, null, 2)}</pre>
          {/if}
        {:else}
          <pre class="json_block">{JSON.stringify(value, null, 2)}</pre>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .card {
    padding: 14px 16px;
    border: 1px solid var(--border);
    border-radius: var(--radius_card);
    background: var(--surface);
  }
  .card h3 {
    margin: 0 0 10px;
    font-size: var(--size_small);
    text-transform: capitalize;
  }
  .card h4 {
    margin: 14px 0 6px;
    font-size: var(--size_micro);
    color: var(--muted_text);
    text-transform: uppercase;
  }
  .kv {
    display: grid;
    grid-template-columns: 110px 1fr;
    gap: 6px 12px;
    margin: 0;
    font-size: var(--size_small);
  }
  .kv dt {
    color: var(--muted_text);
  }
  .kv dd {
    margin: 0;
  }
  .toolbar_line,
  .row_head,
  .list_line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .list_line {
    padding: 4px 0;
    font-size: var(--size_small);
    border-top: 1px solid var(--border);
  }
  .quiet_btn {
    padding: 5px 10px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface);
    font-size: var(--size_micro);
  }
  .ok_pill {
    padding: 2px 8px;
    border-radius: var(--radius_pill);
    background: var(--success_tint);
    color: var(--success_text);
    font-size: var(--size_micro);
    font-weight: 600;
  }
  .err_line {
    color: var(--danger_text);
    font-size: var(--size_small);
  }
  .muted {
    color: var(--muted_text);
    font-size: var(--size_small);
  }
  .json_block {
    margin: 0;
    padding: 10px;
    border-radius: 8px;
    background: var(--bg);
    font-family: var(--font_code);
    font-size: var(--size_micro);
    overflow-x: auto;
  }
</style>
