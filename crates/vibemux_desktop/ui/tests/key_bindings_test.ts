import assert from 'node:assert/strict';
import test from 'node:test';

import { composer_key, greeting, SHORTCUTS, shortcut_for } from '../src/lib/key_bindings.ts';

test('enter during composition does nothing', () => {
  assert.equal(composer_key({ key: 'Enter', ctrlKey: false, shiftKey: false, isComposing: true }), 'none');
  assert.equal(shortcut_for({ key: 'k', ctrlKey: true, shiftKey: false, isComposing: true }), null);
});

test('enter sends and shift-enter adds a line', () => {
  assert.equal(composer_key({ key: 'Enter', ctrlKey: false, shiftKey: false, isComposing: false }), 'send');
  assert.equal(composer_key({ key: 'Enter', ctrlKey: false, shiftKey: true, isComposing: false }), 'newline');
});

test('each chord maps to one action', () => {
  const keys = SHORTCUTS.map((item) => item.keys);
  assert.equal(new Set(keys).size, keys.length);
  assert.equal(shortcut_for({ key: 'k', ctrlKey: true, shiftKey: false, isComposing: false }), 'quick_switcher');
  assert.equal(shortcut_for({ key: 'Escape', ctrlKey: false, shiftKey: false, isComposing: false }), 'close_overlay');
});

test('greeting follows local time', () => {
  assert.equal(greeting(new Date(2026, 9, 24, 5, 0)), 'Good morning');
  assert.equal(greeting(new Date(2026, 9, 24, 11, 59)), 'Good morning');
  assert.equal(greeting(new Date(2026, 9, 24, 12, 0)), 'Good afternoon');
  assert.equal(greeting(new Date(2026, 9, 24, 18, 0)), 'Good evening');
  assert.equal(greeting(new Date(2026, 9, 24, 4, 59)), 'Good evening');
});
