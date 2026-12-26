import '@fontsource-variable/outfit';
import '@fontsource-variable/jetbrains-mono';
import './styles/tokens.css';
import './styles/base.css';
import { StrictMode, useEffect } from 'react';
import { createRoot } from 'react-dom/client';
import { BackendContext } from './backend/context';
import { SampleBackend } from './backend/mock/sample';
import { serveWindows } from './backend/windows';
import { App } from './app/App';
import { inShell, uiReady } from './platform/shell';
import { getLocale, subscribeLanguage } from './i18n/language';

/** Reports to the shell after the first page has been painted. */
function Root() {
  useEffect(() => {
    // Hidden WebViews can suspend animation frames. Wait for real content and fonts instead.
    const observer = new MutationObserver(report);
    let active = true;
    let unsubscribe: (() => void) | undefined;
    function report() {
      if (!document.querySelector('main:not(.state-page)')) return;
      observer.disconnect();
      void document.fonts.ready.then(() => {
        if (!active || !inShell()) return;
        const sync = () => { void uiReady(getLocale()); };
        unsubscribe = subscribeLanguage(sync);
        sync();
      });
    }
    observer.observe(document.body, { childList: true, subtree: true });
    report();
    return () => { active = false; observer.disconnect(); unsubscribe?.(); };
  }, []);
  return <App />;
}

// The browser's own menu offers reload, print and "save as".
if (import.meta.env.PROD) window.addEventListener('contextmenu', (event) => event.preventDefault());

const backend = new SampleBackend();
if (inShell()) {
  const disconnect = serveWindows(backend, path => { location.hash = path; });
  import.meta.hot?.dispose(disconnect);
}
const root = document.getElementById('root');
if (root) createRoot(root).render(<StrictMode><BackendContext value={backend}><Root /></BackendContext></StrictMode>);
