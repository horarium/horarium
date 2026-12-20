// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';

import type { PermissionsView } from './generated/PermissionsView';
import {
  ACCESSIBILITY_BANNER,
  PERMISSIONS_REFRESH_MS,
  PermissionsScreen,
} from './PermissionsScreen';

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const allGranted: PermissionsView = {
  accessibility: 'granted',
  browsers: [
    { bundleId: 'com.example.one', name: 'Browser One', state: 'granted' },
    { bundleId: 'com.example.two', name: 'Browser Two', state: 'granted' },
  ],
};
const noAccessibility: PermissionsView = { ...allGranted, accessibility: 'denied' };
const mixed: PermissionsView = {
  accessibility: 'granted',
  browsers: [
    { bundleId: 'com.example.one', name: 'Browser One', state: 'declined' },
    { bundleId: 'com.example.two', name: 'Browser Two', state: 'notDetermined' },
  ],
};
const noBrowsers: PermissionsView = { accessibility: 'granted', browsers: [] };

async function flush() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
}

function row(name: string): HTMLElement {
  const item = screen.getByText(name).closest('li');
  if (item === null) throw new Error(`no row for ${name}`);
  return item;
}

test('all granted: every row is granted and no banner shows', async () => {
  render(<PermissionsScreen load={() => Promise.resolve(allGranted)} open={vi.fn()} />);
  await flush();

  expect(screen.queryByRole('alert')).toBeNull();
  for (const name of ['Accessibility (required)', 'Browser One', 'Browser Two']) {
    expect(within(row(name)).getByText('Granted')).toBeTruthy();
    expect(row(name).className).toContain('granted');
  }
});

test('Accessibility denied: a banner and a button to open its pane', async () => {
  const open = vi.fn(() => Promise.resolve());
  render(<PermissionsScreen load={() => Promise.resolve(noAccessibility)} open={open} />);
  await flush();

  expect(screen.getByRole('alert').textContent).toBe(ACCESSIBILITY_BANNER);
  const accessibility = row('Accessibility (required)');
  expect(within(accessibility).getByText('Not granted')).toBeTruthy();
  fireEvent.click(within(accessibility).getByRole('button'));
  expect(open).toHaveBeenCalledExactlyOnceWith('accessibility');
});

test('one browser declined and one not asked yet, each with the Automation pane', async () => {
  const open = vi.fn(() => Promise.resolve());
  render(<PermissionsScreen load={() => Promise.resolve(mixed)} open={open} />);
  await flush();

  expect(screen.queryByRole('alert')).toBeNull();
  expect(within(row('Browser One')).getByText('Declined')).toBeTruthy();
  expect(within(row('Browser Two')).getByText('Not asked yet')).toBeTruthy();
  fireEvent.click(within(row('Browser One')).getByRole('button'));
  fireEvent.click(within(row('Browser Two')).getByRole('button'));
  expect(open.mock.calls).toEqual([['automation'], ['automation']]);
});

test('no browsers installed: says so and lists no browser', async () => {
  render(<PermissionsScreen load={() => Promise.resolve(noBrowsers)} open={vi.fn()} />);
  await flush();

  expect(screen.getByText('No installed browser needs Automation now.')).toBeTruthy();
  expect(screen.getAllByRole('listitem')).toHaveLength(1);
});

test('granting a permission turns the row granted within one refresh, without a restart', async () => {
  const load = vi.fn().mockResolvedValueOnce(noAccessibility).mockResolvedValue(allGranted);
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  try {
    render(<PermissionsScreen load={load} open={vi.fn()} />);
    await flush();
    expect(screen.getByRole('alert')).toBeTruthy();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(PERMISSIONS_REFRESH_MS);
    });

    expect(load).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole('alert')).toBeNull();
    expect(row('Accessibility (required)').className).toContain('granted');
  } finally {
    visibility.mockRestore();
  }
});

test('refreshes every 2 seconds only while visible and stops when closed', async () => {
  const load = vi.fn(() => Promise.resolve(allGranted));
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
  try {
    const { unmount } = render(<PermissionsScreen load={load} open={vi.fn()} />);
    await flush();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PERMISSIONS_REFRESH_MS * 3);
    });
    expect(load).toHaveBeenCalledTimes(1);

    visibility.mockReturnValue('visible');
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PERMISSIONS_REFRESH_MS);
    });
    expect(load).toHaveBeenCalledTimes(2);

    unmount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PERMISSIONS_REFRESH_MS * 3);
    });
    expect(load).toHaveBeenCalledTimes(2);
  } finally {
    visibility.mockRestore();
  }
});

test('says why nothing is shown when the first read fails', async () => {
  render(
    <PermissionsScreen
      load={vi.fn().mockRejectedValue('Not recording: cannot open the database')}
      open={vi.fn()}
    />,
  );
  await flush();

  expect(screen.getByText('Not recording: cannot open the database')).toBeTruthy();
});

test('keeps the last states when a later read fails', async () => {
  const load = vi.fn().mockResolvedValueOnce(mixed).mockRejectedValue('Not recording');
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  try {
    render(<PermissionsScreen load={load} open={vi.fn()} />);
    await flush();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(PERMISSIONS_REFRESH_MS);
    });

    expect(within(row('Browser One')).getByText('Declined')).toBeTruthy();
    expect(screen.getByRole('status').textContent).toBe('Could not update: Not recording');
  } finally {
    visibility.mockRestore();
  }
});

test('shows a browser name as text, never as markup', async () => {
  const hostile: PermissionsView = {
    accessibility: 'granted',
    browsers: [{ bundleId: 'x', name: '<img src=x onerror=alert(1)>', state: 'granted' }],
  };
  const { container } = render(
    <PermissionsScreen load={() => Promise.resolve(hostile)} open={vi.fn()} />,
  );
  await flush();

  expect(container.querySelector('img')).toBeNull();
  expect(screen.getByText('<img src=x onerror=alert(1)>')).toBeTruthy();
});

test('a failure to open System Settings is shown', async () => {
  // Tauri rejects with the command's error string.
  const open = vi.fn().mockRejectedValue('cannot open System Settings: no');
  render(<PermissionsScreen load={() => Promise.resolve(noAccessibility)} open={open} />);
  await flush();

  fireEvent.click(within(row('Accessibility (required)')).getByRole('button'));
  await flush();

  expect(screen.getByRole('status').textContent).toBe('cannot open System Settings: no');
});
