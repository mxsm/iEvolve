import { createContext, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { canNavigate } from './shortcuts';

export const BrowserDock = createContext<{open:boolean; show:()=>void; close:()=>void} | null>(null);

export function useBrowserDock(enabled:boolean, location:string) {
  const [open, setOpen] = useState(false);
  const previous = useRef<HTMLElement | null>(null);
  function show() {
    if (!open) previous.current = document.activeElement as HTMLElement;
    setOpen(true);
    document.querySelector<HTMLInputElement>('.browser-url input')?.select();
  }
  function close() {
    setOpen(false);
    if (previous.current?.isConnected) previous.current.focus({preventScroll:true});
  }
  useLayoutEffect(() => { setOpen(false); }, [location,enabled]);
  useEffect(() => {
    if (!enabled) return;
    function shortcuts(e:KeyboardEvent) {
      if (!canNavigate(e) || !e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
      if (e.code === 'KeyT' || (open && e.code === 'KeyL')) show();
      else if (open && e.code === 'KeyW') close();
      else return;
      e.preventDefault();
    }
    window.addEventListener('keydown',shortcuts);
    return () => window.removeEventListener('keydown',shortcuts);
  },[enabled,open]);
  return enabled ? {open,show,close} : null;
}
