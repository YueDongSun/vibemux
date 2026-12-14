/// The commands the Rust side exposes to the webview. The list mirrors
/// `crates/vibemux_desktop/src/command_names.rs`; a command that is not in
/// this list is denied by the app capability file.
export const COMMAND_NAMES = [
  'projects_list',
  'project_pick',
  'project_select',
  'project_forget',
  'daemon_start',
  'daemon_stop',
  'tasks_snapshot',
  'supervisor_action',
  'task_window_open',
  'ask_targets',
  'ask_setup',
  'ask_confirm',
  'ask_submit',
  'ask_cancel',
  'ask_status',
  'ask_reply',
  'console_section',
  'probe_rerun',
  'quick_search',
  'open_link',
  'settings_get',
  'settings_set',
  'about_info',
] as const;

export type CommandName = (typeof COMMAND_NAMES)[number];

/// Events the Rust side emits to the webview. They carry no vendor text.
export type UiEventName =
  | 'projects_changed'
  | 'snapshot_changed'
  | 'ask_changed'
  | 'console_changed';

export type Appearance = 'system' | 'light' | 'dark';
export type TextSize = 'small' | 'default' | 'large';
export type Density = 'comfortable' | 'compact';
export type StartPage = 'chat' | 'tasks' | 'console';

export interface DesktopSettings {
  schema_version: number;
  appearance: Appearance;
  text_size: TextSize;
  density: Density;
  reduce_motion: boolean;
  sidebar_collapsed: boolean;
  start_page: StartPage;
  project_folders: string[];
  ask_confirmed_projects: string[];
}

export interface SettingsPatch {
  appearance?: Appearance;
  text_size?: TextSize;
  density?: Density;
  reduce_motion?: boolean;
  sidebar_collapsed?: boolean;
  start_page?: StartPage;
}

export interface AboutInfo {
  app_version: string;
  webview_version: string;
}

export type DaemonState =
  | 'stopped'
  | 'starting'
  | 'running'
  | 'stopping'
  | 'unreachable'
  | 'recoverable';

export interface ProjectRow {
  project_key: string;
  name: string;
  daemon: DaemonState;
  code: string | null;
  missing: boolean;
  active: boolean;
  ask_confirmed: boolean;
}

export interface ConnectionState {
  status: 'connected' | 'connecting' | 'disconnected' | 'unavailable';
  detail: string | null;
  code: string | null;
}

export interface ArtifactView {
  artifact_id: string;
  name: string;
  kind: string;
  state: string;
  sha256: string | null;
  size_bytes: number | null;
  media_type: string | null;
}

export interface TerminalCandidate {
  plugin_id: string;
  pane_id: string;
  instance_id: string;
  display_name: string;
}

export interface TerminalView {
  status: string;
  binding_id: string | null;
  plugin_id: string | null;
  pane_id: string | null;
  instance_id: string | null;
  checked_at: string | null;
  candidates: TerminalCandidate[];
}

export interface RunView {
  run_id: string;
  harness: string;
  role: string;
  state: string;
  worktree: string;
  branch: string;
  artifacts: ArtifactView[];
  terminal: TerminalView;
}

export interface TaskEventView {
  event_id: string;
  sequence: number;
  kind: string;
  occurred_at: string;
  run_id: string | null;
  summary: string;
}

export interface TaskView {
  task_id: string;
  title: string;
  state: string;
  executor: string;
  latest_update: string;
  latest_sequence: number;
  detail_revision: number;
  needs_detail_refresh: boolean;
  has_more_runs: boolean;
  has_more_artifacts: boolean;
  has_more_events: boolean;
  runs: RunView[];
  recent_events: TaskEventView[];
}

export interface SupervisorSnapshot {
  project_id: string;
  project_name: string;
  coordinator: string | null;
  connection: ConnectionState;
  tasks: TaskView[];
  next_cursor: string | null;
  observed_at: string | null;
  mode: 'live' | 'demo';
}

export type SupervisorAction =
  | { action: 'refresh' }
  | { action: 'load_more_tasks'; cursor: string }
  | { action: 'load_task'; task_id: string }
  | { action: 'inspect_terminal'; task_id: string; run_id: string }
  | {
      action: 'link_terminal';
      task_id: string;
      run_id: string;
      plugin_id: string;
      pane_id: string;
      instance_id: string;
    }
  | { action: 'focus_terminal'; binding_id: string }
  | { action: 'unlink_terminal'; binding_id: string };

export interface AskTarget {
  harness: string;
  label: string;
  available: boolean;
  reason: string | null;
}

export interface AskTargets {
  targets: AskTarget[];
  setup_offered: boolean;
  code: string | null;
}

export interface AskStatus {
  ask_id: string;
  project_key: string;
  harness: string;
  phase: string;
  end: string | null;
  end_code: string | null;
  truncated: boolean;
}

export interface AskReply {
  reply: string;
  truncated: boolean;
}

export type ConsoleSectionName =
  | 'overview'
  | 'harnesses'
  | 'workspace'
  | 'tasks'
  | 'daemon'
  | 'sessions'
  | 'decisions';

export type SectionDto<T> =
  | { state: 'waiting' }
  | { state: 'loaded'; data: T }
  | { state: 'unavailable'; code: string; hint: string };

export interface ConsoleSection {
  section: ConsoleSectionName;
  observed_at: string | null;
  body: Record<string, unknown>;
}

export interface SearchEntry {
  kind: string;
  label: string;
  detail: string;
  target: string;
}

export interface CommandError {
  code: string;
  message: string;
}
