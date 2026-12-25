import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './fonts.css';
import './styles.css';
import { App } from './App';
import { ErrorBoundary } from './ErrorBoundary';
import { startLanguage } from './i18n/language';
import { reloadOnStaleBuild } from './staleBuild';

reloadOnStaleBuild(window, sessionStorage, () => window.location.reload());

void startLanguage().then(() => createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </StrictMode>,
));
