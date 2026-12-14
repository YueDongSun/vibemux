export type ShortcutAction =
  | 'quick_switcher'
  | 'new_chat'
  | 'toggle_sidebar'
  | 'settings'
  | 'shortcut_overlay'
  | 'close_overlay';

export interface KeyLike {
  key: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  isComposing: boolean;
}

export const SHORTCUTS: ReadonlyArray<{ keys: string; action: ShortcutAction; label: string }> = [
  { keys: 'Ctrl+K', action: 'quick_switcher', label: 'Quick switcher' },
  { keys: 'Ctrl+N', action: 'new_chat', label: 'New chat' },
  { keys: 'Ctrl+B', action: 'toggle_sidebar', label: 'Toggle sidebar' },
  { keys: 'Ctrl+,', action: 'settings', label: 'Settings' },
  { keys: 'Ctrl+/', action: 'shortcut_overlay', label: 'Keyboard shortcuts' },
  { keys: 'Esc', action: 'close_overlay', label: 'Close dialog' },
];

export function shortcut_for(event: KeyLike): ShortcutAction | null {
  if (event.isComposing) {
    return null;
  }
  if (!event.ctrlKey && !event.shiftKey && event.key === 'Escape') {
    return 'close_overlay';
  }
  if (!event.ctrlKey || event.shiftKey) {
    return null;
  }
  const lower = event.key.toLowerCase();
  if (lower === 'k') return 'quick_switcher';
  if (lower === 'n') return 'new_chat';
  if (lower === 'b') return 'toggle_sidebar';
  if (event.key === ',') return 'settings';
  if (event.key === '/') return 'shortcut_overlay';
  return null;
}

export function composer_key(event: KeyLike): 'send' | 'newline' | 'none' {
  if (event.isComposing) {
    return 'none';
  }
  if (event.key === 'Enter' && !event.ctrlKey) {
    return event.shiftKey ? 'newline' : 'send';
  }
  return 'none';
}

export function greeting(now: Date = new Date()): string {
  const hour = now.getHours();
  if (hour >= 5 && hour <= 11) {
    return 'Good morning';
  }
  if (hour >= 12 && hour <= 17) {
    return 'Good afternoon';
  }
  return 'Good evening';
}
