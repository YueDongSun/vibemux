import assert from 'node:assert/strict';
import test from 'node:test';

import { render_markdown } from '../src/lib/markdown_render.ts';

test('raw html is escaped', () => {
  const html = render_markdown('<script>alert(1)</script><img src=x onerror=alert(1)>');
  assert.ok(!html.includes('<script') && !html.includes('<img'));
  assert.ok(html.includes('&lt;script&gt;'));
});

test('only https, http, and mailto links survive', () => {
  for (const bad of ['javascript:alert(1)', 'data:image/png;base64,AA==', 'file:///C:/x', 'vbscript:x']) {
    assert.ok(!render_markdown(`[x](${bad})`).includes('href='), bad);
  }
  assert.ok(render_markdown('[x](https://example.com)').includes('href="https://example.com"'));
  assert.ok(render_markdown('[m](mailto:test@example.com)').includes('href="mailto:test@example.com"'));
});

test('images are not rendered', () => {
  assert.ok(!render_markdown('![a](https://example.com/a.png)').includes('<img'));
});

test('code fences are highlighted or escaped', () => {
  assert.ok(render_markdown('```rust\nfn main() {}\n```').includes('hljs'));
  assert.ok(render_markdown('```nosuchlang\n<b>x</b>\n```').includes('&lt;b&gt;'));
});

test('long lines and CJK pass through', () => {
  const long = 'a'.repeat(10_000);
  assert.ok(render_markdown(long).includes(long));
  assert.ok(render_markdown('主控工作台').includes('主控工作台'));
});
