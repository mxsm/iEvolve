import { Fragment, useId, useState } from 'react';
import { useBackend } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, Icon, Mark, Options } from '../../components/ui';
import type { FileDiff, Recovery, SessionItem } from '../../domain/types';
import { formatNumber, refusalText, useT } from '../../i18n';
import './resolution.css';

function RecoveredFile({ file, expanded }: { file: FileDiff; expanded: boolean }) {
  const [open, setOpen] = useState(expanded);
  return <div className="recovered-file">
    <button aria-expanded={open} onClick={() => setOpen(!open)}>
      <Icon name={open ? 'down' : 'right'} size={14}/>
      <code>{file.dir}{file.name}</code>
      {!!file.add && <span className="c-ok">+{formatNumber(file.add)}</span>}
      {!!file.del && <span className="c-bad">−{formatNumber(file.del)}</span>}
      <span className="small mute">{file.why}</span>
    </button>
    {open && <div className="diff">{file.lines.map(({ sign, n, text }, index) =>
      <div key={index} className={'diff-line ' + (sign === '-' ? 'del' : sign === '+' ? 'add' : '')}>
        <span className="n">{n}</span><span className="s">{sign}</span><span className="t">{text}</span>
      </div>)}</div>}
  </div>;
}

function RecoveryDetails({ recovery }: { recovery: Recovery }) {
  const t = useT();
  return <>
    <p className="mute">{recovery.note}</p>
    <ol className="recovery-steps">
      {recovery.steps.map(step => <li key={step.what}>
        {step.state === 'again' ? <span className="c-ok"><Icon name="again" size={16}/></span>
          : <Mark kind={step.state}/>}
        <span className="grow">{step.verb} <code>{step.what}</code></span>
        <span className={step.state === 'ask' ? 'small c-sun' : 'small mute'}>{step.result}</span>
      </li>)}
    </ol>
    <h3>{t('session.changes')}</h3>
    <div className="recovered-files">
      {recovery.files.map((file, i) => <RecoveredFile key={file.dir + file.name} file={file} expanded={i === 0}/>)}
    </div>
  </>;
}

type Props = { id: string; item: SessionItem; onLog?: () => void };

export function Resolution({ id, item, onLog }: Props) {
  const t = useT();
  const backend = useBackend();
  const [selected, select] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<'session.changed' | 'session.failed' | Refused>();
  const heading = useId();
  const note = useId();
  if (item.kind !== 'broken' && item.kind !== 'recovery') return null;

  async function resolve(choice: number) {
    if (busy) return;
    setError(undefined);
    setBusy(true);
    try {
      const result = await backend.act({ type: 'resolve', id, choice });
      if (result.kind === 'refused') setError(result);
      if (result.kind === 'stale') setError('session.changed');
    } catch {
      setError('session.failed');
    } finally {
      setBusy(false);
    }
  }

  return <section aria-labelledby={heading} className={'resolution error-card ' + (item.kind === 'broken' ? 'bad' : 'ask')}>
    {item.kind === 'broken' ? <>
      <h2 id={heading}><Mark kind="bad" size={19}/>{item.run.title}</h2>
      <dl className="kv">
        {item.run.facts.map(([label, value]) => <Fragment key={label}><dt>{label}</dt><dd>{value}</dd></Fragment>)}
      </dl>
      <Options label={t('session.recovery')} value={selected} onChange={select}
        options={item.run.ways.map(({ title, note }, key) => ({ key, title, note }))}/>
      <div className="actions">
        <Button variant="primary" size="m" disabled={busy} onClick={() => resolve(selected)}>
          {item.run.ways[selected]?.action}
        </Button>
        {onLog && <Button size="m" onClick={onLog}>{t('session.viewLog')}</Button>}
      </div>
    </> : <>
      <h2 id={heading}><Mark kind="ask" size={19}/>{item.recovery.title}</h2>
      <RecoveryDetails recovery={item.recovery}/>
      <div className="actions">
        <Button variant="primary" size="m" disabled={busy} onClick={() => resolve(0)}>{t('session.continue')}</Button>
        <Button size="m" aria-describedby={note} disabled={busy} onClick={() => resolve(1)}>{t('session.retry')}</Button>
        <Button size="m" disabled={busy} onClick={() => resolve(2)}>{t('session.pause')}</Button>
        <span id={note} className="small mute">{item.recovery.footnote}</span>
      </div>
    </>}
    {busy && <p role="status">{t('session.working')}</p>}
    {error && <p role="alert" className="c-bad">{typeof error === 'string' ? t(error) : refusalText(t, error.reason)}</p>}
  </section>;
}
