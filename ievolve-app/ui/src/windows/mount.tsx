import '@fontsource-variable/outfit';
import '@fontsource-variable/jetbrains-mono';
import '../styles/tokens.css';
import '../styles/base.css';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { runtimePanel } from '../backend/runtime-panel';
import { inShell, invokeRuntime } from '../platform/shell';
import { PanelWindow } from './PanelWindow';

export async function mount(kind: 'tray' | 'approval') {
  if (import.meta.env.PROD) window.addEventListener('contextmenu', event => event.preventDefault());
  const sample = import.meta.env.DEV && import.meta.env.VITE_IEVOLVE_DATA !== 'runtime';
  const panel = sample ? (await import('../backend/windows')).connectPanel(!inShell()) : runtimePanel(invokeRuntime, kind);
  import.meta.hot?.dispose(panel.close);
  const root = document.getElementById('root');
  if (root) createRoot(root).render(<StrictMode><PanelWindow kind={kind} panel={panel} live={!sample}/></StrictMode>);
}
