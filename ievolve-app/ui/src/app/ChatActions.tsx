import { createContext, useContext, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Icon, IconButton } from '../components/ui';
import type { SessionSummary } from '../domain/types';
import { useT } from '../i18n';
import { useLocalPreference, writePreference } from './localPreference';

type Options = { pinned?:boolean; archived?:boolean; unread?:boolean; alias?:string };
const key = 'chatList.v1';
export const ChatOptions = createContext(new Map<string,Options>());

export function useChatOptions() {
  const raw = useLocalPreference(key);
  return useMemo(() => {
    const map = new Map<string,Options>();
    try {
      for (const [id,value] of Object.entries<Options>(JSON.parse(raw ?? '{}'))) {
        if (!value || typeof value !== 'object') continue;
        map.set(id,{pinned:value.pinned===true,archived:value.archived===true,unread:value.unread===true,
          alias:typeof value.alias === 'string' ? value.alias.slice(0,120) : undefined});
      }
    } catch { /* Continue with the titles provided by the runtime. */ }
    return map;
  },[raw]);
}

export function updateChat(map: Map<string,Options>, id: string, patch:Options) {
  const next = new Map(map);
  const value = {...map.get(id), ...patch};
  if (value.alias || value.pinned || value.archived || value.unread) next.set(id,value);
  else next.delete(id);
  return writePreference(key,next.size ? JSON.stringify(Object.fromEntries(next)) : null);
}

export function ChatActions({ item, rename }: {item:SessionSummary; rename?:()=>void}) {
  const t = useT();
  const map = useContext(ChatOptions);
  const {pinned, archived, unread, alias} = map.get(item.id) ?? {};
  const [mode, open] = useState<'actions'|'name'|undefined>(rename ? 'name' : undefined);
  const [error, fail] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const trigger = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!mode || !dialog.current) return;
    const el = dialog.current;
    const target = trigger.current?.querySelector('button');
    if (!el.open) el.showModal();
    if (mode === 'actions' && target) {
      const rect = target.getBoundingClientRect();
      const ratio = Number(document.documentElement.style.zoom) || 1;
      el.style.left = Math.max(8,rect.right/ratio - el.offsetWidth) + 'px';
      el.style.top = Math.max(8,Math.min(rect.bottom/ratio,innerHeight/ratio - el.offsetHeight - 12)) + 'px';
      el.querySelector('button')?.focus();
    } else el.querySelector('input')?.select();
    return () => {
      el.close();
      target?.focus({preventScroll:true});
    };
  }, [mode]);
  function dismiss() {
    open(undefined);
    rename?.();
  }
  function save(changes:Options) {
    if (updateChat(map,item.id,changes)) dismiss();
    else fail(true);
  }
  return <div className={rename ? undefined : 'row-actions'} ref={trigger}>
    {!rename && <IconButton small icon="more" aria-haspopup="dialog" size={16} label={t('nav.userActions')+' · '+item.name}
      onClick={() => { fail(false); open('actions'); }}/>}
    {mode && <dialog className="thread-dialog" data-mode={mode} ref={dialog}
      aria-label={t(mode === 'actions' ? 'nav.userActions':'nav.renameChat')}
      onClick={e => { if (e.target === e.currentTarget) dismiss(); }}
      onCancel={e => { e.preventDefault(); dismiss(); }}
      onKeyDown={e => {
        e.stopPropagation();
        if (mode !== 'actions' || !['ArrowDown','ArrowUp'].includes(e.key)) return;
        e.preventDefault();
        const buttons = [...e.currentTarget.querySelectorAll('button')];
        const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
        buttons[(buttons.length + index + (e.key === 'ArrowDown' ? 1 : -1)) % buttons.length]?.focus();
      }}>
      {mode === 'actions' ? <div>
        {!archived && <button onClick={() => save({pinned:!pinned})}><Icon name="pin" size={15}/>{t(pinned ? 'nav.unpinChat':'nav.pinChat')}</button>}
        <button data-rename onClick={() => open('name')}><Icon name="edit" size={15}/>{t('nav.renameChat')}</button>
        <button onClick={() => save({unread:!unread})}><Icon name={unread?'check':'eye'} size={15}/>{t(unread?'nav.readChat':'nav.unreadChat')}</button>
        <button onClick={async () => {
          try { await navigator.clipboard.writeText(item.name); open(undefined); } catch { fail(true); }
        }}><Icon name="copy" size={15}/>{t('nav.copyTitle')}</button>
        <button onClick={() => save({archived:!archived,pinned:false})}><Icon name={archived?'undo':'folder'} size={15}/>{t(archived ? 'nav.restoreChat':'nav.archiveChat')}</button>
      </div> : <form onSubmit={e => {
        e.preventDefault();
        const title = String(new FormData(e.currentTarget).get('title') ?? '').trim();
        save({alias:title || undefined});
      }}>
        <h2>{t('nav.renameChat')}</h2>
        <input aria-label={t('nav.addTitle')} name="title" maxLength={120} defaultValue={alias ?? item.name} dir="auto"/>
        <footer><button className="btn" type="button" onClick={dismiss}>{t('settings.cancel')}</button>
          <button className="btn primary" type="submit">{t('nav.profile.save')}</button></footer>
      </form>}
      {error && <p className="c-bad small" role="alert">{t('common.failed')}</p>}
    </dialog>}
  </div>;
}
