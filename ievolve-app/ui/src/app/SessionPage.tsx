import { useView } from '../backend/context';
import { ErrorCard } from '../components/ErrorCard';
import { Panel } from '../pages/panel/Panel';
import { Resolution } from '../pages/session/Resolution';
import { CheckBars, IconButton } from '../components/ui';
import { Conversation } from '../pages/session/Conversation';
import { useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';

export function SessionPage({ id, scene, toolbar }: { id: string; scene?: string; toolbar: HTMLElement | null }) {
  const [target, setTarget] = useState('');
  const [visible, setVisible] = useState<boolean>();
  const open = (tab: string) => { setTarget(tab); setVisible(true); };
  const { snapshot, error } = useView('session', { id, scene });
  if (!snapshot) return <main className="state-page" role="status">{error ?? '正在加载…'}</main>;
  const session = snapshot.data;
  const show = visible ?? (session.panelOpen && !['model', 'timeout', 'isolation'].includes(scene ?? ''));
  const tools: ReactNode = <>
    <span className="mute small clip grow">{session.note}</span>
    <CheckBars {...session.checks}/>
    <span className="small">{session.checks.passed} / {session.checks.total} 通过</span>
    <IconButton icon="panel" label="会话面板" aria-pressed={show} onClick={() => setVisible(!show)}/>
  </>;
  return <>
    {toolbar && createPortal(tools, toolbar)}
    <main className="with-aside">
      <h1 className="sr">{session.name}</h1>
      <Conversation session={session} onOpen={open}
        notice={scene && ['model', 'timeout', 'isolation'].includes(scene) && <ErrorCard id={scene}/>}
        readOnly={scene === 'terminal'}
        extra={item => <Resolution item={item} id={id} onLog={() => open('log')}/>}/>
      {show && <Panel session={session} scene={scene} target={target} onOpen={open} onClose={() => setVisible(false)}/>}
    </main>
  </>;
}
