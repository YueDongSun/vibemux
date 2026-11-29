/**
 * Visibility- and backoff-aware polling scheduler for the read-only web monitor.
 *
 * Pauses background timers while the document is hidden, wakes immediately
 * when the tab returns to visibility or network connectivity resumes, and
 * backs off exponentially on consecutive poll failures up to `max_ms`.
 */

export type poll_scheduler_options = {
  base_ms?: number;
  max_ms?: number;
  poll: () => Promise<boolean>;
  on_state?: (state: { failures: number; paused: boolean }) => void;
  window_target?: Pick<Window, 'addEventListener' | 'removeEventListener' | 'setTimeout' | 'clearTimeout'>;
  document_target?: Pick<Document, 'visibilityState' | 'addEventListener' | 'removeEventListener'>;
};

export type poll_scheduler = {
  start: () => void;
  stop: () => void;
  refresh_now: () => void;
  next_delay_ms: () => number;
};

export function backoff_delay_ms(base_ms: number, failures: number, max_ms: number): number {
  if (failures <= 0) return base_ms;
  const shift = Math.min(failures - 1, 5);
  return Math.min(base_ms * (1 << shift), max_ms);
}

export function create_poll_scheduler(options: poll_scheduler_options): poll_scheduler {
  const base_ms = options.base_ms ?? 5000;
  const max_ms = options.max_ms ?? 30000;
  const win = options.window_target ?? window;
  const doc = options.document_target ?? document;

  let running = false;
  let in_flight = false;
  let pending_immediate = false;
  let failures = 0;
  let timer: number | null = null;

  function is_hidden(): boolean {
    return doc.visibilityState === 'hidden';
  }

  function emit_state(): void {
    options.on_state?.({ failures, paused: is_hidden() });
  }

  function clear_timer(): void {
    if (timer !== null) {
      win.clearTimeout(timer);
      timer = null;
    }
  }

  function schedule_next(): void {
    clear_timer();
    if (!running || is_hidden()) {
      emit_state();
      return;
    }
    const delay = backoff_delay_ms(base_ms, failures, max_ms);
    emit_state();
    timer = win.setTimeout(() => {
      timer = null;
      void run_once();
    }, delay);
  }

  async function run_once(): Promise<void> {
    if (!running) return;
    if (in_flight) {
      pending_immediate = true;
      return;
    }
    clear_timer();
    in_flight = true;
    try {
      const ok = await options.poll();
      failures = ok ? 0 : Math.min(failures + 1, 8);
    } catch {
      failures = Math.min(failures + 1, 8);
    } finally {
      in_flight = false;
    }
    if (!running) return;
    if (pending_immediate && !is_hidden()) {
      pending_immediate = false;
      void run_once();
      return;
    }
    pending_immediate = false;
    schedule_next();
  }

  function on_visibility(): void {
    if (!running) return;
    if (is_hidden()) {
      clear_timer();
      emit_state();
    } else {
      failures = 0;
      void run_once();
    }
  }

  function on_online(): void {
    if (!running || is_hidden()) return;
    failures = 0;
    void run_once();
  }

  return {
    start() {
      if (running) return;
      running = true;
      failures = 0;
      doc.addEventListener('visibilitychange', on_visibility);
      win.addEventListener('online', on_online);
      if (is_hidden()) {
        emit_state();
      } else {
        void run_once();
      }
    },
    stop() {
      if (!running) return;
      running = false;
      pending_immediate = false;
      clear_timer();
      doc.removeEventListener('visibilitychange', on_visibility);
      win.removeEventListener('online', on_online);
    },
    refresh_now() {
      if (!running) return;
      failures = 0;
      void run_once();
    },
    next_delay_ms() {
      return backoff_delay_ms(base_ms, failures, max_ms);
    },
  };
}
