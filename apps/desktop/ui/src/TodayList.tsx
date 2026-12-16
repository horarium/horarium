import { formatDuration } from './formatDuration';
import type { TodayView } from './generated/TodayView';

/** What the window says when there is nothing to list. */
export const EMPTY_TEXT = 'Nothing recorded yet today';

export function TodayList({ today }: { today: TodayView }) {
  return (
    <main>
      <h1>Today</h1>
      <p className="total">{formatDuration(today.totalSeconds)}</p>
      {today.rows.length === 0 ? (
        <p className="empty">{EMPTY_TEXT}</p>
      ) : (
        <ul>
          {today.rows.map((row, index) => (
            // The rows are replaced as a whole on every refresh, never reordered in place.
            <li key={index}>
              <span className="app">{row.app}</span>
              {/* Untrusted window text (I8): only ever a text child. */}
              <span className="title">{row.title ?? ''}</span>
              <span className="duration">{formatDuration(row.durationSeconds)}</span>
            </li>
          ))}
        </ul>
      )}
    </main>
  );
}
