export const ASK_COPY = {
  setup_title: 'Ask Claude or Codex',
  setup_body:
    'VibeMux runs one turn of the harness and shows its reply; it cannot change files. Claude gets no tools, so it cannot open files and answers from your prompt and any CLAUDE.md files it loads; Codex can read this folder under a read-only sandbox. Setup writes .vibemux\\harness_dispatch.json with read-only routes for the Claude and Codex executables found on this machine, then restarts VibeMux for this folder.',
  setup_button: 'Enable Claude and Codex (read-only)',
  setup_running: 'Setting up Ask and restarting VibeMux…',
  replies_memory_note: "Replies live in the daemon's memory and are lost when it restarts.",
  composer_caption: 'Each message starts a new one-turn Ask',
  unverified_end: 'Ended without a verified finish; the reply may be incomplete.',
  cancelled_end: 'Cancelled.',
  old_daemon_note: 'This daemon is too old for Ask (needs Control v5).',
  tasks_old_daemon_note: 'This daemon is too old for the task list (needs Control v4).',
} as const;

export function turn_scope(harness_label: string): string {
  if (harness_label === 'Claude Code' || harness_label === 'claude') {
    return 'Its route gives it no tools: it cannot open or change files, and it answers from your prompt and any CLAUDE.md files it loads.';
  }
  if (harness_label === 'Codex' || harness_label === 'codex') {
    return 'It can read files in this folder under a read-only sandbox but cannot change them.';
  }
  return 'It runs read-only and cannot change files.';
}

export function confirm_body(harness_label: string, folder_name: string): string {
  return `VibeMux will run one ${harness_label} turn in ${folder_name}. ${turn_scope(harness_label)} It may use paid inference. VibeMux asks this once per folder.`;
}
