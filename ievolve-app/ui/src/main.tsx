import '@fontsource-variable/outfit';
import '@fontsource-variable/jetbrains-mono';
import './styles/tokens.css';
import './styles/base.css';
import { StrictMode, useEffect, useState, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { BackendContext } from './backend/context';
import { RuntimeBackend } from './backend/runtime';
import { RuntimeApp } from './app/RuntimeApp';
import { LocalUser } from './app/shared';
import { inShell, invokeRuntime, uiReady } from './platform/shell';
import { getLocale, subscribeLanguage } from './i18n/language';

/** Reports to the shell after the first page has been painted. */
function Root({ children }: { children: ReactNode }) {
  const [user, setUser] = useState<string | null>(null);
  useEffect(() => {
    // Hidden WebViews can suspend animation frames. Wait for real content and fonts instead.
    const observer = new MutationObserver(report);
    let active = true;
    let unsubscribe: (() => void) | undefined;
    function report() {
      if (!document.querySelector('main:not(.state-page), main[data-ready]')) return;
      observer.disconnect();
      void document.fonts.ready.then(() => {
        if (!active || !inShell()) return;
        const sync = () => { void uiReady(getLocale()).then(name => { if (active) setUser(name); }); };
        unsubscribe = subscribeLanguage(sync);
        sync();
      });
    }
    observer.observe(document.body, { childList: true, subtree: true });
    report();
    return () => { active = false; observer.disconnect(); unsubscribe?.(); };
  }, []);
  return <LocalUser value={user}>{children}</LocalUser>;
}

// The browser's own menu offers reload, print and "save as".
if (import.meta.env.PROD) window.addEventListener('contextmenu', (event) => event.preventDefault());

async function client() {
  if (import.meta.env.DEV && import.meta.env.VITE_IEVOLVE_DATA !== 'runtime') {
    const [{ SampleBackend }, { serveWindows }, { App }] = await Promise.all([
      import('./backend/mock/sample'), import('./backend/windows'), import('./app/App'),
    ]);
    const backend = new SampleBackend();
    if (inShell()) {
      const disconnect = serveWindows(backend, path => { location.hash = path; });
      import.meta.hot?.dispose(disconnect);
    }
    return { backend, page: <App/> };
  }
  return { backend: new RuntimeBackend(invokeRuntime), page: <RuntimeApp/> };
}
const { backend, page } = await client();
const root = document.getElementById('root');
if (root) createRoot(root).render(<StrictMode><BackendContext value={backend}><Root>{page}</Root></BackendContext></StrictMode>);
