import { expect, test } from 'vitest';

import { formatDuration } from './formatDuration';

test.each([
  [0, '0 min'],
  [59, '0 min'],
  [60, '1 min'],
  [3599, '59 min'],
  [3600, '1 h 0 min'],
  [36_300, '10 h 5 min'],
])('formats %i seconds as %s', (seconds, text) => {
  expect(formatDuration(seconds)).toBe(text);
});

test('keeps every whole minute of any duration up to two days', () => {
  for (let seconds = 0; seconds <= 172_800; seconds += 1) {
    const match = /^(?:(\d+) h )?(\d+) min$/.exec(formatDuration(seconds));
    const hours = Number(match?.[1] ?? 0);
    const minutes = Number(match?.[2]);
    if (minutes >= 60 || hours * 60 + minutes !== Math.floor(seconds / 60)) {
      expect.fail(`${seconds} s became ${formatDuration(seconds)}`);
    }
  }
});
