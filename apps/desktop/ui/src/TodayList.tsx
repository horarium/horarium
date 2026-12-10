import type { Activity } from './fixtures/today';
import { formatDuration } from './formatDuration';

export function TodayList({ activities }: { activities: readonly Activity[] }) {
  return (
    <main>
      <h1>Today</h1>
      <ul>
        {activities.map((activity) => (
          <li key={activity.id}>
            <span className="app">{activity.app}</span>
            {/* Untrusted window text (I8): only ever a text child. */}
            <span className="title">{activity.title}</span>
            <span className="duration">{formatDuration(activity.durationSeconds)}</span>
          </li>
        ))}
      </ul>
    </main>
  );
}
