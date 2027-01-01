import { useEffect, useRef, useState, type MouseEvent } from 'react';
import { Icon, IconButton, Menu } from '../components/ui';
import { useT } from '../i18n';
import { browserAddress, useBrowserViewport } from './browserViewport';

export default function SideBrowser({close}:{close:()=>void}) {
  const t = useT();
  const [expanded, expand] = useState(false);
  const [width, resize] = useState<number>();
  const [zoom, setZoom] = useState(100);
  const [draft, edit] = useState<string>();
  const [invalid, reject] = useState(false);
  const url = useRef<HTMLInputElement>(null);
  const keyboard = useRef<HTMLTextAreaElement>(null);
  const host = useRef<HTMLElement>(null);
  const {surface,page,point,busy,problem,send} = useBrowserViewport(zoom);
  const failure = invalid ? t('nav.browserInvalid') : problem === 'unavailable' ?
    t('nav.browserUnavailable') : problem ? t('nav.browserFailed') : undefined;
  const address = draft ?? page?.url ?? '';
  const [pending,setPending] = useState<string>();
  function go() {
    const next = browserAddress(address);
    reject(!next);
    if (!next) { url.current?.select(); return; }
    edit(undefined);
    setPending(next);
    send({kind:'navigate',url:next});
    keyboard.current?.focus({preventScroll:true});
  }
  useEffect(() => {
    if (!busy && pending) {
      if (problem) edit(current => current ?? pending);
      setPending(undefined);
    }
  },[busy,pending,problem]);
  function mouse(kind:'move'|'up'|'down',e:MouseEvent) {
    const pos = point(e.clientX,e.clientY);
    if (!pos || (kind !== 'move' && e.button !== 0)) return;
    if (kind === 'down') {
      e.preventDefault();
      keyboard.current?.focus({preventScroll:true});
    }
    send({kind:'pointer',action:kind,...pos,pressed:!!(e.buttons & 1),count:e.detail});
  }
  function adjust(px:number) {
    const dock = host.current;
    if (!dock) return;
    const available = dock.offsetWidth + (dock.previousElementSibling?.clientWidth ?? 0);
    resize(Math.max(320,Math.min(Math.round(px),available - 370)));
  }
  function navigate(kind:'reload'|'back'|'forward') {
    edit(undefined);
    reject(false);
    send({kind});
  }
  return <aside className="side-browser" aria-label={t('nav.browserPane')} ref={host}
    style={{width}} data-expanded={expanded || undefined} onKeyDown={e => {
      // Typing in a page or its address bar must not submit or interrupt a turn.
      if (e.ctrlKey && !e.shiftKey && !e.altKey && ['KeyT','KeyW','KeyL','Digit0','Minus','Equal'].includes(e.code)) return;
      e.stopPropagation();
      if (e.nativeEvent.isComposing) return;
      if (e.key === 'Escape') e.preventDefault();
      if (e.ctrlKey && !e.shiftKey && !e.altKey && e.code === 'KeyR') {
        e.preventDefault();
        if (page && !problem) navigate('reload');
      }
    }}>
    <div className="browser-grip" role="separator" tabIndex={0} aria-orientation="vertical"
      aria-label={t('nav.browserResize')} onDoubleClick={() => resize(undefined)}
      onPointerDown={e => e.currentTarget.setPointerCapture(e.pointerId)}
      onPointerMove={e => {
        if (e.currentTarget.hasPointerCapture(e.pointerId) && host.current) {
          const box = host.current.getBoundingClientRect();
          adjust((box.right-e.clientX) * host.current.offsetWidth/box.width);
        }
      }} onKeyDown={e => {
        if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
          e.preventDefault();
          adjust((host.current?.offsetWidth ?? 500) + (e.key === 'ArrowLeft' ? 32 : -32));
        }
      }}/>
    <header className="browser-bar">
      <IconButton icon="back" label={t('nav.browserBack')} disabled={!page?.back || !!problem} onClick={() => navigate('back')}/>
      <IconButton icon="right" label={t('nav.browserForward')} disabled={!page?.forward || !!problem} onClick={() => navigate('forward')}/>
      <IconButton icon="reload" size={16} label={t('nav.browserReload')} disabled={busy || !address}
        onClick={() => page && !problem ? navigate('reload') : go()}/>
      <form className="browser-url" onSubmit={e => {e.preventDefault();go();}}>
        <Icon name="globe" size={15}/>
        <input ref={url} autoFocus spellCheck={false} autoComplete="off" aria-label={t('nav.browserAddress')} aria-invalid={invalid}
          placeholder={t('nav.browserAddress')} value={draft ?? pending ?? page?.url ?? ''} title={page?.url}
          onFocus={e => e.currentTarget.select()} onChange={e => {edit(e.target.value);reject(false);}}
          onKeyDown={e => { if (e.key === 'Escape') { edit(undefined); reject(false); e.currentTarget.blur(); } }}/>
        {draft && <button aria-label={t('nav.browserGo')}><Icon name="arrow" size={15}/></button>}
      </form>
      <Menu className="icon-btn" placement="down" align="right" label={t('nav.browserZoom')}
        trigger={zoom === 100 ? <Icon name="more" size={16}/> : <small>{zoom}%</small>}>
        {dismiss => [75,90,100,110,125,150,175,200].map(n =>
          <button key={n} role="menuitemradio" aria-checked={zoom === n} onClick={() => {setZoom(n);dismiss();}}>
            {n}%{zoom === n && <Icon name="check" size={14}/>}
          </button>)}
      </Menu>
      <IconButton icon={expanded?'shrink':'expand'} size={15} label={t(expanded?'nav.browserRestore':'nav.browserExpand')} onClick={() => expand(!expanded)}/>
      <IconButton icon="close" size={16} label={t('nav.browserClose')} aria-keyshortcuts="Control+w" onClick={close}/>
    </header>
    {busy && <div role="progressbar" className="browser-progress" aria-label={t('nav.browserLoading')}/>}
    <div className="browser-stage">
      <canvas ref={surface} aria-label={page?.title || t('nav.browser')} onMouseDown={e => mouse('down',e)}
        onMouseUp={e => mouse('up',e)} onMouseMove={e => mouse('move',e)} onContextMenu={e => e.preventDefault()}/>
      <textarea ref={keyboard} className="browser-ime" tabIndex={page ? 0 : -1} aria-label={page?.title || t('nav.browser')}
        spellCheck={false} autoComplete="off" onInput={e => {
          if ((e.nativeEvent as InputEvent).isComposing) return;
          if (e.currentTarget.value) send({kind:'type',text:e.currentTarget.value});
          e.currentTarget.value = '';
        }}
        onCompositionEnd={e => {
          if (e.data) send({kind:'type',text:e.data});
          e.currentTarget.value = '';
        }}
        onKeyDown={e => {
          if (e.nativeEvent.isComposing || e.keyCode === 229) return;
          if (e.ctrlKey && ['KeyL','KeyT','KeyW','KeyR','Digit0','Minus','Equal'].includes(e.code)) return;
          e.stopPropagation();
          if (e.key === 'Escape') {url.current?.focus(); return;}
          if (e.key === 'Tab' && e.shiftKey) return;
          if (e.ctrlKey && e.code === 'KeyV' || !e.ctrlKey && !e.altKey && e.key.length === 1) return;
          if (['Shift','Control','Alt','Meta'].includes(e.key)) return;
          e.preventDefault();
          send({kind:'key',key:e.key,code:e.code,vk:e.keyCode,modifiers:+e.altKey+2*+e.ctrlKey+8*+e.shiftKey});
        }}/>
      {(!page || failure) && <div className="browser-empty" role="status">
        <Icon name={failure?'warn':'globe'} size={32} width={1.25}/>
        <h2>{busy ? t('nav.browserLoading') : t('nav.browser')}</h2>
        <p>{failure ?? t('nav.browserHelp')}</p>
        {!busy && <button onClick={() => {if (!failure) edit('http://localhost:');url.current?.focus();}}>
          {failure ? t('nav.browserAddress') : 'localhost'} <Icon name="right" size={14}/>
        </button>}
      </div>}
    </div>
  </aside>;
}
