import type { Backend } from './backend';
import type {
  AboutInfo,
  AskReply,
  AskStatus,
  AskTargets,
  CommandName,
  ConsoleSection,
  ConsoleSectionName,
  DesktopSettings,
  ProjectRow,
  SearchEntry,
  SettingsPatch,
  SupervisorSnapshot,
  UiEventName,
} from './ui_contract';

/// Marker string that must never appear in a production bundle. The
/// fixture guard test fails the build when it does.
export const FIXTURE_MARKER = 'VIBEMUX_FIXTURE_DATA';

/// Every fixture payload carries this label so the UI can show a DEMO tag.
export const FIXTURE_MODE = 'demo';

export interface FixtureEnvelope {
  mode: typeof FIXTURE_MODE;
  marker: string;
  command: string;
  data: unknown;
}

/// Wraps demo data in the labeled envelope.
export function fixture_payload(command: string, data: unknown = null): FixtureEnvelope {
  return { mode: FIXTURE_MODE, marker: FIXTURE_MARKER, command, data };
}

function query_param(name: string): string | null {
  if (typeof window === 'undefined') {
    return null;
  }
  return new URLSearchParams(window.location.search).get(name);
}

/// The demo backend for `vite --mode fixture`.
export function fixture_backend(): Backend {
  const scene = query_param('scene') ?? 'welcome';
  const appearance_param = query_param('appearance');
  let settings: DesktopSettings = {
    schema_version: 1,
    appearance:
      appearance_param === 'light' || appearance_param === 'dark' ? appearance_param : 'system',
    text_size: 'default',
    density: 'comfortable',
    reduce_motion: false,
    sidebar_collapsed: false,
    start_page:
      scene === 'tasks_panel' ? 'tasks' : scene === 'console' ? 'console' : 'chat',
    project_folders: ['C:\\Projects\\VibeMux', 'C:\\Projects\\N_qubit'],
    ask_confirmed_projects: ['C:\\Projects\\VibeMux'],
  };

  let active_key = 'demo_vibemux_0001';
  const listeners = new Map<UiEventName, Set<(payload: unknown) => void>>();

  function emit(event: UiEventName, payload: unknown): void {
    const handlers = listeners.get(event);
    if (!handlers) return;
    for (const handler of handlers) {
      handler(payload);
    }
  }

  const demo_projects: ProjectRow[] = [
    {
      project_key: 'demo_vibemux_0001',
      name: 'VibeMux',
      daemon: scene === 'daemon_stopped' ? 'stopped' : 'running',
      code: scene === 'daemon_stopped' ? 'daemon_not_running' : null,
      missing: false,
      active: true,
      ask_confirmed: true,
    },
    {
      project_key: 'demo_nqubit_0002',
      name: 'N_qubit',
      daemon: 'stopped',
      code: 'daemon_not_running',
      missing: false,
      active: false,
      ask_confirmed: false,
    },
  ];

  const demo_snapshot: SupervisorSnapshot = {
    project_id: '00000000-0000-4000-8000-000000000001',
    project_name: 'VibeMux',
    coordinator: null,
    connection:
      scene === 'daemon_stopped'
        ? {
            status: 'unavailable',
            detail: 'The local daemon is not running.',
            code: 'daemon_not_running',
          }
        : { status: 'connected', detail: null, code: null },
    tasks: [
      {
        task_id: '11111111-1111-4111-8111-111111111111',
        title: 'Audit probe cache staleness',
        state: 'running',
        executor: 'Claude Code',
        latest_update: new Date().toISOString(),
        latest_sequence: 12,
        detail_revision: 3,
        needs_detail_refresh: false,
        has_more_runs: false,
        has_more_artifacts: false,
        has_more_events: false,
        runs: [
          {
            run_id: '22222222-2222-4222-8222-222222222222',
            harness: 'claude',
            role: 'worker',
            state: 'running',
            worktree: '.vibemux/worktrees/run_22222222',
            branch: 'feat/probe-cache-audit',
            artifacts: [
              {
                artifact_id: '33333333-3333-4333-8333-333333333333',
                name: 'probe_audit_summary.md',
                kind: 'report',
                state: 'ready',
                sha256: 'a94a8fe5ccb19ba61c4c0873d391e987982fbbd3',
                size_bytes: 2048,
                media_type: 'text/markdown',
              },
            ],
            terminal: {
              status: 'unlinked',
              binding_id: null,
              plugin_id: null,
              pane_id: null,
              instance_id: null,
              checked_at: null,
              candidates: [],
            },
          },
        ],
        recent_events: [
          {
            event_id: '44444444-4444-4444-8444-444444444444',
            sequence: 12,
            kind: 'run_started',
            occurred_at: new Date().toISOString(),
            run_id: '22222222-2222-4222-8222-222222222222',
            summary: 'Claude worker run admitted',
          },
        ],
      },
      {
        task_id: '55555555-5555-4555-8555-555555555555',
        title: 'Verify ADR 040 stream framing',
        state: 'succeeded',
        executor: 'Codex',
        latest_update: new Date(Date.now() - 120_000).toISOString(),
        latest_sequence: 9,
        detail_revision: 2,
        needs_detail_refresh: false,
        has_more_runs: false,
        has_more_artifacts: false,
        has_more_events: false,
        runs: [],
        recent_events: [],
      },
    ],
    next_cursor: null,
    observed_at: new Date().toISOString(),
    mode: 'demo',
  };

  const ask_store = new Map<string, { status: AskStatus; reply: AskReply }>();
  if (scene === 'chat_running' || scene === 'chat_reply') {
    const ask_id = '99999999-9999-4999-8999-999999999999';
    ask_store.set(ask_id, {
      status: {
        ask_id,
        project_key: active_key,
        harness: 'claude',
        phase: scene === 'chat_running' ? 'running' : 'finished',
        end: scene === 'chat_running' ? null : 'completed',
        end_code: null,
        truncated: false,
      },
      reply: {
        reply:
          scene === 'chat_running'
            ? ''
            : 'The probe cache is written by `vibemux_probe --write-cache` and read at daemon startup.\n\n```rust\nlet report = vibemux_probe::cache::load_cache(&path)?;\n```',
        truncated: false,
      },
    });
  }

  return {
    async invoke<T>(command: CommandName, args?: Record<string, unknown>): Promise<T> {
      const marker_check = FIXTURE_MARKER;
      void marker_check;
      switch (command) {
        case 'settings_get':
          return settings as unknown as T;
        case 'settings_set': {
          const patch = (args?.patch ?? {}) as SettingsPatch;
          settings = { ...settings, ...patch };
          return settings as unknown as T;
        }
        case 'about_info':
          return { app_version: '0.2.0-alpha.1', webview_version: 'demo' } satisfies AboutInfo as unknown as T;
        case 'projects_list':
          return demo_projects.map((p) => ({ ...p, active: p.project_key === active_key })) as unknown as T;
        case 'project_select': {
          active_key = String(args?.project_key ?? active_key);
          emit('projects_changed', { event: 'projects_changed' });
          emit('snapshot_changed', { event: 'snapshot_changed', project_key: active_key, revision: 3 });
          return undefined as unknown as T;
        }
        case 'tasks_snapshot':
          return demo_snapshot as unknown as T;
        case 'ask_targets': {
          const targets: AskTargets =
            scene === 'chat_setup'
              ? {
                  targets: [
                    { harness: 'claude', label: 'Claude Code', available: false, reason: 'Ask is not set up in this folder yet.' },
                    { harness: 'codex', label: 'Codex', available: false, reason: 'Ask is not set up in this folder yet.' },
                  ],
                  setup_offered: true,
                  code: 'harness_dispatch_unconfigured',
                }
              : {
                  targets: [
                    { harness: 'claude', label: 'Claude Code', available: true, reason: null },
                    { harness: 'codex', label: 'Codex', available: true, reason: null },
                    { harness: 'open_code', label: 'OpenCode', available: false, reason: 'Probe-only in Ask; ACP routes stay probe-only.' },
                  ],
                  setup_offered: false,
                  code: null,
                };
          return targets as unknown as T;
        }
        case 'ask_submit': {
          const ask_id = crypto.randomUUID();
          ask_store.set(ask_id, {
            status: {
              ask_id,
              project_key: active_key,
              harness: String(args?.harness ?? 'claude'),
              phase: 'finished',
              end: 'completed',
              end_code: null,
              truncated: false,
            },
            reply: {
              reply: 'Demo reply from the fixture backend.',
              truncated: false,
            },
          });
          emit('ask_changed', { event: 'ask_changed', ask_id, phase: 'finished' });
          return ask_id as unknown as T;
        }
        case 'ask_status': {
          const ask_id = String(args?.ask_id ?? '');
          return (ask_store.get(ask_id)?.status ?? {
            ask_id,
            project_key: active_key,
            harness: 'claude',
            phase: 'finished',
            end: 'completed',
            end_code: null,
            truncated: false,
          }) as unknown as T;
        }
        case 'ask_reply': {
          const ask_id = String(args?.ask_id ?? '');
          return (ask_store.get(ask_id)?.reply ?? { reply: '', truncated: false }) as unknown as T;
        }
        case 'console_section': {
          const section = String(args?.section ?? 'overview') as ConsoleSectionName;
          const result: ConsoleSection = {
            section,
            observed_at: new Date().toISOString(),
            body: {
              folder_name: 'VibeMux',
              connection: demo_snapshot.connection,
              agents: [],
              workspace: {
                state: 'loaded',
                data: {
                  current_branch: 'main',
                  head: '147016ed',
                  baseline: 'origin/main',
                  ahead: 0,
                  behind: 0,
                  staged: 0,
                  unstaged: 0,
                  untracked: 0,
                  change_detection: 'normal',
                  branches: [],
                  worktrees: [],
                },
              },
            },
          };
          return result as unknown as T;
        }
        case 'quick_search': {
          const entries: SearchEntry[] = [
            { kind: 'task', label: 'Audit probe cache staleness', detail: 'Claude Code', target: '11111111-1111-4111-8111-111111111111' },
            { kind: 'project', label: 'VibeMux', detail: 'project', target: 'demo_vibemux_0001' },
            { kind: 'action', label: 'New chat', detail: 'action', target: 'new_chat' },
            { kind: 'action', label: 'Settings', detail: 'action', target: 'settings' },
          ];
          return entries as unknown as T;
        }
        default:
          return fixture_payload(command) as unknown as T;
      }
    },
    async listen(event: UiEventName, handler: (payload: unknown) => void): Promise<() => void> {
      let set = listeners.get(event);
      if (!set) {
        set = new Set();
        listeners.set(event, set);
      }
      set.add(handler);
      return () => {
        set?.delete(handler);
      };
    },
  };
}
