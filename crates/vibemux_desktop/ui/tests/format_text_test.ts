import assert from 'node:assert/strict';
import test from 'node:test';

import { relative_time, short_id } from '../src/lib/format_text.ts';

test('relative_time formats seconds, minutes, hours, and days', () => {
  const now = new Date('2026-10-24T12:00:00Z');
  assert.equal(relative_time('2026-10-24T11:59:30Z', now), 'now');
  assert.equal(relative_time('2026-10-24T11:58:00Z', now), '2m');
  assert.equal(relative_time('2026-10-24T11:00:00Z', now), '1h');
  assert.equal(relative_time('2026-10-21T12:00:00Z', now), '3d');
});

test('short_id truncates to 8 characters', () => {
  assert.equal(short_id('1234567890abcdef'), '12345678');
});
