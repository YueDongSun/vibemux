export const MAX_VISIBLE_TOASTS = 4;

export interface ToastItem {
  id: string;
  code: string;
  message: string;
}

/// Inserts `toast` at the front of the queue and keeps at most 4 items.
export function push_toast(
  queue: ReadonlyArray<ToastItem>,
  toast: Omit<ToastItem, 'id'> & { id?: string },
): ToastItem[] {
  const id = toast.id ?? `${toast.code}_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`;
  const next: ToastItem = {
    id,
    code: toast.code,
    message: toast.message,
  };
  return [next, ...queue].slice(0, MAX_VISIBLE_TOASTS);
}

export function dismiss_toast(queue: ReadonlyArray<ToastItem>, id: string): ToastItem[] {
  return queue.filter((item) => item.id !== id);
}
