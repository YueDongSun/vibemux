import assert from 'node:assert/strict';
import test from 'node:test';
import { backoff_delay_ms, create_poll_scheduler } from '../src/poll_scheduler.ts';

function fake_env(initial_hidden = false) {
  const doc_listeners = new Map<string, Set<() => void>>();
  const win_listeners = new Map<string, Set<() => void>>();
  const timers: Array<{ id: number; delay: number; fn: () => void; cleared: boolean }> = [];
  let next_id = 1;
  let visibilityState: DocumentVisibilityState = initial_hidden ? 'hidden' : 'visible';

  const document_target = {
    get visibilityState() {
      return visibilityState;
    },
    addEventListener(name: string, fn: () => void) {
      if (!doc_listeners.has(name)) doc_listeners.set(name, new Set());
      doc_listeners.get(name)!.add(fn);
    },
    removeEventListener(name: string, fn: () => void) {
      doc_listeners.get(name)?.delete(fn);
    },
  };
  const window_target = {
    addEventListener(name: string, fn: () => void) {
      if (!win_listeners.has(name)) win_listeners.set(name, new Set());
      win_listeners.get(name)!.add(fn);
    },
    removeEventListener(name: string, fn: () => void) {
      win_listeners.get(name)?.delete(fn);
    },
    setTimeout(fn: () => void, delay: number) {
      const entry = { id: next_id++, delay, fn, cleared: false };
      timers.push(entry);
      return entry.id as unknown as ReturnType<typeof setTimeout>;
    },
    clearTimeout(id: ReturnType<typeof setTimeout>) {
      const entry = timers.find((item) => item.id === (id as unknown as number));
      if (entry) entry.cleared = true;
    },
  };

  return {
    document_target,
    window_target,
    timers,
    active_timers: () => timers.filter((item) => !item.cleared),
    set_hidden(hidden: boolean) {
      visibilityState = hidden ? 'hidden' : 'visible';
      for (const fn of doc_listeners.get('visibilitychange') ?? []) fn();
    },
    emit_online() {
      for (const fn of win_listeners.get('online') ?? []) fn();
    },
  };
}

test('exponential backoff scales from base to cap cleanly', () => {
  assert.equal(backoff_delay_ms(5000, 0, 30000), 5000);
  assert.equal(backoff_delay_ms(5000, 1, 30000), 5000);
  assert.equal(backoff_delay_ms(5000, 2, 30000), 10000);
  assert.equal(backoff_delay_ms(5000, 3, 30000), 20000);
  assert.equal(backoff_delay_ms(5000, 4, 30000), 30000);
  assert.equal(backoff_delay_ms(5000, 8, 30000), 30000);
});

test('scheduler backs off on failures, pauses while hidden, and refreshes immediately on resume', async () => {
  const env = fake_env(false);
  let should_succeed = false;
  let polls = 0;
  const scheduler = create_poll_scheduler({
    base_ms: 5000,
    max_ms: 30000,
    poll: async () => {
      polls += 1;
      return should_succeed;
    },
    window_target: env.window_target as unknown as Window,
    document_target: env.document_target as unknown as Document,
  });

  scheduler.start();
  await Promise.resolve();
  assert.equal(polls, 1);
  assert.equal(env.active_timers().at(-1)?.delay, 5000);

  // Fire second failing poll -> 10s backoff
  const second_timer = env.active_timers().at(-1)!;
  second_timer.cleared = true;
  second_timer.fn();
  await Promise.resolve();
  assert.equal(polls, 2);
  assert.equal(env.active_timers().at(-1)?.delay, 10000);

  // Hide tab -> timer cleared
  env.set_hidden(true);
  assert.equal(env.active_timers().length, 0);

  // Show tab -> immediate poll, resets backoff on success
  should_succeed = true;
  env.set_hidden(false);
  await Promise.resolve();
  assert.equal(polls, 3);
  assert.equal(scheduler.next_delay_ms(), 5000);

  scheduler.stop();
  assert.equal(env.active_timers().length, 0);
});
