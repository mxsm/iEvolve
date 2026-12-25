import { useView } from '../backend/context';
import { CheckBars } from '../components/ui';
import { Conversation } from '../pages/session/Conversation';
import type { ReactNode } from 'react';
import { createPortal } from 'react-dom';

export function SessionPage({ id, scene, toolbar }: { id: string; scene?: string; toolbar: HTMLElement | null }) {
  const { snapshot, error } = useView('session', { id, scene });
  if (!snapshot) return <main className="state-page" role="status">{error ?? '正在加载…'}</main>;
  const session = snapshot.data;
  const tools: ReactNode = <>
    <span className="mute small clip grow">{session.note}</span>
    <CheckBars {...session.checks}/>
    <span className="small">{session.checks.passed} / {session.checks.total} 通过</span>
  </>;
  return <>
    {toolbar && createPortal(tools, toolbar)}
    <main className="with-aside"><Conversation session={session}/></main>
  </>;
}
