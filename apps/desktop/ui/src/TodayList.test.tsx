// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, test } from 'vitest';

import { todayFixture } from './fixtures/today';
import { EMPTY_TEXT, TodayList } from './TodayList';

afterEach(cleanup);

test('lists the fixture with total, application, title and duration', () => {
  const { container } = render(<TodayList today={todayFixture} />);

  expect(container.querySelector('.total')?.textContent).toBe('2 h 32 min');
  const rows = screen.getAllByRole('listitem');
  expect(rows).toHaveLength(todayFixture.rows.length);
  expect(rows[0]?.textContent).toContain('Example Editor');
  expect(rows[0]?.textContent).toContain('timeline.rs — sample-project');
  expect(rows[0]?.textContent).toContain('1 h 31 min');
});

test('shows the right duration on every fixture row', () => {
  render(<TodayList today={todayFixture} />);

  const durations = screen
    .getAllByRole('listitem')
    .map((row) => row.querySelector('.duration')?.textContent);
  expect(durations).toEqual(['1 h 31 min', '42 min', '15 min', '4 min']);
});

test('says that nothing is recorded yet when there are no rows', () => {
  render(<TodayList today={{ totalSeconds: 0, rows: [] }} />);

  expect(screen.getByText(EMPTY_TEXT)).toBeTruthy();
  expect(screen.queryAllByRole('listitem')).toHaveLength(0);
});

test.each([
  [0, '0 min'],
  [59 * 60, '59 min'],
  [3600, '1 h 0 min'],
  [10 * 3600 + 5 * 60, '10 h 5 min'],
])('shows %i seconds of a row as %s', (durationSeconds, text) => {
  render(
    <TodayList
      today={{ totalSeconds: durationSeconds, rows: [{ app: 'A', title: 'T', durationSeconds }] }}
    />,
  );

  expect(screen.getByRole('listitem').querySelector('.duration')?.textContent).toBe(text);
});

test('shows a hostile title as literal text and injects no element (I8)', () => {
  const title = '<img src=x onerror=alert(1)>';
  const { container } = render(
    <TodayList today={{ totalSeconds: 60, rows: [{ app: title, title, durationSeconds: 60 }] }} />,
  );

  expect(screen.getAllByText(title)).toHaveLength(2);
  expect(container.querySelector('img')).toBeNull();
});

test('lists rows with the same application and title separately', () => {
  const row = { app: 'Example Editor', title: 'notes.md', durationSeconds: 60 };
  render(<TodayList today={{ totalSeconds: 120, rows: [row, row] }} />);

  expect(screen.getAllByRole('listitem')).toHaveLength(2);
});

test('lists a row without a title', () => {
  render(
    <TodayList
      today={{ totalSeconds: 60, rows: [{ app: 'Example', title: null, durationSeconds: 60 }] }}
    />,
  );

  expect(screen.getByRole('listitem').querySelector('.title')?.textContent).toBe('');
});
