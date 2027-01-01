import { useEffect, useLayoutEffect, useReducer, useRef, useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Result } from '../../backend/contract';
import { ApprovalCard } from '../../components/ApprovalCard';
import { Button, Icon, SelectValue } from '../../components/ui';
import type { ApprovalRequest, ConnectionOperation, NativeConnections, NativeProvider, Project, ProviderStatus } from '../../domain/generated';
import { refusalText, useT } from '../../i18n';
import './connections.css';

export function ProviderMark({ provider }: { provider: NativeProvider }) {
  return <span className="provider-mark" data-provider={provider}>
    <Icon name={provider === 'openai' ? 'cloud' : 'depth'} size={23}/>
  </span>;
}

export function nextStep(row: ProviderStatus) {
  if (row.configured) return 'native.ready';
  if (!row.next) return 'native.cannotRead';
  if (row.granted) return 'native.connectKey';
  return row.hasKey ? 'native.connectGrant' : 'native.connectBoth';
}

export function ProjectPicker({ projects, project, choose, disabled, open }: {
  projects: Project[]; project?: string; choose: (id: string) => void; disabled: boolean; open: () => void;
}) {
  const t = useT();
  if (!project && !projects.length) return <Button disabled={disabled} variant="primary" onClick={open}>
    <Icon name="folderplus"/>{t('setup.chooseFolder')}
  </Button>;
  return <label className="native-project" title={projects.find(p => p.id === project)?.name}>
    <Icon name="folder" size={17}/>
    <select disabled={disabled} aria-label={t('nav.project')} value={project ?? '-'} onChange={e =>
      e.target.value ? choose(e.target.value) : open()}>
      <SelectValue/>
      {!project && <option value="-" disabled>{t('native.pickProject')}</option>}
      {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
      <option value="">{t('setup.chooseFolder')}…</option>
    </select>
    <Icon name="down" size={14}/>
  </label>;
}

export function actionProblem(t: ReturnType<typeof useT>, result: Exclude<Result, {kind:'done'}>) {
  if (result.kind === 'stale') return t('native.stale');
  if (result.reason.code === 'approval_declined') return t('native.cancelled');
  return refusalText(t, result.reason);
}

type Ready = (current: NativeConnections) => Promise<Result>;

// A setup choice may complete Grant → Import, each with its own host approval.
// A specific maintenance operation never cascades or changes model defaults.
export function useConnections(project?: string) {
  const backend = useBackend();
  const t = useT();
  const [version, refresh] = useReducer(n => n + 1, 0);
  const { snapshot, error, pending:loading } = useView('nativeConnections', project ? { project } : undefined, String(version));
  const data = snapshot?.data?.project === project ? snapshot?.data : undefined;
  const [pending, setPending] = useState<NativeProvider>();
  const [message, report] = useState('');
  const running = useRef(false);
  const epoch = useRef(0);
  useLayoutEffect(() => {
    running.current = false;
    setPending(undefined);
    report('');
    return () => { epoch.current++; };
  }, [project]);

  async function run(provider: NativeProvider, operation?: ConnectionOperation, ready?: Ready) {
    if (!project || !data || running.current) return false;
    const active = epoch.current;
    running.current = true;
    setPending(provider);
    report('');
    try {
      let current = data;
      const steps: ConnectionOperation[] = operation ? [operation] : ['grant', 'import'];
      for (const op of steps) {
        const row = current.providers.find(p => p.provider === provider);
        if (!operation && row?.next !== op) continue;
        if (!row?.operations.includes(op)) { report(t('native.stale')); return false; }
        const result = await backend.act({type:'nativeConnection', project, provider, op, revision:current.revision});
        if (active !== epoch.current) return false;
        if (result.kind !== 'done') { report(actionProblem(t, result)); return false; }
        current = (await backend.load('nativeConnections', {project})).data;
        if (active !== epoch.current || current.project !== project) return false;
      }
      if (!operation && !current.providers.find(p => p.provider === provider)?.configured) {
        report(t('native.stale'));
        return false;
      }
      if (ready) {
        const result = await ready(current);
        if (active !== epoch.current) return false;
        if (result.kind !== 'done') { report(actionProblem(t, result)); return false; }
      }
      report(t(operation === 'test' ? 'native.tested' : 'native.done'));
      return true;
    } catch {
      if (active === epoch.current) report(t('common.failed'));
      return false;
    } finally {
      if (active === epoch.current) {
        running.current = false;
        setPending(undefined);
        refresh();
      }
    }
  }

  const notice = error ? <div role="alert">{t('native.load')} <Button size="s" onClick={refresh}>{t('native.retry')}</Button></div>
    : (pending || message) && <p className="small mute" role="status">{pending ? t('native.waiting') : message}</p>;
  return { data, pending, run, refresh, notice, error, loading };
}

function ReviewDialog({ request, answered }: { request: ApprovalRequest; answered: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const t = useT();
  useLayoutEffect(() => {
    const el = dialog.current!;
    if (el.showModal) el.showModal();
    else el.open = true;
    return () => el.close?.();
  }, []);
  return <dialog ref={dialog} className="connection-review" aria-label={t('approval.review')}
    onCancel={event => event.preventDefault()}>
    <ApprovalCard key={request.id} request={request} onAnswered={answered}/>
  </dialog>;
}

// Only display the host's pending request for this project. Resume a pending
// dialog on remount, and stop polling as soon as the host action has settled.
export function ProjectReview({ project, busy }: { project: string; busy: boolean }) {
  const [tick, next] = useReducer(n => n + 1, 0);
  const review = useView('knowledgeReview', { project }, String(tick));
  const request = review.snapshot?.data;
  useEffect(() => {
    if (!busy && !request) return;
    const timer = setTimeout(next, 250);
    return () => clearTimeout(timer);
  }, [busy, review, request]);
  return request && <ReviewDialog key={request.id} request={request} answered={next}/>;
}
