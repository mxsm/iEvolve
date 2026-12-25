import '@fontsource-variable/outfit';
import '@fontsource-variable/jetbrains-mono';
import '../styles/tokens.css';
import '../styles/base.css';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { connectPanel } from '../backend/windows';
import { inShell } from '../platform/shell';
import { PanelWindow } from './PanelWindow';

export function mount(kind: 'tray' | 'approval') {
  if (import.meta.env.PROD) window.addEventListener('contextmenu', event => event.preventDefault());
  const panel = connectPanel(!inShell());
  import.meta.hot?.dispose(panel.close);
  const root = document.getElementById('root');
  if (root) createRoot(root).render(<StrictMode><PanelWindow kind={kind} panel={panel}/></StrictMode>);
}
