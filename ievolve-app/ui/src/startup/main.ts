import '@fontsource-variable/outfit';
import '../styles/tokens.css';
import './splash.css';
import { readPreferences, storedValue } from '../app/display';
import { showSplash, splashFinished } from '../platform/shell';
import { play } from './play';
import { labelSplash } from './language';

if (import.meta.env.PROD) window.addEventListener('contextmenu', event => event.preventDefault());

async function start() {
  const image = document.querySelector<HTMLImageElement>('#orbit');
  const status = document.querySelector<HTMLElement>('[role=status]');
  const prefs = readPreferences();
  if (!image || !status || !prefs.startup) return;
  const theme = storedValue('theme');
  document.documentElement.dataset.theme = theme === 'light' || theme === 'dark'
    ? theme
    : matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  document.documentElement.dataset.size = prefs.size;
  const unsubscribe = labelSplash(status);
  try {
    await play(image, prefs.calm, showSplash);
  } finally { unsubscribe(); }
}

void start().finally(splashFinished);
