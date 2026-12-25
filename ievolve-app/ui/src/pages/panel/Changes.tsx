import { useEffect, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import type { SessionView } from '../../backend/contract';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon } from '../../components/ui';
import type { DiffLine } from '../../domain/types';
import './changes.css';

type FileProps = { id: string; scene?: string; file: number; count: number };
type Selection = { index: number; text: string };
const size = 200;

function Rows({ id, scene, file, offset, start, end, select, selected }: FileProps & {
  offset: number; start: number; end: number; select: (value: Selection) => void; selected?: number;
}) {
  const { snapshot, error } = useView('diff', { id, scene, file, offset, limit: size });
  if (!snapshot) return <p role="status">{error ?? '正在加载…'}</p>;
  return snapshot.data.rows.slice(start - offset, end - offset).map((row: DiffLine, i) => {
    const index = start + i;
    const className = 'diff-line ' + (row.sign === '+' ? 'add' : row.sign === '-' ? 'del' : '');
    const content = <><span className="n">{row.n}</span><span className="s">{row.sign}</span><span className="t">{row.text}</span></>;
    return row.sign ? <button key={index} className={className} aria-pressed={selected === index}
      title="添加行内意见" onClick={() => select({ index, text: row.note ?? '' })}>{content}</button>
      : <div key={index} className={className}>{content}</div>;
  });
}

function LongDiff({ range, choose }: { range: FileProps; choose: (value: Selection) => void }) {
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
      end={Math.min(end, offset + size)} select={choose}/>);
  }
  return <div className="big-diff scroll" ref={ref} tabIndex={0} role="region" aria-label="长文件改动">
    <div style={{ height: virtual.getTotalSize() }}>
      <div style={{ transform: `translateY(${start * 24}px)` }}>{pages}</div>
    </div>
  </div>;
}

function FileChanges(props: FileProps) {
  const backend = useBackend();
  const [selection, select] = useState<Selection>();
  const [notice, setNotice] = useState('');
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
      setNotice(result.kind === 'done' ? '已发到对话' : result.kind === 'refused' ? result.reason : '改动已更新');
    } finally { setBusy(false); }
  }

  function choose(value: Selection) { select(value); setNotice(''); }
  return <>
    <div className="diff">
      {props.count > size ? <LongDiff range={props} choose={choose}/> :
        <Rows {...props} offset={0} start={0} end={props.count} select={choose} selected={selection?.index}/>}
    </div>
    {selection && <div className="line-comment">
      <textarea aria-label="行内意见" ref={input} value={selection.text} rows={2} placeholder="写下你对这一行的意见"
        onChange={e => select({ ...selection, text: e.target.value })}
        onKeyDown={e => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === 'Escape') { e.stopPropagation(); select(undefined); }
          if (e.ctrlKey && e.key === 'Enter') { e.stopPropagation(); void send(); }
        }}/>
      <div className="actions">
        <Button size="s" variant="primary" disabled={busy || !selection.text.trim()} onClick={send}>现在发给它</Button>
        <Button size="s" onClick={() => select(undefined)}>取消</Button>
      </div>
    </div>}
    {notice && <p className="small mute" role="status">{notice}</p>}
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
      <span className="stat"><span className="c-ok">+{entry.add}</span><span className="c-bad">−{entry.del}</span></span>
      <span className="mute reason">{entry.why}</span>
    </button>
    {open && <FileChanges id={id} file={file} count={count} scene={scene}/>}
  </section>;
}

export function Changes({ session, scene, target }: { session: SessionView; scene?: string; target: string }) {
  return <div className="changes scroll">
    <div className="change-summary small">{session.diffNote ?? '这次的全部改动'}
      <span className="mute">{session.files.length} 个文件</span>
      <span className="c-ok">+{session.files.reduce((n, f) => n + f.add, 0)}</span>
      <span className="c-bad">−{session.files.reduce((n, f) => n + f.del, 0)}</span>
    </div>
    {!session.files.length && <p className="state-page">还没有改动</p>}
    {session.files.map((file, index) => <FileSection key={file.name} session={session} scene={scene} target={target}
      id={session.id} file={index} count={file.count}/>)}
  </div>;
}
