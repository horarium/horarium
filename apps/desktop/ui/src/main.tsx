import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import { todayFixture } from './fixtures/today';
import { TodayList } from './TodayList';
import './styles.css';

const root = document.getElementById('root');
if (root === null) {
  throw new Error('index.html has no #root element');
}

createRoot(root).render(
  <StrictMode>
    <TodayList activities={todayFixture} />
  </StrictMode>,
);
