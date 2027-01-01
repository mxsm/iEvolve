import { useEffect, useRef, useState } from 'react';
import { closePage, renderPage, type BrowserInput, type Frame, type Viewport } from '../platform/shell';

export function browserAddress(value:string) {
  const raw = value.trim();
  if (!raw || raw.length > 8192 || /[\s\\]/.test(raw)) return;
  if (/^\d+$/.test(raw) && (Number(raw) < 1 || Number(raw) > 65535 || raw.length > 5)) return;
  if (/^[a-z][a-z+\d.-]*:/i.test(raw) && !/^https?:\/\//i.test(raw) &&
      !/^[\w.-]+:\d+(?:[/?#]|$)/.test(raw)) return;
  const local = /^(?:localhost|127\.0\.0\.1|\[::1\])(?=[:/]|$)/i;
  const address = /^\d{1,5}$/.test(raw) ? 'http://localhost:' + raw :
    local.test(raw) ? 'http://' + raw : raw.includes('://') ? raw : 'https://' + raw;
  try {
    const url = new URL(address);
    if (url.username || url.password || !['http:','https:'].includes(url.protocol)) return;
    return url.href;
  } catch { return; }
}

function dimensions(canvas:HTMLCanvasElement, zoom:number):Viewport {
  const {width,height} = canvas.getBoundingClientRect();
  const ratio = (Number(document.documentElement.style.zoom) || 1) * zoom / 100;
  const w = Math.max(1, Math.round(width / ratio));
  const h = Math.max(1, Math.round(height / ratio));
  return {width:w, height:h, scale: Math.min(3,devicePixelRatio * ratio,4096 / Math.max(w,h))};
}

// Only pixels cross from the temporary browser profile. Never put a page URL,
// script or document in the privileged webview's DOM as an active resource.
export function useBrowserViewport(zoom:number) {
  const surface = useRef<HTMLCanvasElement>(null);
  const input = useRef<(event:BrowserInput)=>void>(() => {});
  const viewport = useRef<Viewport | undefined>(undefined);
  const magnification = useRef(zoom);
  const [page, update] = useState<Omit<Frame,'pixels'>>();
  const [problem, fail] = useState<'unavailable'|'failed'>();
  const [busy, loading] = useState(false);
  useEffect(() => { magnification.current = zoom; },[zoom]);
  useEffect(() => {
    const canvas = surface.current;
    if (!canvas) return;
    const id = crypto.getRandomValues(new Uint32Array(1))[0]!;
    let disposed = false;
    let pending = false;
    let opened = false;
    let timer = 0;
    let recent = 0;
    const queue:BrowserInput[] = [];
    async function next() {
      if (!canvas || disposed || pending) return;
      pending = true;
      try {
        if (document.hidden || !canvas.clientWidth) return;
        const size = dimensions(canvas,magnification.current);
        const frame = await renderPage(id,size,queue.splice(0,64));
        if (disposed) return;
        const raw = atob(frame.pixels);
        const bytes = new Uint8Array(raw.length);
        for (let i=0;i<raw.length;i++) bytes[i] = raw.charCodeAt(i);
        const bitmap = await createImageBitmap(new Blob([bytes], {type:'image/jpeg'}));
        try {
          if (disposed) return;
          if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
          if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
          canvas.getContext('2d',{alpha:false})?.drawImage(bitmap,0,0);
        } finally { bitmap.close(); }
        viewport.current = size;
        const {url,title,back,forward} = frame;
        update(old => (old?.url === url && old.title === title && old.back === back && old.forward === forward)
          ? old : {url,title,back,forward});
        fail(undefined);
        loading(false);
      } catch (error) {
        if (disposed) return;
        opened = false;
        queue.length = 0;
        loading(false);
        fail(error === 'unavailable' ? 'unavailable' : 'failed');
        closePage(id);
      } finally {
        pending = false;
        if (!disposed && opened) timer = window.setTimeout(next,
          document.hidden ? 600 : queue.length ? 0 : performance.now() < recent ? 55 : 350);
      }
    }
    input.current = event => {
      if (event.kind === 'navigate' || event.kind === 'reload' || event.kind === 'back' || event.kind === 'forward') {
        opened = true;
        loading(true);
        fail(undefined);
      }
      if (!opened) return;
      const last = queue.at(-1);
      if (event.kind === 'pointer' && event.action === 'move' && last?.kind === 'pointer' && last.action === 'move') queue.pop();
      if (event.kind === 'wheel' && last?.kind === 'wheel') {
        event.dx += last.dx;
        event.dy += last.dy;
        queue.pop();
      }
      queue.push(event);
      recent = performance.now() + 850;
      window.clearTimeout(timer);
      void next();
    };
    function scroll(e:WheelEvent) {
      e.preventDefault();
      const p = point(e.clientX,e.clientY);
      if (p) input.current({kind:'wheel',...p, dx:e.deltaX,dy:e.deltaY});
    }
    canvas.addEventListener('wheel',scroll,{passive:false});
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      canvas.removeEventListener('wheel',scroll);
      if (opened) closePage(id);
    };
  },[]);
  function point(clientX:number,clientY:number) {
    const rect = surface.current?.getBoundingClientRect();
    const size = viewport.current;
    if (!rect?.width || !size) return;
    return {x:(clientX-rect.left)*size.width/rect.width,y:(clientY-rect.top)*size.height/rect.height};
  }
  return {surface, page, problem, busy, point, send:(event:BrowserInput) => input.current(event)};
}
