<script lang="ts">
  import type { console_response } from '../api_client';
  import { dsh_turn_summary, section_data, short_id } from '../console_policy';
  import Section_state from './section_state.svelte';

  let { console_data }: { console_data: console_response | null } = $props();
  const dsh = $derived(section_data(console_data?.dsh));
  const slots = $derived(section_data(console_data?.slots));
  const readiness = $derived(section_data(console_data?.workflow_readiness));
  const workflows = $derived(section_data(console_data?.workflows));
</script>

<div class="console_grid">
  <section class="panel console_panel" aria-labelledby="dsh_heading">
    <div class="panel_heading">
      <div>
        <p class="eyebrow">DSH session</p>
        <h2 id="dsh_heading">{dsh ? dsh.phase : 'Session status'}</h2>
      </div>
      {#if dsh}
        <span class="state_pill" data-state={dsh.transport_open ? 'active' : 'idle'}>{dsh.transport_open ? 'Transport open' : 'Transport closed'}</span>
      {/if}
    </div>
    <Section_state section={console_data?.dsh} />
    {#if dsh}
      <dl class="console_facts">
        <div><dt>Provider</dt><dd>{dsh.provider || '—'}</dd></div>
        <div><dt>Model</dt><dd>{dsh.model || '—'}</dd></div>
        <div><dt>Turns</dt><dd>{dsh_turn_summary(dsh)}</dd></div>
        <div><dt>Records</dt><dd>{dsh.records}</dd></div>
      </dl>
      <p class="list_note">An idle session is not a finished task. This view never shows the transcript.</p>
    {/if}
  </section>

  <section class="panel console_panel" aria-labelledby="readiness_heading">
    <div class="panel_heading">
      <div>
        <p class="eyebrow">Durable workflows</p>
        <h2 id="readiness_heading">Readiness</h2>
      </div>
      {#if readiness}
        <span class="state_pill" data-state={readiness.start_ready ? 'resolved' : readiness.configured ? 'blocked' : 'probe_only'}>
          {readiness.start_ready ? 'Start ready' : readiness.configured ? 'Blocked' : 'Not configured'}
        </span>
      {/if}
    </div>
    <Section_state section={console_data?.workflow_readiness} />
    {#if readiness}
      <dl class="console_facts">
        <div><dt>Configured</dt><dd>{readiness.configured ? 'Yes' : 'No'}</dd></div>
        <div><dt>Compiler</dt><dd>{readiness.compiler_available ? 'Available' : 'Unavailable'}</dd></div>
        <div><dt>Start ready</dt><dd>{readiness.start_ready ? 'Yes' : 'No'}</dd></div>
        <div><dt>Blockers</dt><dd class="mono">{readiness.blockers.rows.length > 0 ? readiness.blockers.rows.join(', ') : 'None'}</dd></div>
      </dl>
      {#if readiness.blockers.truncated}<p class="list_note">Additional blocker codes exist in the daemon.</p>{/if}
      <p class="list_note">Readiness is a read-only diagnostic; it never invokes providers or qualification.</p>
    {/if}
  </section>

  <section class="panel console_panel wide_panel" aria-labelledby="workflows_heading">
    <div class="panel_heading">
      <div>
        <p class="eyebrow">Durable workflows</p>
        <h2 id="workflows_heading">Workflows</h2>
      </div>
      {#if workflows}<span class="count_badge">{workflows.rows.length}</span>{/if}
    </div>
    <Section_state section={console_data?.workflows} />
    {#if workflows}
      {#if workflows.rows.length === 0}
        <p class="empty_state compact">No durable workflows are recorded for this project.</p>
      {:else}
        <div class="table_scroll">
          <table class="console_table">
            <thead>
              <tr>
                <th scope="col">Workflow</th>
                <th scope="col">Key</th>
                <th scope="col">Phase</th>
                <th scope="col">Version</th>
                <th scope="col">Evidence</th>
                <th scope="col">Failure</th>
              </tr>
            </thead>
            <tbody>
              {#each workflows.rows as wf (wf.workflow_id)}
                <tr>
                  <td class="mono" title={wf.workflow_id}>{short_id(wf.workflow_id)}</td>
                  <td class="mono">{wf.workflow_key}</td>
                  <td><span class="state_pill" data-state={wf.phase}>{wf.phase}</span></td>
                  <td>v{wf.version}</td>
                  <td class="mono">{wf.evidence_class || '—'}</td>
                  <td class="mono">{wf.failure_code ?? '—'}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
      {#if workflows.truncated}<p class="list_note">More workflows exist in the daemon than this page shows.</p>{/if}
    {/if}
  </section>

  <section class="panel console_panel wide_panel" aria-labelledby="slots_heading">
    <div class="panel_heading">
      <div>
        <p class="eyebrow">Dual-track workflow</p>
        <h2 id="slots_heading">Slots</h2>
      </div>
      {#if slots}<span class="count_badge">{slots.routes.rows.length}</span>{/if}
    </div>
    <Section_state section={console_data?.slots} />
    {#if slots}
      <dl class="console_facts">
        <div><dt>Evidence class</dt><dd class="mono">{slots.evidence_class || '—'}</dd></div>
      </dl>
      {#if slots.routes.rows.length === 0}
        <p class="empty_state compact">The workflow configuration has no slots.</p>
      {:else}
        <div class="table_scroll">
          <table class="console_table">
            <thead><tr><th scope="col">Slot</th><th scope="col">Route</th><th scope="col">Mode</th></tr></thead>
            <tbody>
              {#each slots.routes.rows as slot}
                <tr>
                  <td class="mono">{slot.slot_id}</td>
                  <td class="mono">{slot.route_label}</td>
                  <td><span class="state_pill" data-state={slot.executes ? 'executes' : 'probe_only'}>{slot.executes ? 'Executes' : 'No executing route'}</span></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
      {#if slots.routes.truncated}<p class="list_note">More slots exist than this view shows.</p>{/if}
    {/if}
  </section>
</div>
