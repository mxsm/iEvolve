import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { canNavigate } from '../../app/shortcuts';
import { Icon, IconButton } from '../../components/ui';
import { useT } from '../../i18n';

type Props = {
  messages: string[];
  locate: (row: number | undefined) => void;
};

// Search the message source, including virtual rows that aren't mounted.
export function ThreadFind({ messages, locate }: Props) {
  const t = useT();
  const [query, search] = useState<string>();
  const [index, choose] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const previous = useRef<HTMLElement | null>(null);
  const matches = useMemo(() => {
    const target = query?.trim().toLowerCase();
    return target ? messages.flatMap((text,i) => text.toLowerCase().includes(target) ? [i] : []) : [];
  },[query,messages]);
  const current = index % (matches.length || 1);
  const row = matches[current];
  const jump = useRef(locate);
  useLayoutEffect(() => { jump.current = locate; });
  useLayoutEffect(() => { jump.current(row); },[row]);
  function close() {
    search(undefined);
    previous.current?.focus({preventScroll:true});
  }
  function next(change:number) {
    if (matches.length) choose((current+change+matches.length)%matches.length);
  }
  useEffect(() => {
    function find(e:KeyboardEvent) {
      if (!e.ctrlKey || e.metaKey || e.altKey || e.shiftKey || !canNavigate(e) ||
          !['KeyF','KeyG'].includes(e.code) || document.querySelector('.sidebar-region[data-drawer]')) return;
      if (e.code === 'KeyG' && query === undefined) return;
      e.preventDefault();
      if (e.code === 'KeyG') { next(1); return; }
      if (query === undefined) {
        previous.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
        search(window.getSelection()?.toString().trim().slice(0,160) ?? '');
        choose(0);
      } else input.current?.select();
    }
    window.addEventListener('keydown',find);
    return () => window.removeEventListener('keydown',find);
  });
  if (query === undefined) return null;
  return <div role="search" className="thread-find" onKeyDown={e => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === 'Escape') { e.preventDefault(); close(); }
    else if (e.key === 'Enter' && e.target === input.current) { e.preventDefault(); next(e.shiftKey?-1:1); }
  }}>
    <Icon name="search" size={16}/>
    <input ref={input} autoFocus value={query} onChange={e => { search(e.target.value); choose(0); }}
      aria-label={t('nav.findInChat')} placeholder={t('nav.findInChat')}/>
    <output>{matches.length ? current+1 : 0}/{matches.length}</output>
    <IconButton icon="back" small label={t('nav.previousMatch')} disabled={!matches.length} onClick={() => next(-1)}/>
    <IconButton icon="right" small label={t('nav.nextMatch')} disabled={!matches.length} onClick={() => next(1)}/>
    <IconButton icon="close" small label={t('nav.dismiss')} onClick={close}/>
  </div>;
}
