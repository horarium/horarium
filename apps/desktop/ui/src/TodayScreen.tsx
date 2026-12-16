import { useEffect, useState } from 'react';

import type { TodayView } from './generated/TodayView';
import { loadToday } from './loadToday';
import { TodayList } from './TodayList';

/** How often the list is read again while the window is open. */
export const REFRESH_MS = 60_000;

type Loaded =
  { kind: 'loading' } | { kind: 'ready'; today: TodayView } | { kind: 'failed'; message: string };

function describe(error: unknown): string {
  return typeof error === 'string' ? error : 'Cannot read today’s activity';
}

/**
 * Shows the day. It reads when the window opens, when it becomes visible again
 * and every {@link REFRESH_MS} while it is visible. A failed read keeps the
 * last list that was read.
 */
export function TodayScreen({ load = loadToday }: { load?: () => Promise<TodayView> }) {
  const [state, setState] = useState<Loaded>({ kind: 'loading' });

  useEffect(() => {
    let current = true;
    const refresh = () => {
      load().then(
        (today) => {
          if (current) setState({ kind: 'ready', today });
        },
        (error: unknown) => {
          if (current) {
            setState((before) =>
              before.kind === 'ready' ? before : { kind: 'failed', message: describe(error) },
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
    return <TodayList today={state.today} />;
  }
  return (
    <main>
      <h1>Today</h1>
      <p className="empty">{state.kind === 'loading' ? 'Loading…' : state.message}</p>
    </main>
  );
}
