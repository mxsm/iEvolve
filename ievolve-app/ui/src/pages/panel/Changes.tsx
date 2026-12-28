import { useEffect, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import type { SessionView } from '../../backend/contract';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, Icon } from '../../components/ui';
import type { DiffLine } from '../../domain/types';
import { formatNumber, refusalText, useT } from '../../i18n';
import './changes.css';

type FileProps = { id: string; scene?: string; file: number; count: number };
type Selection = { index: number; text: string };
const size = 200;

function Rows({ id, scene, file, offset, start, end, select, selected }: FileProps & {
  offset: number; start: number; end: number; select: (value: Selection) => void; selected?: number;
}) {
  const t = useT();
  const { snapshot, error } = useView('diff', { id, scene, file, offset, limit: size });
  if (!snapshot) return <p role="status">{error ?? t('common.loading')}</p>;
  return snapshot.data.rows.slice(start - offset, end - offset).map((row: DiffLine, i) => {
    const index = start + i;
    const className = 'diff-line ' + (row.sign === '+' ? 'add' : row.sign === '-' ? 'del' : '');
    const content = <><span className="n">{row.n}</span><span className="s">{row.sign}</span><span className="t">{row.text}</span></>;
    return row.sign ? <button key={index} className={className} aria-pressed={selected === index}
      title={t('panel.addComment')} onClick={() => select({ index, text: row.note ?? '' })}>{content}</button>
      : <div key={index} className={className}>{content}</div>;
  });
}

function LongDiff({ range, choose, selected }: { range: FileProps; choose: (value: Selection) => void; selected?: number }) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({
    count: range.count, getScrollElement: () => ref.current, estimateSize: () => 24, overscan: 10,
  });
  const rows = virtual.getVirtualItems();
  const start = rows[0]?.index ?? 0;
  const end = (rows.at(-1)?.index ?? -1) + 1;
  const pages = [];
  for (let offset = Math.floor(start / size) * size; offset < end; offset += size) {
    pages.push(<Rows key={offset} {...range} offset={offset} start={Math.max(offset, start)}
      end={Math.min(end, offset + size)} select={choose} selected={selected}/>);
  }
  return <div className="big-diff scroll" ref={ref} tabIndex={0} role="region" aria-label={t('panel.largeDiff')}>
    <div style={{ height: virtual.getTotalSize() }}>
      <div style={{ transform: `translateY(${start * 24}px)` }}>{pages}</div>
    </div>
  </div>;
}

function FileChanges(props: FileProps) {
  const backend = useBackend();
  const t = useT();
  const [selection, select] = useState<Selection>();
  const [notice, setNotice] = useState<'panel.sent' | 'panel.updated' | 'panel.sendFailed' | Refused>();
  const [busy, setBusy] = useState(false);
  const input = useRef<HTMLTextAreaElement>(null);
  useEffect(() => { if (selection) input.current?.focus(); }, [selection?.index]);
  async function send() {
    if (!selection || !selection.text.trim() || busy) return;
    setBusy(true);
    try {
      const result = await backend.act({ type: 'comment', id: props.id, file: props.file,
        line: selection.index, scene: props.scene, text: selection.text.trim() });
      if (result.kind === 'done') select(undefined);
      setNotice(result.kind === 'done' ? 'panel.sent' : result.kind === 'refused' ? result : 'panel.updated');
    } catch {
      setNotice('panel.sendFailed');
    } finally { setBusy(false); }
  }

  function choose(value: Selection) { select(value); setNotice(undefined); }
  return <>
    <div className="diff">
      {props.count > size ? <LongDiff range={props} choose={choose} selected={selection?.index}/> :
        <Rows {...props} offset={0} start={0} end={props.count} select={choose} selected={selection?.index}/>}
    </div>
    {selection && <div className="line-comment">
      <textarea aria-label={t('panel.comment')} ref={input} value={selection.text} rows={2} placeholder={t('panel.commentHint')}
        onChange={e => select({ ...selection, text: e.target.value })}
        onKeyDown={e => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === 'Escape') { e.stopPropagation(); select(undefined); }
          if (e.ctrlKey && e.key === 'Enter') { e.stopPropagation(); void send(); }
        }}/>
      <div className="actions">
        <Button size="s" variant="primary" disabled={busy || !selection.text.trim()} onClick={send}>{t('panel.send')}</Button>
        <Button size="s" onClick={() => select(undefined)}>{t('panel.cancel')}</Button>
      </div>
    </div>}
    {notice && <p className="small mute" role="status">{typeof notice === 'string' ? t(notice) : refusalText(t, notice.reason)}</p>}
  </>;
}

function FileSection({ session, scene, target, file, count, id }: FileProps & { session: SessionView; target: string }) {
  const entry = session.files[file]!;
  const focus = target === 'diff:' + entry.name;
  const [open, setOpen] = useState(focus || (file < 2 && !target.includes(':')));
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!focus) return;
    setOpen(true);
    ref.current?.scrollIntoView?.({ block: 'nearest' });
  }, [focus]);
  return <section className="change-file">
    <button ref={ref} className="file-head" aria-expanded={open} onClick={() => setOpen(!open)}>
      <Icon name={open ? 'down' : 'right'} size={13}/>
      <code><span className="mute">{entry.dir}</span>{entry.name}</code>
      <span className="stat"><span className="c-ok">+{formatNumber(entry.add)}</span><span className="c-bad">−{formatNumber(entry.del)}</span></span>
      <span className="mute reason">{entry.why}</span>
    </button>
    {open && <FileChanges id={id} file={file} count={count} scene={scene}/>}
  </section>;
}

export function Changes({ session, scene, target }: { session: SessionView; scene?: string; target: string }) {
  const t = useT();
  return <div className="changes scroll">
    <div className="change-summary small">{session.diffNote ?? t('panel.allChanges')}
      <span className="mute">{t('panel.files', { count: session.files.length })}</span>
      <span className="c-ok">+{formatNumber(session.files.reduce((n, f) => n + f.add, 0))}</span>
      <span className="c-bad">−{formatNumber(session.files.reduce((n, f) => n + f.del, 0))}</span>
    </div>
    {!session.files.length && <p className="state-page">{t('panel.emptyDiff')}</p>}
    {session.files.map((file, index) => <FileSection key={file.name} session={session} scene={scene} target={target}
      id={session.id} file={index} count={file.count}/>)}
  </div>;
}
