// @vitest-environment jsdom
import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';

import { EMPTY_TEXT } from './TodayList';
import { REFRESH_MS, TodayScreen } from './TodayScreen';
import type { TodayView } from './generated/TodayView';

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const empty: TodayView = { totalSeconds: 0, rows: [] };
const worked: TodayView = {
  totalSeconds: 600,
  rows: [{ app: 'Example Editor', title: 'notes.md', durationSeconds: 600 }],
};

async function flush() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
}

test('reads when the window opens and shows the empty state', async () => {
  const load = vi.fn(() => Promise.resolve(empty));
  render(<TodayScreen load={load} />);
  expect(screen.getByText('Loading…')).toBeTruthy();

  await flush();

  expect(load).toHaveBeenCalledTimes(1);
  expect(screen.getByText(EMPTY_TEXT)).toBeTruthy();
});

test('reads again every minute while it is open', async () => {
  const load = vi.fn().mockResolvedValueOnce(empty).mockResolvedValue(worked);
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  try {
    render(<TodayScreen load={load} />);
    await flush();
    expect(screen.getByText(EMPTY_TEXT)).toBeTruthy();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(REFRESH_MS);
    });

    expect(load).toHaveBeenCalledTimes(2);
    expect(screen.getByText('notes.md')).toBeTruthy();
  } finally {
    visibility.mockRestore();
  }
});

test('stops reading when it is closed', async () => {
  const load = vi.fn(() => Promise.resolve(empty));
  const { unmount } = render(<TodayScreen load={load} />);
  await flush();
  unmount();

  await act(async () => {
    await vi.advanceTimersByTimeAsync(REFRESH_MS * 3);
  });

  expect(load).toHaveBeenCalledTimes(1);
});

test('does not read on the timer while the window is hidden', async () => {
  const load = vi.fn(() => Promise.resolve(empty));
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
  try {
    render(<TodayScreen load={load} />);
    await flush();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(REFRESH_MS * 3);
    });

    expect(load).toHaveBeenCalledTimes(1);
  } finally {
    visibility.mockRestore();
  }
});

test('reads again when the window becomes visible', async () => {
  const load = vi.fn(() => Promise.resolve(empty));
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  try {
    render(<TodayScreen load={load} />);
    await flush();

    document.dispatchEvent(new Event('visibilitychange'));
    await flush();

    expect(load).toHaveBeenCalledTimes(2);
  } finally {
    visibility.mockRestore();
  }
});

test('says why nothing is shown when the first read fails', async () => {
  // Tauri rejects with the command's error string.
  const load = vi.fn().mockRejectedValue('Not recording: cannot open the database');
  render(<TodayScreen load={load} />);

  await flush();

  expect(screen.getByText('Not recording: cannot open the database')).toBeTruthy();
});

test('keeps the last list when a later read fails', async () => {
  const load = vi.fn().mockResolvedValueOnce(worked).mockRejectedValue('Cannot read the database');
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  try {
    render(<TodayScreen load={load} />);
    await flush();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(REFRESH_MS);
    });

    expect(load).toHaveBeenCalledTimes(2);
    expect(screen.getByText('notes.md')).toBeTruthy();
    expect(screen.getByRole('status').textContent).toBe(
      'Could not update: Cannot read the database',
    );
  } finally {
    visibility.mockRestore();
  }
});

test('clears the stale note after the next successful read', async () => {
  const load = vi
    .fn()
    .mockResolvedValueOnce(worked)
    .mockRejectedValueOnce('Cannot read the database')
    .mockResolvedValue(worked);
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  try {
    render(<TodayScreen load={load} />);
    await flush();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(REFRESH_MS);
    });
    expect(screen.getByText('Could not update: Cannot read the database')).toBeTruthy();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(REFRESH_MS);
    });

    expect(load).toHaveBeenCalledTimes(3);
    expect(screen.getByText('notes.md')).toBeTruthy();
    expect(screen.queryByText('Could not update: Cannot read the database')).toBeNull();
  } finally {
    visibility.mockRestore();
  }
});

test('ignores a read that finishes after a newer one', async () => {
  let failOlder: (reason: string) => void = () => {};
  const older = new Promise<TodayView>((_, reject) => {
    failOlder = reject;
  });
  const load = vi
    .fn()
    .mockResolvedValueOnce(worked)
    .mockReturnValueOnce(older)
    .mockResolvedValue(worked);
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  try {
    render(<TodayScreen load={load} />);
    await flush();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(REFRESH_MS);
    });
    document.dispatchEvent(new Event('visibilitychange'));
    await flush();
    failOlder('Cannot read the database');
    await flush();

    expect(load).toHaveBeenCalledTimes(3);
    expect(screen.getByText('notes.md')).toBeTruthy();
    expect(screen.queryByText('Could not update: Cannot read the database')).toBeNull();
  } finally {
    visibility.mockRestore();
  }
});
