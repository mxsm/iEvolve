import { useId, useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon, Mark } from '../../components/ui';
import type { Delivery as Report, DeliveryItem } from '../../domain/monitor';
import type { FileDiff } from '../../domain/types';
import './delivery.css';

function FileChange({ file, expanded = false }: { file: FileDiff; expanded?: boolean }) {
  const [open, setOpen] = useState(expanded);
  return <div className="delivery-file">
    <button aria-expanded={open} onClick={() => setOpen(!open)}>
      <Icon name={open ? 'down' : 'right'} size={15}/>
      <code className="grow"><span className="mute">{file.dir}</span>{file.name}</code>
      <span className="stat mono">
        {!!file.add && <span className="c-ok">+{file.add}</span>}
        {!!file.del && <span className="c-bad">−{file.del}</span>}
      </span>
    </button>
    {open && <div className="diff">
      {file.lines.map(({ n, sign, text }, index) => (
        <div key={index} className={'diff-line ' + (sign === '+' ? 'add' : sign === '-' ? 'del' : '')}>
          <span className="n">{n}</span><span className="s">{sign}</span><span className="t">{text}</span>
        </div>
      ))}
    </div>}
  </div>;
}

function Criterion({ item }: { item: DeliveryItem }) {
  const heading = useId();
  return <section className="delivery-item" aria-labelledby={heading}>
    <header>
      <h2 className="h2" id={heading}>{item.name}</h2>
      <span className="small mute">{item.from}</span>
    </header>
    <div className="delivery-columns">
      <div>
        <h3 className="label">验收证据</h3>
        <ul>
          {item.proof.map(({ state, title, text }) => <li key={title}>
            <Mark kind={state} label/>
            <div>{title}<p className="small mute">{text}</p></div>
          </li>)}
        </ul>
      </div>
      <div>
        <h3 className="label">{item.note}</h3>
        {item.files.map(file => <FileChange key={file.dir + file.name} file={file}/>)}
        {!item.files.length && <p className="mute small">只检查结果，没有单独改动文件。</p>}
      </div>
    </div>
  </section>;
}

function ExtraChange({ extra, decision }: Pick<Report, 'extra' | 'decision'>) {
  const backend = useBackend();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function decide(value: 'keep' | 'remove') {
    if (busy || value === decision) return;
    setBusy(true);
    setError('');
    try {
      const result = await backend.act({ type: 'extra', decision: value });
      if (result.kind === 'refused') setError(result.reason);
      if (result.kind === 'stale') setError('改动已变化，请核对后再试。');
    } catch {
      setError('操作失败，请重试。');
    } finally {
      setBusy(false);
    }
  }
  return <aside className="delivery-extra card" aria-labelledby="delivery-extra-title">
    <h2 className="h2" id="delivery-extra-title"><Mark kind={decision ? 'ok' : 'ask'} size={18}/>未对应完成标准的改动</h2>
    <p>{extra.why}</p>
    <FileChange file={extra} expanded/>
    <p className="mute small">保留会把这项改动一起交付。移除只从本次交付中排除它，不影响其他文件。</p>
    <div className="actions">
      <Button aria-pressed={decision === 'keep'} aria-disabled={busy} onClick={() => decide('keep')}>
        {decision === 'keep' && <Icon name="check" size={15}/>}保留改动
      </Button>
      <Button aria-pressed={decision === 'remove'} aria-disabled={busy} onClick={() => decide('remove')}>
        {decision === 'remove' && <Icon name="check" size={15}/>}移除改动
      </Button>
    </div>
    {error ? <p className="small c-bad" role="alert">{error}</p> :
      <p role="status" className={'small ' + (decision ? 'c-ok' : 'c-sun')}>
        {busy ? '正在处理…' : decision === 'keep' ? '已保留这项改动。' : decision === 'remove' ? '已移除这项改动。' : '等你决定是否保留。'}
      </p>}
  </aside>;
}

export function Delivery({ notice }: { notice?: import('react').ReactNode }) {
  const { snapshot, error } = useView('delivery', {});
  if (!snapshot) return <main className="state-page" role="status">{error || '正在加载交付记录…'}</main>;
  const { name, summary, minutes, items, extra, decision } = snapshot.data;
  return <main className="delivery page scroll">
    {notice}
    <header className="page-head">
      <h1>{name}</h1>
      <p>{summary}</p>
      <span className="end small"><Icon name="clock" size={16}/>用时 {minutes} 分钟</span>
    </header>
    <div className="delivery-layout">
      <div>{items.map(item => <Criterion key={item.name} item={item}/>)}</div>
      <ExtraChange extra={extra} decision={decision}/>
    </div>
  </main>;
}
