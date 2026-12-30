import { useId, useState } from 'react';
import { href } from '../../app/routes';
import { useView } from '../../backend/context';
import { Icon, Mark } from '../../components/ui';
import type { FileSummary, Project, SessionSummary } from '../../domain/generated';
import { formatNumber, useT } from '../../i18n';
import { Publication, Verification } from '../../components/Verification';
import './delivery.css';

function Changes({ files }: { files: FileSummary[] }) {
  const t = useT();
  return files.map(file => <div key={file.dir + file.name} className="delivery-file evidence-file">
    <Icon name={file.name.endsWith('.md') ? 'doc' : 'file'} size={17}/>
    <code><span className="mute">{file.dir}</span>{file.name}</code>
    <span className="stat"><span className="c-ok">+{formatNumber(file.add)}</span><span className="c-bad">−{formatNumber(file.del)}</span></span>
    {file.criterion != null && <span className="evidence-source mute small">{t(file.edited ? 'monitor.assigned' : 'monitor.suggested')}</span>}
  </div>);
}

function Report({ session }: { session: SessionSummary }) {
  const t = useT();
  const heading = useId();
  const { snapshot, error } = useView('evidence', { id: session.id }, session.status + session.revision);
  if (!snapshot) return <p role="status">{error || t('monitor.loadingDelivery')}</p>;
  const { id, checks, criteria, files, withheld, verdict } = snapshot.data;
  if (id !== session.id) return <p role="alert">{t('monitor.changed')}</p>;
  const extra = files.filter(f => f.criterion == null || !criteria[f.criterion]);
  return <>
    <header className="page-head evidence-head">
      <h1>{t('monitor.passed', checks)}</h1>
      <p><Mark kind={verdict === 'passed' ? 'ok' : verdict === 'failed' ? 'bad' : 'idle'} size={18}/>
        {verdict ? t(`panel.task.${verdict}`) : t('monitor.provisional')}</p>
      <a className="end btn" href={href(`/session/${id}`)}><Icon name="back" size={16}/>{t('monitor.back')}</a>
    </header>
    <Publication status={snapshot.data.publication}/>
    <div className="delivery-layout">
      <div>
        {!criteria.length && <p className="mute">{t('panel.emptyCriteria')}</p>}
        {criteria.map(({ criterion, receipt }, i) => {
          const related = files.filter(file => file.criterion === i);
          return <section className="delivery-item" key={i} aria-labelledby={heading + i}>
            <header>
              <h2 className="h2" id={heading + i}><Mark kind={criterion.state} size={18} label/>{criterion.name}</h2>
              <span className="small mute">{criterion.from === 'session' ? t('panel.savedCheck') : criterion.from}</span>
            </header>
            <div className="delivery-columns">
              <div>
                <h3 className="label">{t('monitor.evidence')}</h3>
                {criterion.how && <code className="evidence-command">{criterion.how}</code>}
                <Verification proof={criterion.verification}/>
                {receipt ? <>
                  <p className="small mute">{receipt.finished} · {receipt.durationMs} ms</p>
                  <pre className="evidence-output scroll" tabIndex={0} role="region" aria-label={t('panel.output')}>{receipt.output}</pre>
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
      <aside className="delivery-extra card" aria-labelledby={heading}>
        <h2 className="h2" id={heading}><Icon name="file"/>{t('monitor.unassigned')}</h2>
        {extra.length ? <div><Changes files={extra}/></div> : <p className="small mute">{t('monitor.none')}</p>}
        {withheld > 0 && <p className="evidence-withheld small" role="status"><Icon name="lock" size={16}/>{t('monitor.withheld', { count: withheld })}</p>}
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
    {current ? <label className="evidence-select">
      <Icon name="task" size={17}/>{t('nav.delivery')}
      <select value={current.session.id} onChange={e => select(e.target.value)}>
        {sessions.map(({ name, session }) => <option key={session.id} value={session.id}>{name} · {session.name}</option>)}
      </select>
    </label> : <header className="page-head"><h1>{t('nav.delivery')}</h1></header>}
    {current ? <Report key={current.session.id} session={current.session}/> :
      <p className="state-page" role="status"><Icon name={error ? 'warn' : 'task'} size={32}/>{error || t('monitor.noRecords')}</p>}
  </main>;
}
