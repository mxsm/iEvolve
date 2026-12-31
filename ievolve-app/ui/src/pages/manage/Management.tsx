import { useEffect, useReducer, useState, type ReactNode } from 'react';
import { href, useRoute } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { ApprovalCard } from '../../components/ApprovalCard';
import { Button, IconButton } from '../../components/ui';
import type { Action, Project } from '../../domain/generated';
import { refusalText, useT } from '../../i18n';
import { useProjectScope } from '../native/ProjectScope';
import { PageHeading } from '../settings/Preferences';
import { ReviewDialog } from './ReviewDialog';
import './packs.css';
import './knowledge.css';

export type Act = (action: Action) => void;

export function Management({ projects, title, detail, children }: {
  projects: Project[]; title: string; detail: string;
  children: (project: string, version: string, act: Act) => ReactNode;
}) {
  const t = useT();
  const route = useRoute();
  const { project, picker, alert } = useProjectScope(projects, route);
  const [tick, refresh] = useReducer(n => n + 1, 0);
  const heading = (busy: boolean) => <PageHeading title={title} detail={detail}
    control={<div className="actions tool-scope">
      {picker(busy)}
      {project && <IconButton icon="reload" label={t('memory.reload')} disabled={busy} onClick={refresh}/>}
    </div>}/>;
  return <main className="preferences scroll tool-settings" data-ready>
    <div className="pref-content">
      {alert}
      {project ? <Decisions project={project} key={project} refresh={refresh} heading={heading} modal>
        {act => children(project, route.path + ':' + tick, act)}
      </Decisions> : <>{heading(false)}<p role="status">{t('native.pickProject')}</p></>}
    </div>
  </main>;
}

export function Decisions({project, refresh, children, onDone, modal, heading}: {
  modal?: boolean; heading?: (busy: boolean) => ReactNode;
  onDone?: (action: Action) => void;
  project: string; refresh: () => void; children: (act: (action: Action) => void) => ReactNode;
}) {
  const t = useT();
  const backend = useBackend();
  const { path } = useRoute();
  const [busy, setBusy] = useState(false);
  const [status, report] = useState('');
  useEffect(() => report(''), [path]);
  const [poll, next] = useReducer(n => n + 1, 0);
  const approval = useView('knowledgeReview', { project }, String(poll));
  const request = approval.snapshot?.data;
  useEffect(() => {
    if (!busy && !request) return;
    const timer = setTimeout(next, 300);
    return () => clearTimeout(timer);
  }, [busy, approval]);
  useEffect(() => {
    if (request && !modal) document.querySelector('.knowledge .approval-card')?.scrollIntoView?.({ block: 'start' });
  }, [request?.id, modal]);
  const submit = async (action: Action) => {
    if (busy || request) return;
    setBusy(true);
    report('');
    try {
      const result = await backend.act(action);
      if (result.kind === 'done' && result.session) location.hash = href(`/session/${result.session}`);
      else if (result.kind === 'done') {
        const op = action.type === 'manageKnowledge' ? action.change.op : undefined;
        report(t(heading ? 'tools.actionDone' : op === 'acceptProposal' ? 'memory.approved' : op === 'ignoreProposal' ? 'memory.dismissed' : 'memory.updated'));
        onDone?.(action);
      }
      else if (result.kind === 'stale') report(t(heading ? 'tools.changed' : 'memory.staleReview'));
      else if (result.reason.code === 'approval_declined') report(t('memory.deny'));
      else if (result.reason.code === 'pack_review_changed') report(t('memory.staleReview'));
      else report(refusalText(t, result.reason));
    } catch { report(t('common.failed')); }
    finally { setBusy(false); refresh(); next(); }
  };
  return <>
    {heading?.(busy || !!request)}
    <div className={modal ? 'knowledge-feedback' : 'actions'}>
      {!modal && <Button size="s" disabled={busy} onClick={refresh}>{t('memory.reload')}</Button>}
      <p role="status">{status || (busy && t('memory.waiting'))}</p>
    </div>
    {request && (modal ? <ReviewDialog key={request.id} request={request} refresh={next}/> :
      <ApprovalCard key={request.id} request={request} onAnswered={next}/>)}
    <fieldset className="knowledge-controls" disabled={busy || !!request}>
      {children(submit)}
    </fieldset>
  </>;
}
