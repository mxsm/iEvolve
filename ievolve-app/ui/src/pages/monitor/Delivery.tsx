import { useId, useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, Icon, Mark } from '../../components/ui';
import type { Delivery as Report, DeliveryItem } from '../../domain/monitor';
import type { FileDiff } from '../../domain/types';
import { formatNumber, refusalText, useT } from '../../i18n';
import './delivery.css';

function FileChange({ file, expanded = false }: { file: FileDiff; expanded?: boolean }) {
  const [open, setOpen] = useState(expanded);
  return <div className="delivery-file">
    <button aria-expanded={open} onClick={() => setOpen(!open)}>
      <Icon name={open ? 'down' : 'right'} size={15}/>
      <code className="grow"><span className="mute">{file.dir}</span>{file.name}</code>
      <span className="stat mono">
        {!!file.add && <span className="c-ok">+{formatNumber(file.add)}</span>}
        {!!file.del && <span className="c-bad">−{formatNumber(file.del)}</span>}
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
  const t = useT();
  const heading = useId();
  return <section className="delivery-item" aria-labelledby={heading}>
    <header>
      <h2 className="h2" id={heading}>{item.name}</h2>
      <span className="small mute">{item.from}</span>
    </header>
    <div className="delivery-columns">
      <div>
        <h3 className="label">{t('monitor.evidence')}</h3>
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
        {!item.files.length && <p className="mute small">{t('monitor.noFiles')}</p>}
      </div>
    </div>
  </section>;
}

function ExtraChange({ extra, decision }: Pick<Report, 'extra' | 'decision'>) {
  const t = useT();
  const backend = useBackend();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Refused | { kind: 'stale' | 'failed' }>();
  async function decide(value: 'keep' | 'remove') {
    if (busy || value === decision) return;
    setBusy(true);
    setError(undefined);
    try {
      const result = await backend.act({ type: 'extra', decision: value });
      if (result.kind !== 'done') setError(result);
    } catch {
      setError({ kind: 'failed' });
    } finally {
      setBusy(false);
    }
  }
  return <aside className="delivery-extra card" aria-labelledby="delivery-extra-title">
    <h2 className="h2" id="delivery-extra-title"><Mark kind={decision ? 'ok' : 'ask'} size={18}/>{t('monitor.extra')}</h2>
    <p>{extra.why}</p>
    <FileChange file={extra} expanded/>
    <p className="mute small">{t('monitor.impact')}</p>
    <div className="actions">
      <Button aria-pressed={decision === 'keep'} aria-disabled={busy} onClick={() => decide('keep')}>
        {decision === 'keep' && <Icon name="check" size={15}/>}{t('monitor.keep')}
      </Button>
      <Button aria-pressed={decision === 'remove'} aria-disabled={busy} onClick={() => decide('remove')}>
        {decision === 'remove' && <Icon name="check" size={15}/>}{t('monitor.remove')}
      </Button>
    </div>
    {error ? <p className="small c-bad" role="alert">
      {error.kind === 'refused' ? refusalText(t, error.reason) : t(error.kind === 'stale' ? 'monitor.extraChanged' : 'monitor.extraFailed')}
    </p> :
      <p role="status" className={'small ' + (decision ? 'c-ok' : 'c-sun')}>
        {t(busy ? 'monitor.working' : decision === 'keep' ? 'monitor.kept' :
          decision === 'remove' ? 'monitor.removed' : 'monitor.pending')}
      </p>}
  </aside>;
}

export function Delivery({ notice }: { notice?: import('react').ReactNode }) {
  const t = useT();
  const { snapshot, error } = useView('delivery', {});
  if (!snapshot) return <main className="state-page" role="status">{error || t('monitor.loadingDelivery')}</main>;
  const { name, summary, minutes, items, extra, decision } = snapshot.data;
  return <main className="delivery page scroll">
    {notice}
    <header className="page-head">
      <h1>{name}</h1>
      <p>{summary}</p>
      <span className="end small"><Icon name="clock" size={16}/>{t('monitor.minutes', { count: minutes })}</span>
    </header>
    <div className="delivery-layout">
      <div>{items.map((item, index) => <Criterion key={index} item={item}/>)}</div>
      <ExtraChange extra={extra} decision={decision}/>
    </div>
  </main>;
}
