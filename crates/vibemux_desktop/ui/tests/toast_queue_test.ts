import assert from 'node:assert/strict';
import test from 'node:test';

import { dismiss_toast, MAX_VISIBLE_TOASTS, push_toast, type ToastItem } from '../src/lib/toast_queue.ts';

test('push_toast keeps newest first and caps at four items', () => {
  let queue: ToastItem[] = [];
  for (let i = 1; i <= 6; i += 1) {
    queue = push_toast(queue, { id: `t_${i}`, code: `err_${i}`, message: `msg ${i}` });
  }
  assert.equal(queue.length, MAX_VISIBLE_TOASTS);
  assert.deepEqual(
    queue.map((item) => item.id),
    ['t_6', 't_5', 't_4', 't_3'],
  );
  assert.equal(dismiss_toast(queue, 't_5').length, 3);
});
