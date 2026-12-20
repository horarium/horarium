import { useEffect, useState } from 'react';

import type { Pane } from './generated/Pane';
import type { PermissionsView } from './generated/PermissionsView';
import { loadPermissions, openPane } from './permissions';

/** How often the states are read again while the window is open. */
export const PERMISSIONS_REFRESH_MS = 2_000;

type Loaded =
  | { kind: 'loading' }
  | { kind: 'ready'; view: PermissionsView; staleReason: string | null }
  | { kind: 'failed'; message: string };

type Tone = 'granted' | 'attention' | 'neutral';

function describe(error: unknown): string {
  return typeof error === 'string' ? error : 'Cannot read the permissions';
}

const ACCESSIBILITY_STATES: Record<PermissionsView['accessibility'], [string, Tone]> = {
  granted: ['Granted', 'granted'],
  denied: ['Not granted', 'attention'],
  notRequired: ['Not needed', 'neutral'],
};

const BROWSER_STATES: Record<PermissionsView['browsers'][number]['state'], [string, Tone]> = {
  granted: ['Granted', 'granted'],
  declined: ['Declined', 'attention'],
  notDetermined: ['Not asked yet', 'neutral'],
  unknown: ['Unknown: the browser is not running', 'neutral'],
};

export const ACCESSIBILITY_BANNER =
  'Accessibility is not granted. Horarium records only application names until it is.';

function Row({
  name,
  state,
  tone,
  explanation,
  button,
  onOpen,
}: {
  name: string;
  state: string;
  tone: Tone;
  explanation: string;
  button: string;
  onOpen: () => void;
}) {
  return (
    <li className={`permission ${tone}`}>
      <span className="app">{name}</span>
      <span className="state">{state}</span>
      <span className="explanation">{explanation}</span>
      <button type="button" onClick={onOpen}>
        {button}
      </button>
    </li>
  );
}

/**
 * The permissions Horarium uses: Accessibility, which it needs, and Automation,
 * with which it reads the address of the active tab and, where a browser can
 * tell, whether the window is private. The rows are the browsers the collector
 * reports: Safari is among them only when it is opted in. It reads when the window opens and every {@link PERMISSIONS_REFRESH_MS}
 * while it is visible, so a change made in System Settings shows without a
 * restart. A failed read keeps the last states and says so.
 */
export function PermissionsScreen({
  load = loadPermissions,
  open = openPane,
}: {
  load?: () => Promise<PermissionsView>;
  open?: (pane: Pane) => Promise<void>;
}) {
  const [state, setState] = useState<Loaded>({ kind: 'loading' });
  const [openFailure, setOpenFailure] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    // The timer and a visibility change can overlap reads; only the newest applies.
    let newest = 0;
    const refresh = () => {
      const read = ++newest;
      load().then(
        (view) => {
          if (current && read === newest) setState({ kind: 'ready', view, staleReason: null });
        },
        (error: unknown) => {
          if (current && read === newest) {
            setState((before) =>
              before.kind === 'ready'
                ? { kind: 'ready', view: before.view, staleReason: describe(error) }
                : { kind: 'failed', message: describe(error) },
            );
          }
        },
      );
    };
    const onVisible = () => {
      if (document.visibilityState === 'visible') refresh();
    };
    refresh();
    // A hidden window is read again by onVisible when it comes back.
    const timer = window.setInterval(onVisible, PERMISSIONS_REFRESH_MS);
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      current = false;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [load]);

  const openIn = (pane: Pane) => {
    setOpenFailure(null);
    open(pane).catch((error: unknown) => {
      setOpenFailure(typeof error === 'string' ? error : 'Cannot open System Settings');
    });
  };

  if (state.kind !== 'ready') {
    return (
      <main>
        <h1>Permissions</h1>
        <p className="empty">{state.kind === 'loading' ? 'Loading…' : state.message}</p>
      </main>
    );
  }

  const { view } = state;
  const [accessibilityText, accessibilityTone] = ACCESSIBILITY_STATES[view.accessibility];
  return (
    <main>
      <h1>Permissions</h1>
      {view.accessibility === 'denied' ? (
        <p role="alert" className="banner">
          {ACCESSIBILITY_BANNER}
        </p>
      ) : null}
      <ul>
        <Row
          name="Accessibility (required)"
          state={accessibilityText}
          tone={accessibilityTone}
          explanation="Lets Horarium read the title of the window in front. Without it only the application name is recorded."
          button="Open Accessibility settings"
          onOpen={() => {
            openIn('accessibility');
          }}
        />
      </ul>
      <h2>Browsers (optional)</h2>
      <p className="empty">
        Automation lets Horarium read the address of the active tab. Chrome and browsers built on it
        also say whether the window is private, so that private windows are not recorded. Safari
        cannot say, and is listed only when it is opted in. macOS asks the first time it is needed.
      </p>
      {view.browsers.length === 0 ? (
        <p className="empty">No installed browser needs Automation now.</p>
      ) : (
        <ul>
          {view.browsers.map((browser) => {
            const [text, tone] = BROWSER_STATES[browser.state];
            return (
              <Row
                key={browser.bundleId}
                // The name is the app's own table or a bundle identifier: text only (I8).
                name={browser.name}
                state={text}
                tone={tone}
                explanation="Without it, windows of this browser are recorded by application name only, unless the browser is opted in."
                button="Open Automation settings"
                onOpen={() => {
                  openIn('automation');
                }}
              />
            );
          })}
        </ul>
      )}
      <div role="status">
        {openFailure !== null ? <p className="stale">{openFailure}</p> : null}
        {state.staleReason !== null ? (
          <p className="stale">Could not update: {state.staleReason}</p>
        ) : null}
      </div>
    </main>
  );
}
