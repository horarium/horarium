import { permissionsFixture } from './fixtures/permissions';
import type { Pane } from './generated/Pane';
import type { PermissionsView } from './generated/PermissionsView';
import { tauriInternals } from './tauri';

/**
 * The permissions as the system says now. In the app this asks the `permissions`
 * command; in a browser it is the synthetic fixture.
 */
export async function loadPermissions(): Promise<PermissionsView> {
  const internals = tauriInternals();
  if (internals === undefined) {
    return permissionsFixture;
  }
  // The generated type is the contract of the command (`src-tauri/src/permissions.rs`).
  return (await internals.invoke('permissions')) as PermissionsView;
}

/**
 * Opens a pane of System Settings. The app owns the URL: the window names the
 * pane only.
 */
export async function openPane(pane: Pane): Promise<void> {
  const internals = tauriInternals();
  if (internals === undefined) {
    return;
  }
  await internals.invoke('open_settings_pane', { pane });
}
