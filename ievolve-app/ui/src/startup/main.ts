import '../styles/tokens.css';
import './splash.css';
import { showSplash, splashFinished } from '../platform/shell';
import { play } from './play';

if (import.meta.env.PROD) window.addEventListener('contextmenu', event => event.preventDefault());

async function start() {
  const video = document.querySelector('video');
  const still = document.querySelector<HTMLImageElement>('#still');
  if (!video || !still) return;
  const prefs = JSON.parse(localStorage.getItem('appearance') ?? '{}');
  if (prefs.startup === false) return;
  const reduced = prefs.calm === true || matchMedia('(prefers-reduced-motion: reduce)').matches;
  await play(video, still, reduced, showSplash);
}

void start().finally(splashFinished);
