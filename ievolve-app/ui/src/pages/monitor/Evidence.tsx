import { useState } from 'react';
import { href } from '../../app/routes';
import { useView } from '../../backend/context';
import { Icon, Mark } from '../../components/ui';
import type { FileSummary, Project, SessionSummary } from '../../domain/generated';
import { formatNumber, useT } from '../../i18n';
import { Publication, Verification } from '../../components/Verification';
import { TaskRail } from './TaskRail';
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

function Report({ session, project }: { session: SessionSummary; project: string }) {
  const t = useT();
  const { snapshot, error } = useView('evidence', { id: session.id }, session.status + session.revision);
  if (!snapshot) return <p role="status">{error || t('monitor.loadingDelivery')}</p>;
  const { id, checks, criteria, files, withheld, verdict } = snapshot.data;
  if (id !== session.id) return <p role="alert">{t('monitor.changed')}</p>;
  const extra = files.filter(f => f.criterion == null || !criteria[f.criterion]);
  const route = `/session/${id}` as const;
  const mark = verdict === 'passed' ? 'ok' : verdict === 'failed' ? 'bad' : 'idle';
  return <section className="record-details">
    <div className="record-heading">
      <h2>{session.name}</h2>
      <span className="task-pill" data-state={mark === 'ok' ? 'done' : mark}>
        <Mark kind={mark} size={16}/>{verdict ? t(`panel.task.${verdict}`) : t('monitor.provisional')}
      </span>
    </div>
    <p className="record-origin">{project} · {t('monitor.passed', checks)}</p>
    <Publication status={snapshot.data.publication}/>
    <h3>{t('panel.criteria')}</h3>
    {!criteria.length && <p className="mute">{t('panel.emptyCriteria')}</p>}
    {criteria.map(({ criterion, receipt }, i) => {
      const related = files.filter(file => file.criterion === i);
      return <details className="reader-item evidence-review" key={i} open={i === 0 || criterion.state === 'bad'}>
        <summary>
          <Mark kind={criterion.state} size={19} label/>
          <span>{criterion.name}<span className="small mute">{criterion.from === 'session' ? t('panel.savedCheck') : criterion.from}</span></span>
          <span className="small mute">{receipt && receipt.durationMs + ' ms'}</span>
          <Icon name="right" size={16}/>
        </summary>
        <h4>{t('monitor.evidence')}</h4>
        {criterion.how && <code className="evidence-command">{criterion.how}</code>}
        <Verification proof={criterion.verification}/>
        {receipt ? <>
          <p className="small mute">{receipt.finished}</p>
          <pre className="evidence-output scroll" tabIndex={0} role="region" aria-label={t('panel.output')}>{receipt.output}</pre>
          {receipt.truncated && <p className="small mute">{t('monitor.truncated')}</p>}
        </> : <p className="small mute">{t('panel.noEvidence')}</p>}
        <h4>{t('monitor.linkedFiles')}</h4>
        {related.length ? <Changes files={related}/> : <p className="mute small">{t('monitor.unlinked')}</p>}
      </details>;
    })}
    <h3>{t('monitor.deliveryScope')}</h3>
    <p className="evidence-stats">
      <Icon name="branch" size={17}/>{t('monitor.visibleFiles', { value: files.length })}
      <span className="c-ok">+{formatNumber(files.reduce((sum, file) => sum + file.add, 0))}</span>
      <span className="c-bad">−{formatNumber(files.reduce((sum, file) => sum + file.del, 0))}</span>
    </p>
    {extra.length > 0 && <><h4>{t('monitor.unassigned')}</h4><Changes files={extra}/></>}
    {files.length > 0 && !extra.length && <p className="small mute">{t('monitor.none')}</p>}
    {withheld > 0 && <p className="evidence-withheld small" role="status"><Icon name="lock" size={16}/>{t('monitor.withheld', { count: withheld })}</p>}
    <p className="small mute">{t('monitor.review')}</p>
    <div className="section-actions">
      <a className="section-link" href={href(route, files.length ? { scene: 'review' } : {})}>
        {t(files.length ? 'monitor.viewDiff' : 'monitor.back')}<Icon name="right" size={16}/>
      </a>
      <a className="btn primary" href={href(route, { scene: 'check' })}>{t('monitor.openEvidence')}</a>
    </div>
  </section>;
}

export function Evidence({ projects, initial, error }: { projects: Project[]; initial?: string; error?: string }) {
  const t = useT();
  const [selected, select] = useState(initial);
  const sessions = projects.flatMap(p => p.sessions.map(session => ({ session, name: p.name, project: p.id })))
    .sort((a, b) => (Date.parse(b.session.when ?? '') || 0) - (Date.parse(a.session.when ?? '') || 0));
  if (!sessions.length) return <main className="state-page evidence-page" role="status">
    <Icon name={error ? 'warn' : 'task'} size={32}/>{error || t('monitor.noRecords')}
  </main>;
  // Never replace an explicitly requested result with another session's receipt.
  const current = selected ? sessions.find(row => row.session.id === selected) ??
    sessions.find(row => row.project === selected) : sessions[0];
  return <main className="page evidence-page">
    <div className="record-layout">
      <TaskRail title={t('monitor.recentDelivery')} selected={current?.session.id ?? ''} select={select}
        entries={sessions.map(({ name, session }) => ({ ...session, task: session.name, project: name }))}/>
      {current ? <Report key={current.session.id} session={current.session} project={current.name}/> :
        <p className="state-page" role="status"><Icon name="warn" size={32}/>{error || t('monitor.changed')}</p>}
    </div>
  </main>;
}
