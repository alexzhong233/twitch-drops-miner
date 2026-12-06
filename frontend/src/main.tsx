import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { BrowserRouter, MemoryRouter } from 'react-router';
import { isDesktop } from './shared/lib/platform';
import { LocaleProvider } from './shared/lib/i18n';
import { AppearanceProvider, initAppearanceFromStorage } from './shared/lib/appearance';
import App from './app/App';
import './styles.css';
const Router = isDesktop() ? MemoryRouter : BrowserRouter;
initAppearanceFromStorage();
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <LocaleProvider>
      <Router>
        <AppearanceProvider>
          <App />
        </AppearanceProvider>
      </Router>
    </LocaleProvider>
  </StrictMode>,
);
