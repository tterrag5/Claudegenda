import { useLayoutEffect, type RefObject } from 'react';

/**
 * WebKitGTK keeps an old scrollTop when a scroll container's content shrinks below its height,
 * even after the scrollbar disappears—hiding content above the top with no way to scroll back.
 * Clamp scrollTop back into [0, max] after every commit.
 */
export function useClampScroll(ref: RefObject<HTMLElement | null>) {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const max = Math.max(0, el.scrollHeight - el.clientHeight);
    if (el.scrollTop > max) el.scrollTop = max;
  });
}

