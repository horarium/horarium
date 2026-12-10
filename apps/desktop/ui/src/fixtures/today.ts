import activities from './today.json';

// TODO(#67): replace with the type generated from Rust.
export interface Activity {
  /** Unique within a list: the same app and title can appear in several rows. */
  id: number;
  app: string;
  title: string;
  durationSeconds: number;
}

/** Synthetic data: none of these titles or applications comes from a real record. */
export const todayFixture: readonly Activity[] = activities;
