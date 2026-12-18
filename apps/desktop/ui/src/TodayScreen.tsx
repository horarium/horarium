import { useEffect, useState } from 'react';

import type { TodayView } from './generated/TodayView';
import { loadToday } from './loadToday';
import { TodayList } from './TodayList';

/** How often the list is read again while the window is open. */
export const REFRESH_MS = 60_000;

type Loaded =
  | { kind: 'loading' }
  | { kind: 'ready'; today: TodayView; staleReason: string | null }
  | { kind: 'failed'; message: string };

function describe(error: unknown): string {
  return typeof error === 'string' ? error : 'Cannot read today’s activity';
}

/**
 * Shows the day. It reads when the window opens, when it becomes visible again
 * and every {@link REFRESH_MS} while it is visible. A failed read keeps the
 * last list that was read and notes that the list may be out of date.
 */
export function TodayScreen({ load = loadToday }: { load?: () => Promise<TodayView> }) {
  const [state, setState] = useState<Loaded>({ kind: 'loading' });

  useEffect(() => {
    let current = true;
    // The timer and a visibility change can overlap reads; only the newest applies.
    let newest = 0;
    const refresh = () => {
      const read = ++newest;
      load().then(
        (today) => {
          if (current && read === newest) setState({ kind: 'ready', today, staleReason: null });
        },
        (error: unknown) => {
          if (current && read === newest) {
            setState((before) =>
              before.kind === 'ready'
                ? { kind: 'ready', today: before.today, staleReason: describe(error) }
                : { kind: 'failed', message: describe(error) },
            );
          }
        },
      );
    };
    const onVisible = () => {
      if (document.visibilityState === 'visible') refresh();
    };
    refresh();
    // A hidden window is read again by onVisible when it comes back.
    const timer = window.setInterval(onVisible, REFRESH_MS);
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      current = false;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [load]);

  if (state.kind === 'ready') {
    return (
      <>
        <TodayList today={state.today} />
        {/* Stays mounted so screen readers announce the note when it appears. */}
        <div role="status">
          {state.staleReason !== null ? (
            // The reason is untrusted (I8): only ever a text child.
            <p className="stale">Could not update: {state.staleReason}</p>
          ) : null}
        </div>
      </>
    );
  }
  return (
    <main>
      <h1>Today</h1>
      <p className="empty">{state.kind === 'loading' ? 'Loading…' : state.message}</p>
    </main>
  );
}
