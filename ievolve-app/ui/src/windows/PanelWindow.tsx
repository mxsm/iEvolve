import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { usePreferences } from '../app/preferences';
import { useTheme } from '../app/theme';
import { BackendContext } from '../backend/context';
import type { connectPanel, PanelState } from '../backend/windows';
import { ApprovalCard } from '../components/ApprovalCard';
import { Button, Icon, IconButton, Logo, Mark } from '../components/ui';
import { formatNumber, useT } from '../i18n';
import { dismiss, inShell, quit, showApproval, showMain } from '../platform/shell';
import './windows.css';

type Panel = ReturnType<typeof connectPanel> & { refresh?: () => void; reviewLatest?: () => void };
type Destination = Parameters<Panel['navigate']>[0];
type Notice = 'windows.hideFailed' | 'windows.openFailed' | 'windows.approvalFailed' | 'windows.quitFailed';

function purpose(request: NonNullable<PanelState['request']>) {
  if (request.access) return 'windows.reviewAccess';
  if (request.native) return 'windows.reviewConnection';
  if (request.turn?.plan) return 'windows.reviewPlan';
  if (request.facts.some(item => item.label === 'command')) return 'windows.reviewCommand';
  if (request.facts.some(item => item.label === 'write')) return 'windows.reviewFile';
  return 'windows.pendingHint';
}

function TrayTasks({ state, open, approve, live }: {
  live?: boolean;
  state: PanelState;
  open: (route: Destination) => void;
  approve: () => void;
}) {
  const t = useT();
  const groups = [
    { name: 'common.statusAsk', rows: state.tasks.filter(task => task.status === 'ask') },
    { name: 'common.statusNow', rows: state.tasks.filter(task => task.status === 'now') },
    { name: 'nav.bad', rows: state.tasks.filter(task => task.status === 'bad' || task.status === 'term') },
  ] as const;
  if (groups.every(group => !group.rows.length)) {
    return <div className="window-empty"><Mark kind="ok" size={28}/><h1>{t('windows.noTasks')}</h1></div>;
  }
  return <div className="tray-list scroll">
    <h1 className="sr">{t('windows.progress')}</h1>
    {groups.map(({ name, rows }) => rows.length > 0 && <section key={name}>
      <h2 className="small">{t(name)} <span className="num">{formatNumber(rows.length)}</span></h2>
      {rows.map(task => {
        const pending = task.id === state.request?.session ? state.request : undefined;
        const action = pending ? 'windows.review' : task.route === '/monitor/compare' && !live ? 'windows.choose' : task.status === 'term' ? 'windows.takeOver' : 'windows.view';
        return <button key={task.id} className="tray-task" data-waiting={task.status === 'ask'}
          data-review={!!pending}
          onClick={() => pending ? approve() : open(task.route ?? `/session/${task.id}`)}>
          {task.status === 'term' ? <span className="c-term"><Icon name="term" size={18}/></span>
            : <Mark kind={task.status === 'done' ? 'ok' : task.status}/>}
          <span className="grow">
            <b><bdi>{task.name}</bdi></b><bdi className="small mute">{task.project}</bdi>
          </span>
          {pending && <span className="tray-purpose">{t(purpose(pending))}</span>}
          <span className="tray-action small">{t(action)}<Icon name="right" size={14}/></span>
        </button>;
      })}
    </section>)}
  </div>;
}

export function PanelWindow({ kind, panel, live }: { kind: 'tray' | 'approval'; panel: Panel; live?: boolean }) {
  const t = useT();
  useTheme();
  usePreferences();
  const state = useSyncExternalStore(panel.subscribe, panel.getSnapshot);
  const [notice, report] = useState<Notice>();
  const approval = kind === 'approval';
  const request = state?.request;
  const expired = state?.expired;
  const expiredTitle = useRef<HTMLHeadingElement>(null);
  useEffect(() => { if (expired) expiredTitle.current?.focus(); }, [expired]);
  useEffect(() => {
    document.title = 'iEvolve · ' + t(approval ? 'windows.approval' : 'windows.progress');
  }, [approval, t]);

  async function hide() {
    if (!inShell()) {
      location.assign('/index.html');
      return;
    }
    try { await dismiss(); }
    catch { report('windows.hideFailed'); }
  }

  async function open(route?: Destination) {
    if (!inShell()) {
      location.assign('/index.html#' + (route ?? '/'));
      return;
    }
    try {
      if (!live && route) panel.navigate(route);
      await showMain(live && !approval ? route : undefined);
    } catch { report('windows.openFailed'); }
  }

  async function approve() {
    if (!inShell()) {
      location.assign('/approval.html');
      return;
    }
    try {
      await showApproval();
    } catch { report('windows.approvalFailed'); }
  }

  useEffect(() => {
    // A pending approval owns Escape. Closing the window must not answer it.
    if (approval && request) return;
    function onKey(event: KeyboardEvent) {
      if (event.key === 'Escape' && !event.isComposing && !event.repeat && !event.defaultPrevented) void hide();
    }
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [approval, request]);

  return <BackendContext value={panel.backend}>
    <div className={'panel-window ' + kind + '-window'}>
      <header data-tauri-drag-region={approval ? '' : undefined}>
        <Logo/>
        {!live && <span className="chip small mute">{t('nav.sample')}</span>}
        {state?.readOnly && <span className="small c-sun">{t('nav.readOnly')}</span>}
        <span className="grow" data-tauri-drag-region={approval ? '' : undefined}/>
        <IconButton label={t(approval ? 'windows.closeApproval' : 'windows.hideTray')} icon="close" onClick={hide}/>
      </header>
      {!state ? <main className="state-page" role="status">{t('windows.syncing')}</main>
        : state.unavailable ? <main className="window-empty">
          <Icon name="cloud" size={32}/>
          <h1>{t('windows.disconnected')}</h1>
          <p role="alert">{t('windows.syncHint')}</p>
          <Button onClick={panel.refresh}><Icon name="again" size={16}/>{t('native.retry')}</Button>
        </main>
        : approval ? <main className="approval-body scroll">
          {request ? <>
            {live ? <h1 className="approval-badge"><Mark kind="ask" size={15}/>{t('windows.pending')}</h1> :
              <div className="approval-context small mute">
                <Icon name="folder" size={16}/>
                <bdi>{state.tasks.find(task => task.id === request.session)?.project}</bdi>
                <span aria-hidden="true">/</span><h1><bdi>{request.task}</bdi></h1>
              </div>}
            <ApprovalCard key={JSON.stringify([request.session,request.id,request.digest])} request={request} onAnswered={hide}/>
          </> : expired ? <section className="expired-review" role="alert">
            <span className="approval-badge"><Icon name="clock" size={15}/>{t('windows.expiredLabel')}</span>
            <h1 tabIndex={-1} ref={expiredTitle}>{t('windows.expired')}</h1>
            <dl className="kv small">
              <dt>{t('approval.session')}</dt><dd><code>{expired.session}</code></dd>
              <dt>{t('approval.requestId')}</dt><dd><code>{expired.id}</code></dd>
            </dl>
            <p>{t('windows.staleHint')}</p>
          </section> : <div className="window-empty">
            <Mark kind="ok" size={32}/><h1>{t('windows.noRequests')}</h1>
          </div>}
        </main> : <main className="tray-body">
          <TrayTasks state={state} open={open} approve={approve} live={live}/>
        </main>}
      {notice && <p role="alert" className="window-alert small c-bad">{t(notice)}</p>}
      <footer>
        {approval ? <>
          <Button onClick={() => open(request && !live ? `/session/${request.session}` : undefined)}>
            <Icon name="out" size={16}/>{t(request && !live ? 'windows.session' : 'windows.open')}
          </Button>
          <span className="grow"/>
          {expired?.latest && <Button variant="primary" onClick={panel.reviewLatest}>{t('windows.latest')}</Button>}
          <Button onClick={hide}>{t(request ? 'windows.later' : 'nav.close')}</Button>
        </> : <>
          <Button variant="primary" onClick={() => open()}>{t('windows.open')}</Button>
          <Button onClick={() => open('/monitor')}><Icon name="pulse" size={16}/>{t('windows.monitor')}</Button>
          <span className="grow"/>
          <button className="tool-btn" onClick={() => {
            if (inShell()) void quit().catch(() => report('windows.quitFailed'));
            else void hide();
          }}>{t('windows.quit')}</button>
        </>}
      </footer>
    </div>
  </BackendContext>;
}
