/** What Tauri puts on the window of the app. It is absent in an ordinary browser. */
export interface TauriInternals {
  invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>;
}

export function tauriInternals(): TauriInternals | undefined {
  return (window as { __TAURI_INTERNALS__?: TauriInternals }).__TAURI_INTERNALS__;
}
