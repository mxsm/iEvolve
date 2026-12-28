import { useEffect, useId, useRef, useState } from 'react';
import { useBackend } from '../backend/context';
import type { Refused } from '../backend/refusal';
import type { ApprovalRequest } from '../domain/types';
import { refusalText, useT } from '../i18n';
import { inShell, showApproval } from '../platform/shell';
import { Button, Mark } from './ui';
import './approval.css';

type Notice = 'session.working' | 'approval.allowed' | 'approval.denied' | 'approval.stale' | 'approval.failed' | Refused;

export function ApprovalCard({ request, onAnswered }: { request: ApprovalRequest; onAnswered?: () => void }) {
  const t = useT();
  const backend = useBackend();
  const [notice, setNotice] = useState<Notice>();
  const busy = useRef(false);
  const title = useId();

  async function answer(allow: boolean) {
    if (busy.current) return;
    busy.current = true;
    setNotice('session.working');
    try {
      const result = await backend.act({
        type: 'approve', id: request.session, request: request.id, digest: request.digest, allow,
      });
      if (result.kind === 'done') {
        setNotice(allow ? 'approval.allowed' : 'approval.denied');
        onAnswered?.();
      } else {
        busy.current = false;
        setNotice(result.kind === 'stale' ? 'approval.stale' : result);
      }
    } catch {
      busy.current = false;
      setNotice('approval.failed');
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
    <h3>{t('approval.facts')}</h3>
    <dl className="kv">
      {request.facts.map(fact => <div key={fact.label}>
        <dt>{fact.label}</dt>
        <dd>{fact.code ? <code>{fact.value}</code> : fact.value}</dd>
      </div>)}
    </dl>
    <div className="claim"><h3>{t('approval.claim')}</h3><p>{request.claim}</p></div>
    <div className="actions">
      <Button variant="primary" disabled={busy.current} aria-keyshortcuts="Control+Enter"
        onKeyDown={e => { if (e.key === 'Enter' && !e.ctrlKey) e.preventDefault(); }}
        onClick={() => void answer(true)}>{t('approval.allow')} <span className="small">Ctrl + Enter</span></Button>
      <Button disabled={busy.current} aria-keyshortcuts="Escape" onClick={() => void answer(false)}>{t('approval.deny')} <span className="small">Esc</span></Button>
      {!onAnswered && inShell() && <Button onClick={showApproval}>{t('approval.separate')}</Button>}
      <span role="status">{typeof notice === 'string' ? t(notice) : notice && refusalText(t, notice.reason)}</span>
    </div>
  </section>;
}
