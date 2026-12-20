import { todayFixture } from './fixtures/today';
import type { TodayView } from './generated/TodayView';
import { tauriInternals } from './tauri';

/**
 * Today's rows. In the app this asks the `today` command; in a browser it is the
 * synthetic fixture. The command's error text is a message of the app's own, not
 * window text, but it is shown as text like everything else.
 */
export async function loadToday(): Promise<TodayView> {
  const internals = tauriInternals();
  if (internals === undefined) {
    return todayFixture;
  }
  // The generated type is the contract of the command (`src-tauri/src/today.rs`).
  return (await internals.invoke('today')) as TodayView;
}
