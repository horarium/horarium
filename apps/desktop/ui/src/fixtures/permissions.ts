import type { PermissionsView } from '../generated/PermissionsView';

/**
 * Synthetic: what the screen shows in an ordinary browser, where there is no
 * app to ask.
 */
export const permissionsFixture: PermissionsView = {
  accessibility: 'granted',
  browsers: [{ bundleId: 'com.example.browser', name: 'Example Browser', state: 'notDetermined' }],
};
