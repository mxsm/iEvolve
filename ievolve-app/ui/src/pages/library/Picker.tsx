import { useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { href } from '../../app/routes';
import { useBackend } from '../../backend/context';
import { Button, Icon, IconButton, Mark } from '../../components/ui';
import type { Project, Status } from '../../domain/types';
import { useT } from '../../i18n';
import { actionProblem } from '../native/Connections';
import { activity, inSession, matches, projectId, statusLabel, useLibrary, useMinute } from './catalog';
import './library.css';

export function StatusIcon({ status }: { status: Status }) {
  return status === 'term' ? <Icon name="terminal" size={17}/> :
    <Mark kind={status === 'done' ? 'ok' : status} size={17}/>;
}

type Choice = {
  id: string; title: string; detail: string; side?: string; disabled?: boolean;
  status?: Status; url?: string; icon?: 'skill' | 'file' | 'image'; checked?: boolean;
};
type Props = {
  title: string; search: string; hint: string; label: string; submit: string; empty: string; noMatches: string;
  entries: Choice[]; match: (query: string, row: Choice) => boolean;
  select?: { toggle: (id: string) => void; apply: () => void; limit: number; more: string };
  dismiss: () => void; footer: (query: string) => ReactNode; notice?: string; busy?: boolean;
};

export function Picker({ title, search, hint, label, submit, empty, noMatches, entries, match, dismiss,
  footer, notice, busy, select }: Props) {
  const t = useT();
  const id = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [choice, choose] = useState('');
  const filtered = entries.filter(row => match(query, row));
  const rows = select ? filtered.slice(0, select.limit) : filtered;
  const available = rows.filter(row => !row.disabled);
  const selected = available.find(row => row.id === choice) ?? available[0];
  const active = selected ? id + '-item-' + rows.indexOf(selected) : undefined;

  useLayoutEffect(() => {
    const modal = dialog.current!;
    const opener = document.activeElement;
    if (modal.showModal) modal.showModal();
    else modal.open = true;
    input.current?.focus();
    return () => {
      modal.close?.();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus({ preventScroll: true });
    };
  }, []);
  useLayoutEffect(() => {
    if (active) document.getElementById(active)?.scrollIntoView?.({ block: 'nearest' });
  }, [active, query]);

  function open(row?: Choice) {
    if (!row || row.disabled || busy) return;
    if (select) { select.toggle(row.id); return; }
    if (row.url) {
      dismiss();
      location.hash = row.url;
    }
  }

  return createPortal(<dialog ref={dialog} className="library-picker" aria-labelledby={id + '-heading'}
    onClick={e => {
      if (e.target !== e.currentTarget || busy) return;
      const box = e.currentTarget.getBoundingClientRect();
      if (e.clientX < box.left || e.clientX > box.right || e.clientY < box.top || e.clientY > box.bottom) dismiss();
    }}
    onCancel={e => { e.preventDefault(); if (!busy) dismiss(); }}
    onKeyDown={e => {
      e.stopPropagation();
      if (e.nativeEvent.isComposing || e.keyCode === 229 || busy) return;
      if (e.key === 'Escape') { e.preventDefault(); dismiss(); }
    }}>
    <header>
      <h2 id={id + '-heading'}>{title}</h2>
      <IconButton icon="close" disabled={busy} label={t('nav.close')} onClick={dismiss}/>
    </header>
    <label className="library-input">
      <Icon name="search" size={20}/>
      <input ref={input} role="combobox" aria-label={search} placeholder={hint} autoComplete="off"
        spellCheck={false} aria-expanded aria-autocomplete="list" aria-controls={id} aria-activedescendant={active}
        value={query} onChange={e => { setQuery(e.target.value); choose(''); }}
        onKeyDown={e => {
          if (e.nativeEvent.isComposing || e.keyCode === 229 || busy || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
          if (e.key === 'Enter') { e.preventDefault(); if (!e.repeat) open(selected); return; }
          if (!selected || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown')) return;
          e.preventDefault();
          const next = available.indexOf(selected) + (e.key === 'ArrowUp' ? -1 : 1);
          choose(available[(next + available.length) % available.length]!.id);
        }}/>
    </label>
    <div className="library-options scroll" role="listbox" id={id} aria-multiselectable={select ? true : undefined} aria-label={label}>
      {rows.map((row, index) => <div className="library-option" key={row.id} id={id + '-item-' + index}
        role="option" aria-selected={select ? !!row.checked : row === selected} data-current={select && row === selected || undefined} aria-disabled={!!row.disabled || !!busy}
        onMouseDown={e => e.preventDefault()} onClick={() => open(row)}>
        <span className="library-icon" data-status={row.status}>
          {row.status ? <StatusIcon status={row.status}/> : <Icon name={row.icon ?? "folder"} size={21}/>}
        </span>
        <span className="library-meta"><bdi className="clip" title={row.title}>{row.title}</bdi>
          <small className="clip" title={row.detail}>{row.detail}</small></span>
        {row.side && <span className="library-side">{row.side}</span>}
        {!row.disabled && <Icon name={row.checked ? "check" : select ? "plus" : "right"} size={15}/>}
      </div>)}
    </div>
    {!rows.length && <p className="library-message" role="status">{query ? noMatches : empty}</p>}
    {select && filtered.length > rows.length && <p className="library-note" role="status">{select.more}</p>}
    {notice && <p className="library-note" role="status">{notice}</p>}
    <footer>{footer(query)}<Button variant="primary" disabled={busy || (!select && !selected)} onClick={select?.apply ?? (() => open(selected))}>{submit}</Button></footer>
  </dialog>, document.body);
}

type DialogProps = { projects: Project[]; dismiss: () => void };

export function SessionSearch({ projects, dismiss, showAll }: DialogProps & { showAll: (query: string) => void }) {
  const t = useT();
  const { rows, partial } = useLibrary(projects);
  const now = useMinute();
  const entries = rows.map(row => ({
    id: row.id, title: row.title, status: row.status, url: row.url, disabled: row.project.available === false,
    detail: [row.project.name, row.who, row.project.available === false ? t('nav.unavailable') : t(statusLabel[row.status])]
      .filter(Boolean).join('  ·  '),
    side: activity(row.session.when, now),
  }));
  const byId = new Map(rows.map(row => [row.id, row]));
  return <Picker title={t('nav.search')} hint={t('nav.findSession')} search={t('nav.keywords')}
    label={t('nav.recentSessions')} entries={entries} match={(query, entry) => inSession(byId.get(entry.id)!, query)}
    submit={t('nav.openSession')} dismiss={dismiss} empty={t('nav.nothingSaved')} noMatches={t('nav.noMatches')}
    notice={partial ? t('nav.catalogPartial') : undefined}
    footer={query => <button className="library-link" onClick={() => showAll(query)}>
      {t('nav.allSessions')}<Icon name="right" size={14}/>
    </button>}/>;
}

export function ProjectPicker({ projects, dismiss, current, live }: DialogProps & { current?: Project; live: boolean }) {
  const t = useT();
  const backend = useBackend();
  const [error, report] = useState('');
  const [busy, setBusy] = useState(false);
  const active = useRef(false);
  useLayoutEffect(() => { active.current = true; return () => { active.current = false; }; }, []);
  async function browse() {
    if (busy) return;
    if (!live) { dismiss(); location.hash = href('/setup'); return; }
    setBusy(true);
    report('');
    try {
      const result = await backend.act({ type: 'chooseProject' });
      if (!active.current) return;
      if (result.kind !== 'done') {
        if (result.kind !== 'refused' || result.reason.code !== 'approval_declined') report(actionProblem(t, result));
        return;
      }
      const [first] = (await backend.load('projects', {})).data;
      if (!active.current) return;
      if (!first?.id || !first.available) { report(t('nav.unavailable')); return; }
      dismiss();
      location.hash = href('/', { project: first.id });
    } catch { report(t('common.failed')); }
    finally { if (active.current) setBusy(false); }
  }
  const entries = projects.map(p => ({
    id: projectId(p), title: p.name, url: href('/', { project: projectId(p) }),
    detail: p.available === false ? t('nav.unavailable') : t('nav.sessions', { count: p.sessions.length }),
    disabled: p.available === false, side: p === current ? t('nav.projectCurrent') : undefined,
  }));
  return <Picker title={t('nav.projectDialog')} hint={t('nav.projectHint')} search={t('nav.projectHint')}
    entries={entries} label={t('nav.recentProjects')} match={(query, entry) => matches(query, entry.title)}
    submit={t('nav.projectOpen')} dismiss={dismiss} empty={t('nav.noRecent')}
    noMatches={t('nav.noProjectMatches')} notice={error} busy={busy}
    footer={() => <button className="library-link" disabled={busy} onClick={browse}>
      <Icon name="folderplus" size={17}/>{t('nav.browse')}
    </button>}/>;
}
