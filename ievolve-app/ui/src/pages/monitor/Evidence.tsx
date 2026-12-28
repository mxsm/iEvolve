import { useState } from 'react';
import { href } from '../../app/routes';
import { useView } from '../../backend/context';
import { Mark } from '../../components/ui';
import type { FileSummary, Project, SessionSummary } from '../../domain/generated';
import { formatNumber, useT } from '../../i18n';
import './delivery.css';

function Changes({ files }: { files: FileSummary[] }) {
  const t = useT();
  return files.map(file => <div key={file.dir + file.name} className="delivery-file evidence-file">
    <code><span className="mute">{file.dir}</span>{file.name}</code>
    <span className="mono"><span className="c-ok">+{formatNumber(file.add)}</span> <span className="c-bad">−{formatNumber(file.del)}</span></span>
    {file.criterion != null && <span className="mute small">{t(file.edited ? 'monitor.assigned' : 'monitor.suggested')}</span>}
  </div>);
}

function Report({ session }: { session: SessionSummary }) {
  const t = useT();
  const { snapshot, error } = useView('evidence', { id: session.id }, session.status + session.revision);
  if (!snapshot) return <p role="status">{error || t('monitor.loadingDelivery')}</p>;
  const { id, checks, criteria, files, withheld, verdict } = snapshot.data;
  if (id !== session.id) return <p role="alert">{t('monitor.changed')}</p>;
  const extra = files.filter(f => f.criterion == null || !criteria[f.criterion]);
  return <>
    <header className="page-head">
      <h1>{t('monitor.passed', checks)}</h1>
      <p>{verdict ? t(`panel.task.${verdict}`) : t('monitor.provisional')}</p>
      <a className="end btn s" href={href(`/session/${id}`)}>{t('monitor.back')}</a>
    </header>
    <div className="delivery-layout">
      <div>
        {!criteria.length && <p className="mute">{t('panel.emptyCriteria')}</p>}
        {criteria.map(({ criterion, receipt }, i) => {
          const related = files.filter(file => file.criterion === i);
          return <section className="delivery-item" key={i}>
            <header>
              <Mark kind={criterion.state} label/>
              <h2 className="h2">{criterion.name}</h2>
              <span className="small mute">{criterion.from === 'session' ? t('panel.savedCheck') : criterion.from}</span>
            </header>
            <div className="delivery-columns">
              <div>
                <h3 className="label">{t('monitor.evidence')}</h3>
                <code>{criterion.how}</code>
                {receipt ? <>
                  <p className="small mute">{receipt.finished} · {receipt.durationMs} ms</p>
                  <pre className="evidence-output">{receipt.output}</pre>
                  {receipt.truncated && <p className="small mute">{t('monitor.truncated')}</p>}
                </> : <p className="small mute">{t('panel.noEvidence')}</p>}
              </div>
              <div>
                <h3 className="label">{t('panel.diff')}</h3>
                {related.length ? <Changes files={related}/> : <p className="mute small">{t('monitor.unlinked')}</p>}
              </div>
            </div>
          </section>;
        })}
      </div>
      <aside className="delivery-extra card">
        <h2 className="h2">{t('monitor.unassigned')}</h2>
        {extra.length ? <Changes files={extra}/> : <p className="small mute">{t('monitor.none')}</p>}
        {withheld > 0 && <p role="status">{t('monitor.withheld', { count: withheld })}</p>}
        <p className="small mute">{t('monitor.review')}</p>
      </aside>
    </div>
  </>;
}

export function Evidence({ projects, initial, error }: { projects: Project[]; initial?: string; error?: string }) {
  const t = useT();
  const [selected, select] = useState(initial);
  const sessions = projects.flatMap(p => p.sessions.map(session => ({ session, name: p.name })));
  const current = sessions.find(row => row.session.id === selected) ?? sessions.at(-1);
  return <main className="delivery page scroll">
    <label className="evidence-select">
      {t('nav.delivery')}
      {sessions.length > 0 && <select value={current?.session.id} onChange={e => select(e.target.value)}>
        {sessions.map(({ name, session }) => <option key={session.id} value={session.id}>{name} · {session.name}</option>)}
      </select>}
    </label>
    {current ? <Report key={current.session.id} session={current.session}/> :
      <p role="status">{error || t('monitor.noRecords')}</p>}
  </main>;
}
