import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import { PermissionsScreen } from './PermissionsScreen';
import { TodayScreen } from './TodayScreen';
import './styles.css';

const root = document.getElementById('root');
if (root === null) {
  throw new Error('index.html has no #root element');
}

// The app opens this page twice: the permissions window adds this fragment.
const screen = window.location.hash === '#permissions' ? <PermissionsScreen /> : <TodayScreen />;

createRoot(root).render(<StrictMode>{screen}</StrictMode>);
