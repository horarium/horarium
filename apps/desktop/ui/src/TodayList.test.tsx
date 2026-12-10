// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, test } from 'vitest';

import { todayFixture } from './fixtures/today';
import { TodayList } from './TodayList';

afterEach(cleanup);

test('lists the fixture with application, title and duration', () => {
  render(<TodayList activities={todayFixture} />);

  const rows = screen.getAllByRole('listitem');
  expect(rows).toHaveLength(todayFixture.length);
  expect(rows[0]?.textContent).toContain('Example Editor');
  expect(rows[0]?.textContent).toContain('timeline.rs — sample-project');
  expect(rows[0]?.textContent).toContain('1 h 31 min');
});

test('shows a hostile title as literal text and injects no element (I8)', () => {
  const title = '<img src=x onerror=alert(1)>';
  const { container } = render(
    <TodayList activities={[{ id: 1, app: title, title, durationSeconds: 60 }]} />,
  );

  expect(screen.getAllByText(title)).toHaveLength(2);
  expect(container.querySelector('img')).toBeNull();
});

test('lists rows with the same application and title separately', () => {
  const row = { app: 'Example Editor', title: 'notes.md', durationSeconds: 60 };
  render(
    <TodayList
      activities={[
        { id: 1, ...row },
        { id: 2, ...row },
      ]}
    />,
  );

  expect(screen.getAllByRole('listitem')).toHaveLength(2);
});
