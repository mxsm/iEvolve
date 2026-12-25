import { useEffect, useId, useRef, useState } from 'react';
import { useBackend } from '../backend/context';
import type { ApprovalRequest } from '../domain/types';
import { inShell, showApproval } from '../platform/shell';
import { Button, Mark } from './ui';
import './approval.css';

export function ApprovalCard({ request, onAnswered }: { request: ApprovalRequest; onAnswered?: () => void }) {
  const backend = useBackend();
  const [notice, setNotice] = useState('');
  const busy = useRef(false);
  const title = useId();

  async function answer(allow: boolean) {
    if (busy.current) return;
    busy.current = true;
    setNotice('正在处理…');
    try {
      const result = await backend.act({
        type: 'approve', id: request.session, request: request.id, digest: request.digest, allow,
      });
      if (result.kind === 'done') {
        setNotice(allow ? '已允许一次' : '已拒绝');
        onAnswered?.();
      } else {
        busy.current = false;
        setNotice(result.kind === 'stale' ? '请求已更新，请重新查看' : result.reason);
      }
    } catch {
      busy.current = false;
      setNotice('处理失败，请重试');
    }
  }

  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if (event.isComposing || event.keyCode === 229 || event.repeat || event.defaultPrevented) return;
      if (event.key === 'Escape' || (event.key === 'Enter' && event.ctrlKey)) {
        event.preventDefault();
        void answer(event.key === 'Enter');
      }
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  });

  return <section aria-labelledby={title} className="approval-card card gold">
    <h2 className="h2 actions" id={title}><Mark kind="ask" size={20}/>{request.who} {request.title}</h2>
    <p className="mute">{request.short}</p>
    <h3>程序核对的事实</h3>
    <dl className="kv">
      {request.facts.map(fact => <div key={fact.label}>
        <dt>{fact.label}</dt>
        <dd>{fact.code ? <code>{fact.value}</code> : fact.value}</dd>
      </div>)}
    </dl>
    <div className="claim"><h3>模型的解释</h3><p>{request.claim}</p></div>
    <div className="actions">
      <Button variant="primary" disabled={busy.current} aria-keyshortcuts="Control+Enter"
        onKeyDown={e => { if (e.key === 'Enter' && !e.ctrlKey) e.preventDefault(); }}
        onClick={() => void answer(true)}>允许一次 <span className="small">Ctrl + Enter</span></Button>
      <Button disabled={busy.current} aria-keyshortcuts="Escape" onClick={() => void answer(false)}>拒绝 <span className="small">Esc</span></Button>
      {!onAnswered && inShell() && <Button onClick={showApproval}>单独审批</Button>}
      <span role="status">{notice}</span>
    </div>
  </section>;
}
