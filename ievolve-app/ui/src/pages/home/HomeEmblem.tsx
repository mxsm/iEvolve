import { useEffect, useRef, useState } from 'react';
import loop from './core-orbit.webp';
import { Atom } from '../../components/ui';
import './HomeEmblem.css';

// The transparent loop renders each ribbon in depth around a stationary core.
// A CSS animation pause cannot stop an animated image. Unmount it instead.
function Orbit() {
  const ring = useRef<HTMLDivElement>(null);
  const [playing, play] = useState(false);
  const [failed, fail] = useState(false);
  useEffect(() => {
    const target = ring.current;
    if (!target || typeof matchMedia !== 'function') return;
    const calm = matchMedia('(prefers-reduced-motion: reduce)');
    const root = document.documentElement;
    let visible = typeof IntersectionObserver === 'undefined';
    const refresh = () => play(visible && !document.hidden && !calm.matches && root.dataset.calm !== 'true');
    const intersect = visible ? undefined : new IntersectionObserver(([entry]) => {
      visible = !!entry?.isIntersecting;
      refresh();
    });
    const preferences = new MutationObserver(refresh);
    preferences.observe(root, { attributes: true, attributeFilter: ['data-calm'] });
    intersect?.observe(target);
    document.addEventListener('visibilitychange', refresh);
    calm.addEventListener('change', refresh);
    refresh();
    return () => {
      document.removeEventListener('visibilitychange', refresh);
      calm.removeEventListener('change', refresh);
      preferences.disconnect();
      intersect?.disconnect();
    };
  }, []);
  return <div className="home-nucleus" ref={ring}>
    {playing && !failed
      ? <img className="atom" src={loop} width="96" height="96" draggable={false} alt="" onError={() => fail(true)}/>
      : <Atom size={96}/>}
  </div>;
}

export function HomeEmblem() {
  return <div className="home-emblem" aria-hidden="true">
    <span className="home-sheen"/>
    <svg className="home-trails" viewBox="0 0 1056 258" focusable="false">
      <path pathLength="100" d="M4 108 C68 70 118 101 172 123 S296 185 375 156 S542 61 627 104 S768 237 865 137 S996 13 1052 144"/>
      <path pathLength="100" d="M4 121 C64 211 106 178 172 123 S290 51 375 156 S547 176 627 104 S767 83 865 137 S997 98 1052 164"/>
    </svg>
    <Orbit/>
  </div>;
}
