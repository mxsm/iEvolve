import { useEffect, useReducer, useState, type ReactNode } from 'react';
import { href, useRoute } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { ApprovalCard } from '../../components/ApprovalCard';
import { Button } from '../../components/ui';
import type { Action, Project } from '../../domain/generated';
import { refusalText, useT } from '../../i18n';
import './packs.css';
import './knowledge.css';

export function Management({ projects, title, children }: {
  projects: Project[]; title: string; children: (project: string) => ReactNode;
}) {
  const t = useT();
  const route = useRoute();
  const [selected, choose] = useState(route.project ?? '');
  useEffect(() => choose(route.project ?? ''), [route.project]);
  const project = projects.find(p => p.id === selected)?.id ?? projects[0]?.id;
  return <main className="knowledge page scroll packs tools-page">
    <header className="page-head">
      <h1>{title}</h1>
      {project && <select aria-label={t('nav.project')} value={project} onChange={e => { choose(e.target.value); location.hash = href(route.path,{project:e.target.value}); }}>
        {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
      </select>}
    </header>
    {project ? children(project) : <p>{t('nav.noProjects')}</p>}
  </main>;
}

export function Decisions({project, refresh, children, onDone}: {
  onDone?: (action: Action) => void;
  project: string; refresh: () => void; children: (act: (action: Action) => void) => ReactNode;
}) {
  const t = useT();
  const backend = useBackend();
  const [busy, setBusy] = useState(false);
  const [status, report] = useState('');
  const [poll, next] = useReducer(n => n + 1, 0);
  const approval = useView('knowledgeReview', { project }, String(poll));
  const request = approval.snapshot?.data;
  useEffect(() => {
    if (!busy && !request) return;
    const timer = setTimeout(next, 300);
    return () => clearTimeout(timer);
  }, [busy, approval]);
  useEffect(() => {
    if (request) document.querySelector('.knowledge .approval-card')?.scrollIntoView?.({ block: 'start' });
  }, [request?.id]);
  const submit = async (action: Action) => {
    if (busy || request) return;
    setBusy(true);
    report('');
    try {
      const result = await backend.act(action);
      if (result.kind === 'done' && result.session) location.hash = href(`/session/${result.session}`);
      else if (result.kind === 'done') { report(t('memory.updated')); onDone?.(action); }
      else if (result.kind === 'stale') report(t('memory.staleReview'));
      else if (result.reason.code === 'approval_declined') report(t('memory.deny'));
      else if (result.reason.code === 'pack_review_changed') report(t('memory.staleReview'));
      else report(refusalText(t, result.reason));
    } catch { report(t('common.failed')); }
    finally { setBusy(false); refresh(); next(); }
  };
  return <>
    <div className="actions">
      <Button size="s" disabled={busy} onClick={refresh}>{t('memory.reload')}</Button>
      <p role="status">{status || (busy && t('memory.waiting'))}</p>
    </div>
    {request && <ApprovalCard key={request.id} request={request} onAnswered={next}/>}
    <fieldset className="knowledge-controls" disabled={busy || !!request}>
      {children(submit)}
    </fieldset>
  </>;
}
