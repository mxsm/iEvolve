import { useEffect, useState, useSyncExternalStore } from 'react';
import { usePreferences } from '../app/preferences';
import { useTheme } from '../app/theme';
import { BackendContext } from '../backend/context';
import type { connectPanel, PanelState } from '../backend/windows';
import { ApprovalCard } from '../components/ApprovalCard';
import { Button, Icon, IconButton, Logo, Mark } from '../components/ui';
import { dismiss, inShell, quit, showApproval, showMain } from '../platform/shell';
import './windows.css';

type Panel = ReturnType<typeof connectPanel>;
type Destination = Parameters<Panel['navigate']>[0];

function TrayTasks({ state, open, approve }: {
  state: PanelState;
  open: (route: Destination) => void;
  approve: () => void;
}) {
  const groups = [
    { name: '等你决定', rows: state.tasks.filter(t => t.status === 'ask') },
    { name: '正在做', rows: state.tasks.filter(t => t.status === 'now') },
    { name: '已中断', rows: state.tasks.filter(t => t.status === 'bad' || t.status === 'term') },
  ];
  if (groups.every(group => !group.rows.length)) {
    return <div className="state-page" role="status"><Mark kind="ok" size={28}/>没有等待或正在进行的任务</div>;
  }
  return <div className="tray-list scroll">
    <h1 className="sr">任务进度</h1>
    {groups.map(({ name, rows }) => rows.length > 0 && <section key={name}>
      <h2 className="small">{name} <span className="num">{rows.length}</span></h2>
      {rows.map(task => {
        const pending = task.id === state.request?.session;
        const action = pending ? '审批' : task.route === '/monitor/compare' ? '挑选' : task.status === 'term' ? '接手' : '查看';
        return <button key={task.id} className="tray-task" data-waiting={task.status === 'ask'}
          onClick={() => pending ? approve() : open(task.route ?? `/session/${task.id}`)}>
          {task.status === 'term' ? <span className="c-term"><Icon name="term" size={18}/></span>
            : <Mark kind={task.status === 'done' ? 'ok' : task.status}/>}
          <span className="grow"><b>{task.name}</b><span className="small mute">{task.project}</span></span>
          <span className="tray-action small">{action}<Icon name="right" size={14}/></span>
        </button>;
      })}
    </section>)}
  </div>;
}

export function PanelWindow({ kind, panel }: { kind: 'tray' | 'approval'; panel: Panel }) {
  useTheme();
  usePreferences();
  const state = useSyncExternalStore(panel.subscribe, panel.getSnapshot);
  const [notice, report] = useState('');
  const approval = kind === 'approval';
  const request = state?.request;

  async function hide() {
    if (!inShell()) {
      location.assign('/index.html');
      return;
    }
    try { await dismiss(); }
    catch { report('没能收起窗口，请重试。'); }
  }

  async function open(route?: Destination) {
    if (!inShell()) {
      location.assign('/index.html#' + (route ?? '/'));
      return;
    }
    try {
      if (route) panel.navigate(route);
      await showMain();
    } catch { report('打开主窗口失败，请重试。'); }
  }

  async function approve() {
    if (!inShell()) {
      location.assign('/approval.html');
      return;
    }
    try {
      await showApproval();
    } catch { report('打开审批窗失败，请重试。'); }
  }

  useEffect(() => {
    // A pending approval owns Escape. Closing the window must not answer it.
    if (approval && request) return;
    function onKey(event: KeyboardEvent) {
      if (event.key === 'Escape' && !event.isComposing && !event.defaultPrevented) void hide();
    }
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [approval, request]);

  return <BackendContext value={panel.backend}>
    <div className={'panel-window ' + kind + '-window'}>
      <header data-tauri-drag-region={approval ? '' : undefined}>
        <Logo/>
        <span className="chip small mute">示例数据</span>
        {state?.readOnly && <span className="small c-sun">只读模式</span>}
        <span className="grow" data-tauri-drag-region={approval ? '' : undefined}/>
        <IconButton label={approval ? '关闭审批窗' : '收起托盘'} icon="close" onClick={hide}/>
      </header>
      {!state ? <main className="state-page" role="status">正在同步任务…</main>
        : approval ? <main className="approval-body scroll">
          {request ? <>
            <div className="approval-context small mute">
              <Icon name="folder" size={16}/>
              {state.tasks.find(task => task.id === request.session)?.project}
              <span>/</span>等你决定
            </div>
            <h1 className="h2">{request.task}</h1>
            <ApprovalCard key={request.id} request={request} onAnswered={hide}/>
          </> : <div className="state-page"><Mark kind="ok" size={32}/><h1 className="h2">没有待审批的请求</h1></div>}
        </main> : <main className="tray-body">
          <TrayTasks state={state} open={open} approve={approve}/>
        </main>}
      {notice && <p role="alert" className="window-alert small c-bad">{notice}</p>}
      <footer>
        {approval ? <>
          <Button onClick={() => open(request ? `/session/${request.session}` : undefined)}>
            <Icon name="out" size={16}/>{request ? '查看会话' : '打开主窗口'}
          </Button>
          <span className="grow"/>
          <Button onClick={hide}>{request ? '稍后处理' : '关闭'}</Button>
        </> : <>
          <Button variant="primary" onClick={() => open()}>打开主窗口</Button>
          <Button onClick={() => open('/monitor')}><Icon name="pulse" size={16}/>查看监控</Button>
          <span className="grow"/>
          <button className="tool-btn" onClick={() => {
            if (inShell()) void quit().catch(() => report('退出失败，请重试。'));
            else void hide();
          }}>退出</button>
        </>}
      </footer>
    </div>
  </BackendContext>;
}
