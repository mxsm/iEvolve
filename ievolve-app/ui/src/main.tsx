import '@fontsource-variable/outfit';
import '@fontsource-variable/jetbrains-mono';
import './styles/tokens.css';
import './styles/base.css';
import { StrictMode, useEffect } from 'react';
import { createRoot } from 'react-dom/client';
import { BackendContext } from './backend/context';
import { SampleBackend } from './backend/mock/sample';
import { App } from './app/App';
import { uiReady } from './platform/shell';

/** Reports to the shell after the first page has been painted. */
function Root() {
  useEffect(() => {
    // A hidden window may never run requestAnimationFrame, so wait for the fonts instead.
    void document.fonts.ready.then(uiReady);
  }, []);
  return <App />;
}

// The browser's own menu offers reload, print and "save as".
if (import.meta.env.PROD) window.addEventListener('contextmenu', (event) => event.preventDefault());

const backend = new SampleBackend();
const root = document.getElementById('root');
if (root) createRoot(root).render(<StrictMode><BackendContext value={backend}><Root /></BackendContext></StrictMode>);
