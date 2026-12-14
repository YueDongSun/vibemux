import MarkdownIt from 'markdown-it';
import hljs from 'highlight.js/lib/core';
import bash from 'highlight.js/lib/languages/bash';
import diff from 'highlight.js/lib/languages/diff';
import javascript from 'highlight.js/lib/languages/javascript';
import json from 'highlight.js/lib/languages/json';
import markdown_lang from 'highlight.js/lib/languages/markdown';
import powershell from 'highlight.js/lib/languages/powershell';
import python from 'highlight.js/lib/languages/python';
import rust from 'highlight.js/lib/languages/rust';
import ini from 'highlight.js/lib/languages/ini';
import typescript from 'highlight.js/lib/languages/typescript';
import yaml from 'highlight.js/lib/languages/yaml';

hljs.registerLanguage('bash', bash);
hljs.registerLanguage('sh', bash);
hljs.registerLanguage('powershell', powershell);
hljs.registerLanguage('ps1', powershell);
hljs.registerLanguage('rust', rust);
hljs.registerLanguage('rs', rust);
hljs.registerLanguage('typescript', typescript);
hljs.registerLanguage('ts', typescript);
hljs.registerLanguage('javascript', javascript);
hljs.registerLanguage('js', javascript);
hljs.registerLanguage('python', python);
hljs.registerLanguage('py', python);
hljs.registerLanguage('json', json);
hljs.registerLanguage('toml', ini);
hljs.registerLanguage('yaml', yaml);
hljs.registerLanguage('yml', yaml);
hljs.registerLanguage('diff', diff);
hljs.registerLanguage('markdown', markdown_lang);
hljs.registerLanguage('md', markdown_lang);

const ALLOWED_PROTOCOLS = new Set(['https:', 'http:', 'mailto:']);

function escape_html(text: string): string {
  return text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

const md = new MarkdownIt({
  html: false,
  linkify: false,
  typographer: false,
  breaks: true,
  highlight(str: string, lang: string): string {
    const clean_lang = lang.trim().toLowerCase();
    if (clean_lang && hljs.getLanguage(clean_lang)) {
      try {
        const result = hljs.highlight(str, { language: clean_lang, ignoreIllegals: true });
        return `<pre class="code_block" data-lang="${escape_html(clean_lang)}"><code class="hljs language-${escape_html(clean_lang)}">${result.value}</code></pre>`;
      } catch {
        // Fall through to escaped plain text.
      }
    }
    return `<pre class="code_block" data-lang="${escape_html(clean_lang || 'text')}"><code>${escape_html(str)}</code></pre>`;
  },
});

md.disable('image');

md.validateLink = (url: string): boolean => {
  const trimmed = url.trim();
  if (!trimmed) {
    return false;
  }
  try {
    const parsed = new URL(trimmed);
    return ALLOWED_PROTOCOLS.has(parsed.protocol);
  } catch {
    return false;
  }
};

export function render_markdown(source: string): string {
  return md.render(source);
}
