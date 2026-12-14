import { load_backend, type Backend } from './backend';
import { push_toast, dismiss_toast, type ToastItem } from './toast_queue';
import type {
  AboutInfo,
  Appearance,
  AskReply,
  AskStatus,
  AskTargets,
  CommandError,
  ConsoleSection,
  ConsoleSectionName,
  Density,
  DesktopSettings,
  ProjectRow,
  SearchEntry,
  SettingsPatch,
  StartPage,
  SupervisorAction,
  SupervisorSnapshot,
  TextSize,
} from './ui_contract';

export type ActivePage = 'welcome' | 'chat' | 'tasks' | 'console' | 'settings';
export type TaskFilter = 'all' | 'running' | 'blocked' | 'done';

export interface AskThreadItem {
  ask_id: string;
  harness: string;
  label: string;
  prompt: string;
  status: AskStatus;
  reply: AskReply | null;
}

export interface TaskWindowRoute {
  project_key: string;
  task_id: string;
}

export function parse_task_window_hash(hash: string): TaskWindowRoute | null {
  const match = /^#\/task\/([^/]+)\/([^/]+)$/.exec(hash);
  if (!match) return null;
  return { project_key: decodeURIComponent(match[1]), task_id: decodeURIComponent(match[2]) };
}

function as_command_error(error: unknown): CommandError {
  if (typeof error === 'object' && error !== null && 'code' in error && 'message' in error) {
    const obj = error as { code?: unknown; message?: unknown };
    return {
      code: String(obj.code ?? 'desktop_error'),
      message: String(obj.message ?? 'Operation failed.'),
    };
  }
  return {
    code: 'desktop_error',
    message: error instanceof Error ? error.message : String(error),
  };
}

export function apply_document_preferences(settings: {
  appearance: Appearance;
  density: Density;
  text_size: TextSize;
  reduce_motion: boolean;
}): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  if (settings.appearance === 'system') {
    root.removeAttribute('data-theme');
  } else {
    root.dataset.theme = settings.appearance;
  }
  root.dataset.density = settings.density;
  root.dataset.textSize = settings.text_size;
  root.dataset.reduceMotion = settings.reduce_motion ? 'true' : 'false';
}

export class DesktopAppStore {
  backend = $state<Backend | null>(null);
  ready = $state(false);
  settings = $state<DesktopSettings>({
    schema_version: 1,
    appearance: 'system',
    text_size: 'default',
    density: 'comfortable',
    reduce_motion: false,
    sidebar_collapsed: false,
    start_page: 'chat',
    project_folders: [],
    ask_confirmed_projects: [],
  });
  about = $state<AboutInfo | null>(null);
  projects = $state<ProjectRow[]>([]);
  active_project_key = $state<string | null>(null);
  snapshot = $state<SupervisorSnapshot | null>(null);

  page = $state<ActivePage>('welcome');
  selected_harness = $state<string>('claude');
  composer_draft = $state<string>('');
  ask_targets_data = $state<AskTargets | null>(null);
  ask_setup_running = $state<boolean>(false);
  asks_by_project = $state<Record<string, AskThreadItem[]>>({});
  active_ask_id = $state<string | null>(null);

  consent_prompt = $state<{ project_key: string; harness: string; label: string; prompt: string } | null>(null);
  discard_prompt = $state<{ on_confirm: () => void } | null>(null);

  task_filter = $state<TaskFilter>('all');
  selected_task_id = $state<string | null>(null);
  task_window_route = $state<TaskWindowRoute | null>(
    typeof window !== 'undefined' ? parse_task_window_hash(window.location.hash) : null,
  );

  console_section_name = $state<ConsoleSectionName>('overview');
  console_data = $state<ConsoleSection | null>(null);
  console_loading = $state<boolean>(false);

  switcher_open = $state<boolean>(false);
  switcher_query = $state<string>('');
  switcher_results = $state<SearchEntry[]>([]);
  shortcut_overlay_open = $state<boolean>(false);
  toasts = $state<ToastItem[]>([]);

  private unlisten_callbacks: Array<() => void> = [];
  private console_poll_timer: ReturnType<typeof setInterval> | null = null;

  get active_project(): ProjectRow | null {
    if (!this.active_project_key) return null;
    return this.projects.find((p) => p.project_key === this.active_project_key) ?? null;
  }

  get active_asks(): AskThreadItem[] {
    if (!this.active_project_key) return [];
    return this.asks_by_project[this.active_project_key] ?? [];
  }

  get is_demo(): boolean {
    return this.snapshot?.mode === 'demo';
  }

  push_error(error: unknown): void {
    const parsed = as_command_error(error);
    this.toasts = push_toast(this.toasts, { code: parsed.code, message: parsed.message });
  }

  dismiss_toast(id: string): void {
    this.toasts = dismiss_toast(this.toasts, id);
  }

  async init(): Promise<void> {
    try {
      const loaded = await load_backend();
      this.backend = loaded;
      const [settings_res, about_res] = await Promise.allSettled([
        loaded.invoke<DesktopSettings>('settings_get'),
        loaded.invoke<AboutInfo>('about_info'),
      ]);
      if (settings_res.status === 'fulfilled' && settings_res.value) {
        this.settings = settings_res.value;
        apply_document_preferences(this.settings);
      }
      if (about_res.status === 'fulfilled' && about_res.value) {
        this.about = about_res.value;
      }

      this.unlisten_callbacks = await Promise.all([
        loaded.listen('projects_changed', () => {
          void this.refresh_projects();
        }),
        loaded.listen('snapshot_changed', (payload) => {
          const data = payload as { project_key?: string } | null;
          if (data?.project_key && data.project_key === this.active_project_key) {
            void this.refresh_snapshot(data.project_key);
          }
        }),
        loaded.listen('ask_changed', (payload) => {
          const data = payload as { ask_id?: string } | null;
          if (data?.ask_id) {
            void this.refresh_ask(data.ask_id);
          }
        }),
        loaded.listen('console_changed', (payload) => {
          const data = payload as { project_key?: string } | null;
          if (data?.project_key && data.project_key === this.active_project_key && this.page === 'console') {
            void this.load_console_section(this.console_section_name);
          }
        }),
      ]);

      await this.refresh_projects();
      if (this.task_window_route) {
        this.active_project_key = this.task_window_route.project_key;
        this.selected_task_id = this.task_window_route.task_id;
        await this.refresh_snapshot(this.task_window_route.project_key);
      } else {
        if (this.settings.start_page === 'tasks') this.page = 'tasks';
        else if (this.settings.start_page === 'console') this.page = 'console';
        else this.page = 'welcome';
        if (this.active_project_key) {
          await Promise.all([
            this.refresh_snapshot(this.active_project_key),
            this.refresh_ask_targets(this.active_project_key),
          ]);
        }
      }
      this.ready = true;
    } catch (error) {
      this.push_error(error);
    }
  }

  destroy(): void {
    for (const unlisten of this.unlisten_callbacks) {
      unlisten();
    }
    this.unlisten_callbacks = [];
    if (this.console_poll_timer !== null) {
      clearInterval(this.console_poll_timer);
      this.console_poll_timer = null;
    }
  }

  async update_settings(patch: SettingsPatch): Promise<void> {
    this.settings = { ...this.settings, ...patch };
    apply_document_preferences(this.settings);
    if (!this.backend) return;
    try {
      this.settings = await this.backend.invoke<DesktopSettings>('settings_set', { patch });
      apply_document_preferences(this.settings);
    } catch (error) {
      this.push_error(error);
    }
  }

  async refresh_projects(): Promise<void> {
    if (!this.backend) return;
    try {
      const rows = await this.backend.invoke<ProjectRow[]>('projects_list');
      this.projects = rows;
      const active = rows.find((row) => row.active);
      if (active) {
        this.active_project_key = active.project_key;
      } else if (this.active_project_key && !rows.some((r) => r.project_key === this.active_project_key)) {
        this.active_project_key = null;
      }
    } catch (error) {
      this.push_error(error);
    }
  }

  async pick_project(): Promise<void> {
    if (!this.backend) return;
    try {
      const picked = await this.backend.invoke<ProjectRow | null>('project_pick');
      await this.refresh_projects();
      if (picked) {
        await this.select_project(picked.project_key);
      }
    } catch (error) {
      this.push_error(error);
    }
  }

  async select_project(project_key: string): Promise<void> {
    if (!this.backend) return;
    try {
      await this.backend.invoke('project_select', { project_key });
      this.active_project_key = project_key;
      this.selected_task_id = null;
      await Promise.all([
        this.refresh_projects(),
        this.refresh_snapshot(project_key),
        this.refresh_ask_targets(project_key),
      ]);
      if (this.page === 'console') {
        await this.load_console_section(this.console_section_name);
      }
    } catch (error) {
      this.push_error(error);
    }
  }

  async forget_project(project_key: string): Promise<void> {
    if (!this.backend) return;
    try {
      await this.backend.invoke('project_forget', { project_key });
      if (this.active_project_key === project_key) {
        this.active_project_key = null;
        this.snapshot = null;
        this.ask_targets_data = null;
      }
      await this.refresh_projects();
    } catch (error) {
      this.push_error(error);
    }
  }

  async daemon_start(project_key: string): Promise<void> {
    if (!this.backend) return;
    try {
      await this.backend.invoke('daemon_start', { project_key });
      await this.refresh_projects();
    } catch (error) {
      this.push_error(error);
    }
  }

  async daemon_stop(project_key: string): Promise<void> {
    if (!this.backend) return;
    try {
      await this.backend.invoke('daemon_stop', { project_key });
      await this.refresh_projects();
    } catch (error) {
      this.push_error(error);
    }
  }

  async refresh_snapshot(project_key: string): Promise<void> {
    if (!this.backend) return;
    try {
      const snap = await this.backend.invoke<SupervisorSnapshot>('tasks_snapshot', { project_key });
      if (project_key === this.active_project_key) {
        this.snapshot = snap;
      }
    } catch (error) {
      this.push_error(error);
    }
  }

  async submit_supervisor_action(action: SupervisorAction): Promise<void> {
    if (!this.backend || !this.active_project_key) return;
    try {
      await this.backend.invoke('supervisor_action', {
        project_key: this.active_project_key,
        action,
      });
    } catch (error) {
      this.push_error(error);
    }
  }

  async open_task_window(task_id: string): Promise<void> {
    if (!this.backend || !this.active_project_key) return;
    try {
      await this.backend.invoke('task_window_open', {
        project_key: this.active_project_key,
        task_id,
      });
    } catch (error) {
      this.push_error(error);
    }
  }

  async refresh_ask_targets(project_key: string): Promise<void> {
    if (!this.backend) return;
    try {
      const data = await this.backend.invoke<AskTargets>('ask_targets', { project_key });
      if (project_key === this.active_project_key) {
        this.ask_targets_data = data;
        const first_ready = data.targets.find((t) => t.available);
        if (first_ready && !data.targets.some((t) => t.harness === this.selected_harness && t.available)) {
          this.selected_harness = first_ready.harness;
        }
      }
    } catch (error) {
      this.push_error(error);
    }
  }

  async run_ask_setup(): Promise<void> {
    if (!this.backend || !this.active_project_key || this.ask_setup_running) return;
    this.ask_setup_running = true;
    try {
      await this.backend.invoke('ask_setup', { project_key: this.active_project_key });
      await Promise.all([
        this.refresh_projects(),
        this.refresh_ask_targets(this.active_project_key),
      ]);
    } catch (error) {
      this.push_error(error);
    } finally {
      this.ask_setup_running = false;
    }
  }

  async send_ask(prompt_override?: string): Promise<void> {
    if (!this.backend || !this.active_project_key) {
      this.push_error({ code: 'no_active_project', message: 'Open a project folder first.' });
      return;
    }
    const prompt = (prompt_override ?? this.composer_draft).trim();
    if (!prompt) return;
    const project = this.active_project;
    if (project && !project.ask_confirmed) {
      const target = this.ask_targets_data?.targets.find((t) => t.harness === this.selected_harness);
      this.consent_prompt = {
        project_key: project.project_key,
        harness: this.selected_harness,
        label: target?.label ?? this.selected_harness,
        prompt,
      };
      return;
    }
    await this.execute_ask_submit(this.active_project_key, this.selected_harness, prompt);
  }

  async confirm_and_send_ask(): Promise<void> {
    if (!this.backend || !this.consent_prompt) return;
    const { project_key, harness, prompt } = this.consent_prompt;
    this.consent_prompt = null;
    try {
      await this.backend.invoke('ask_confirm', { project_key });
      await this.refresh_projects();
      await this.execute_ask_submit(project_key, harness, prompt);
    } catch (error) {
      this.push_error(error);
    }
  }

  private async execute_ask_submit(project_key: string, harness: string, prompt: string): Promise<void> {
    if (!this.backend) return;
    try {
      const ask_id = await this.backend.invoke<string>('ask_submit', {
        project_key,
        harness,
        prompt,
      });
      this.composer_draft = '';
      const target = this.ask_targets_data?.targets.find((t) => t.harness === harness);
      const item: AskThreadItem = {
        ask_id,
        harness,
        label: target?.label ?? harness,
        prompt,
        status: {
          ask_id,
          project_key,
          harness,
          phase: 'submitting',
          end: null,
          end_code: null,
          truncated: false,
        },
        reply: null,
      };
      const existing = this.asks_by_project[project_key] ?? [];
      this.asks_by_project = {
        ...this.asks_by_project,
        [project_key]: [...existing, item],
      };
      this.active_ask_id = ask_id;
      this.page = 'chat';
      await this.refresh_ask(ask_id);
    } catch (error) {
      this.push_error(error);
    }
  }

  async cancel_ask(ask_id: string): Promise<void> {
    if (!this.backend) return;
    try {
      await this.backend.invoke('ask_cancel', { ask_id });
    } catch (error) {
      this.push_error(error);
    }
  }

  async refresh_ask(ask_id: string): Promise<void> {
    if (!this.backend) return;
    try {
      const status = await this.backend.invoke<AskStatus>('ask_status', { ask_id });
      const reply = await this.backend.invoke<AskReply>('ask_reply', { ask_id });
      const list = this.asks_by_project[status.project_key] ?? [];
      const updated = list.map((item) =>
        item.ask_id === ask_id ? { ...item, status, reply } : item,
      );
      this.asks_by_project = {
        ...this.asks_by_project,
        [status.project_key]: updated,
      };
    } catch (error) {
      this.push_error(error);
    }
  }

  navigate(next: ActivePage): void {
    const go = (): void => {
      this.page = next;
      if (next === 'console') {
        void this.load_console_section(this.console_section_name);
        this.start_console_polling();
      } else {
        this.stop_console_polling();
      }
      if (next === 'tasks' && this.active_project_key) {
        void this.refresh_snapshot(this.active_project_key);
      }
    };
    if (next === 'welcome' && this.composer_draft.trim().length > 0 && this.page !== 'welcome') {
      this.discard_prompt = {
        on_confirm: () => {
          this.composer_draft = '';
          this.discard_prompt = null;
          go();
        },
      };
      return;
    }
    go();
  }

  private start_console_polling(): void {
    this.stop_console_polling();
    this.console_poll_timer = setInterval(() => {
      if (this.page === 'console' && this.active_project_key) {
        void this.load_console_section(this.console_section_name);
      }
    }, 5000);
  }

  private stop_console_polling(): void {
    if (this.console_poll_timer !== null) {
      clearInterval(this.console_poll_timer);
      this.console_poll_timer = null;
    }
  }

  async load_console_section(section: ConsoleSectionName): Promise<void> {
    this.console_section_name = section;
    if (!this.backend || !this.active_project_key) return;
    this.console_loading = true;
    try {
      this.console_data = await this.backend.invoke<ConsoleSection>('console_section', {
        project_key: this.active_project_key,
        section,
      });
    } catch (error) {
      this.push_error(error);
    } finally {
      this.console_loading = false;
    }
  }

  async rerun_probe(): Promise<void> {
    if (!this.backend) return;
    try {
      await this.backend.invoke('probe_rerun');
      if (this.page === 'console') {
        await this.load_console_section(this.console_section_name);
      }
    } catch (error) {
      this.push_error(error);
    }
  }

  async open_switcher(): Promise<void> {
    this.switcher_open = true;
    this.switcher_query = '';
    await this.search_switcher('');
  }

  async search_switcher(query: string): Promise<void> {
    this.switcher_query = query;
    if (!this.backend) return;
    try {
      this.switcher_results = await this.backend.invoke<SearchEntry[]>('quick_search', { query });
    } catch (error) {
      this.push_error(error);
    }
  }

  async activate_search_entry(entry: SearchEntry): Promise<void> {
    this.switcher_open = false;
    if (entry.kind === 'task') {
      this.selected_task_id = entry.target;
      this.navigate('tasks');
      await this.submit_supervisor_action({ action: 'load_task', task_id: entry.target });
    } else if (entry.kind === 'project') {
      await this.select_project(entry.target);
    } else if (entry.kind === 'ask') {
      this.active_ask_id = entry.target;
      this.navigate('chat');
    } else if (entry.kind === 'action') {
      if (entry.target === 'new_chat') this.navigate('welcome');
      else if (entry.target === 'settings') this.navigate('settings');
      else if (entry.target === 'console') this.navigate('console');
      else if (entry.target === 'shortcut_overlay') this.shortcut_overlay_open = true;
      else if (entry.target === 'toggle_sidebar') {
        await this.update_settings({ sidebar_collapsed: !this.settings.sidebar_collapsed });
      } else if (entry.target === 'appearance:light') await this.update_settings({ appearance: 'light' });
      else if (entry.target === 'appearance:dark') await this.update_settings({ appearance: 'dark' });
      else if (entry.target === 'appearance:system') await this.update_settings({ appearance: 'system' });
    }
  }

  async open_external_link(url: string): Promise<void> {
    if (!this.backend) return;
    try {
      await this.backend.invoke('open_link', { url });
    } catch (error) {
      this.push_error(error);
    }
  }
}
