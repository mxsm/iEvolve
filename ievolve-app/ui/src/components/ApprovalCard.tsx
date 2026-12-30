import { useEffect, useId, useRef, useState } from 'react';
import { useBackend } from '../backend/context';
import type { Refused } from '../backend/refusal';
import type { ApprovalRequest } from '../domain/types';
import { refusalText, useT } from '../i18n';
import { inShell, showApproval } from '../platform/shell';
import { providerName } from '../domain/native';
import { NativeReviewBody } from './NativeReviewBody';
import { Button, Mark } from './ui';
import './approval.css';

type Notice = 'session.working' | 'approval.allowed' | 'approval.denied' | 'approval.stale' | 'approval.failed' | Refused;

export function ApprovalCard({ request, onAnswered }: { request: ApprovalRequest; onAnswered?: () => void }) {
  const t = useT();
  const backend = useBackend();
  const [notice, setNotice] = useState<Notice>();
  const busy = useRef(false);
  const title = useId();
  const card = useRef<HTMLElement>(null);
  function label(name: string) {
    switch (name) {
      case 'review': return t('approval.review');
      case 'request': case 'write': case 'read': case 'before': case 'after':
      case 'connection': case 'command': case 'unknown': return t(`approval.labels.${name}`);
      default: return name;
    }
  }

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
      if (event.altKey || event.metaKey || event.shiftKey) return;
      if (document.hidden) {
        if (event.key === 'Enter') event.preventDefault();
        return;
      }
      if (request.live && event.key === 'Enter') {
        const rect = card.current?.getBoundingClientRect();
        if (!rect || rect.bottom <= 0 || rect.top >= window.innerHeight || !document.hasFocus()) {
          event.preventDefault();
          return;
        }
      }
      if (event.key === 'Escape' || (event.key === 'Enter' && event.ctrlKey)) {
        event.preventDefault();
        void answer(event.key === 'Enter');
      }
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  });

  const review = request.live ? request.native : undefined;
  const sandbox = request.live ? request.sandbox : undefined;
  const op = review?.op;
  if (sandbox || (op && op !== 'revoke' && op !== 'test')) {
    const provider = review ? providerName[review.provider] : '';
    const button = sandbox ? 'native.enableSandbox' : op === 'grant' ? 'native.allow' : op === 'remove' ? 'native.remove' : 'native.pick';
    return <section ref={card} aria-labelledby={title} className="approval-card native-approval">
      {sandbox ? <>
        <p className="small mute">{t('native.sandboxReviewLabel')}</p>
        <h2 className="h2" id={title}>{t('native.sandboxTitle')}</h2>
        <code>{sandbox.project}</code>
        <p>{t('native.sandboxOnly')}</p>
        <p>{t(sandbox.setDefault ? 'native.sandboxDefaults' : 'native.sandboxUnchanged')}</p>
        <p>{t('native.askNote')}</p>
      </> : review && op && op !== 'revoke' && op !== 'test' && <>
        <p className="small mute">{t(op === 'grant' ? 'native.reviewScope' : 'native.keyScope', {provider})}</p>
        <h2 className="h2" id={title}>{t(`native.${op}Title`, {provider})}</h2>
        <NativeReviewBody review={review}/>
      </>}
      <details>
        <summary>{t('native.details')}</summary>
        {request.facts.map((fact, index) => <p key={index}>{fact.value}</p>)}
        <code>{request.session} · {request.id}</code>
        <p>SHA-256 · <code>{request.digest}</code></p>
      </details>
      <span role="status">{typeof notice === 'string' ? t(notice) : notice && refusalText(t, notice.reason)}</span>
      <div className="actions">
        <Button disabled={busy.current} aria-keyshortcuts="Escape" onClick={() => void answer(false)}>{t('native.cancel')}</Button>
        <Button variant="primary" disabled={busy.current} aria-keyshortcuts="Control+Enter"
          onKeyDown={e => { if (e.key === 'Enter' && (!e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || e.repeat || e.nativeEvent.isComposing)) e.preventDefault(); }}
          onClick={() => void answer(true)}>{t(button)}</Button>
      </div>
    </section>;
  }

  return <section ref={card} aria-labelledby={title} className="approval-card card gold">
    <h2 className="h2 actions" id={title}><Mark kind="ask" size={20}/>{request.who} {request.live ? t('approval.review') : request.title}</h2>
    {request.live ? <p className="small mute">{request.task} · <code>{request.id}</code></p> : <p className="mute">{request.short}</p>}
    <h3>{t('approval.facts')}</h3>
    <dl className="kv">
      {request.facts.map((fact, index) => <div key={index}>
        <dt>{request.live ? label(fact.label) : fact.label}</dt>
        <dd>{fact.code ? <code>{fact.value}</code> : fact.value}</dd>
      </div>)}
    </dl>
    {request.claim && <div className="claim"><h3>{t('approval.claim')}</h3><p>{request.claim}</p></div>}
    {request.live && <p className="mute small">SHA-256 · <code>{request.digest}</code></p>}
    <div className="actions">
      <Button variant="primary" disabled={busy.current} aria-keyshortcuts="Control+Enter"
        onKeyDown={e => { if (e.key === 'Enter' && (!e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || e.repeat || e.nativeEvent.isComposing)) e.preventDefault(); }}
        onClick={() => void answer(true)}>{t(request.live ? 'approval.approve' : 'approval.allow')} <span className="small">Ctrl + Enter</span></Button>
      <Button disabled={busy.current} aria-keyshortcuts="Escape" onClick={() => void answer(false)}>{t('approval.deny')} <span className="small">Esc</span></Button>
      {!onAnswered && inShell() && <Button onClick={showApproval}>{t('approval.separate')}</Button>}
      <span role="status">{typeof notice === 'string' ? t(notice) : notice && refusalText(t, notice.reason)}</span>
    </div>
  </section>;
}
