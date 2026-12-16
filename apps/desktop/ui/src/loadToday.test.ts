// @vitest-environment jsdom
import { afterEach, expect, test, vi } from 'vitest';

import { todayFixture } from './fixtures/today';
import { loadToday } from './loadToday';

afterEach(() => {
  Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
});

test('reads the synthetic fixture in an ordinary browser', async () => {
  expect(await loadToday()).toBe(todayFixture);
});

test('asks the today command inside the app', async () => {
  const today = { totalSeconds: 60, rows: [] };
  const invoke = vi.fn(() => Promise.resolve(today));
  Object.defineProperty(window, '__TAURI_INTERNALS__', { value: { invoke }, configurable: true });

  expect(await loadToday()).toBe(today);
  expect(invoke).toHaveBeenCalledWith('today');
});
