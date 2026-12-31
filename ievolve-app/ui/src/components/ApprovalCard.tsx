import { useEffect, useId, useRef, useState } from 'react';
import { useBackend } from '../backend/context';
import type { Refused } from '../backend/refusal';
import type { ApprovalRequest } from '../domain/types';
import { refusalText, useT } from '../i18n';
import { inShell, showApproval } from '../platform/shell';
import { providerName } from '../domain/native';
import { NativeReviewBody } from './NativeReviewBody';
import { Button, Icon, Mark } from './ui';
import './approval.css';

type Notice = 'session.working' | 'approval.allowed' | 'approval.denied' | 'approval.stale' | 'approval.expired' | 'approval.failed' | Refused;

export function ApprovalCard({ request, onAnswered, inline }: { request: ApprovalRequest; inline?: boolean; onAnswered?: () => void }) {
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
        busy.current = request.live === true && result.kind === 'stale';
        setNotice(result.kind === 'stale' ? request.live ? 'approval.expired' : 'approval.stale' : result);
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
      const allow = event.key === 'Enter' && event.ctrlKey;
      if (!allow && (event.key !== 'Escape' || event.ctrlKey)) return;
      if (document.hidden || !card.current || card.current.closest('[inert]')) return;
      const modal = document.querySelector('dialog[open]');
      if (modal && !modal.contains(card.current)) return;
      if (request.live) {
        const rect = card.current.getBoundingClientRect();
        if (allow && (rect.bottom <= 0 || rect.top >= window.innerHeight || !document.hasFocus())) {
          event.preventDefault();
          return;
        }
        // Two workers may ask at once. Require focus on the intended card.
        if (!modal && document.querySelectorAll('[data-live-approval]').length > 1 &&
            !card.current.contains(document.activeElement)) return;
      }
      event.preventDefault();
      void answer(allow);
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  });

  const turn = request.live ? request.turn : undefined;
  const review = request.live ? request.native : undefined;
  const access = request.live ? request.access : undefined;
  const op = review?.op;
  if (access || (op && op !== 'revoke' && op !== 'test')) {
    const provider = review ? providerName[review.provider] : '';
    const button = access
      ? (access.filesOnly ? 'native.fileReviewEnable' : 'native.enableAccess')
      : op === 'grant' ? 'native.allow' : op === 'remove' ? 'native.remove' : 'native.pick';
    return <section ref={card} data-live-approval aria-labelledby={title} className="approval-card native-approval">
      {access ? <>
        <p className="small mute">{t(access.filesOnly ? 'native.fileReviewLabel' : 'native.accessReviewLabel')}</p>
        <h2 className="h2" id={title}>{t(access.filesOnly ? 'native.fileReviewTitle' : 'native.accessTitle')}</h2>
        <dl>
          <div><dt><Icon name="folder" size={17}/>{t('nav.project')}</dt><dd><bdi>{access.project}</bdi></dd></div>
        </dl>
        <p>{t(access.filesOnly ? 'native.fileReviewBody' : 'native.accessOnly')}</p>
        <p>{t(access.setDefault ? 'native.accessDefaults' : 'native.accessUnchanged')}</p>
        <p>{t(access.filesOnly ? 'native.fileReviewSticky' : 'native.askNote')}</p>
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
          onKeyDown={e => { if (e.key === 'Enter' && (!e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || e.repeat || e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229)) e.preventDefault(); }}
          onClick={() => void answer(true)}>{t(button)}</Button>
      </div>
    </section>;
  }

  const heading = turn ? t(turn.plan ? 'approval.confirmPlan' : 'approval.operation')
    : request.live ? t('approval.review') : request.title;
  const detachedTitle = request.live && onAnswered && !turn?.plan ?
    t(request.facts.some(row => row.label === 'command') ? 'approval.commandTitle' :
      request.facts.some(row => row.label === 'write') ? 'approval.fileTitle' : 'approval.requestTitle', { who: request.who }) : undefined;
  const reject = <Button disabled={busy.current} aria-keyshortcuts="Escape" onClick={() => void answer(false)}>
    {t('approval.deny')} <span className="small">Esc</span>
  </Button>;
  return <section ref={card} data-live-approval={request.live || undefined} aria-labelledby={title} className="approval-card card gold">
    <header className="approval-heading">
      <h2 className="h2 actions" id={title}><Mark kind="ask" size={20}/>{detachedTitle ?? <>{request.who} {heading}</>}</h2>
      {inline && inShell() && <button className="tool-btn" onClick={showApproval}>
        {t('approval.separate')}<Icon name="expand" size={15}/>
      </button>}
    </header>
    {request.live ? <>
      {!turn && <p className="small mute">{request.task}</p>}
      {turn?.plan && <p>{t('approval.planOnly')}</p>}
      <dl className="kv small approval-identifiers">
        {turn && <>
          <div><dt>{t('approval.project')}</dt><dd><code>{turn.project}</code></dd></div>
          <div><dt>{t('approval.model')}</dt><dd><code>{turn.model}</code></dd></div>
        </>}
        <div><dt>{t('approval.session')}</dt><dd><code>{request.session}</code></dd></div>
        <div><dt>{t('approval.requestId')}</dt><dd><code>{request.id}</code></dd></div>
      </dl>
    </> : <p className="mute">{request.short}</p>}
    {request.live && !turn?.plan && request.facts.some(fact => fact.label === 'command' || fact.label === 'unknown') &&
      <p className="small command-warning">{t('approval.localWarning')}</p>}
    <h3>{t('approval.facts')}</h3>
    <dl className="kv">
      {request.facts.map((fact, index) => <div key={index}>
        <dt>{request.live ? label(fact.label) : fact.label}</dt>
        <dd>{fact.code ? <code>{fact.value}</code> : fact.value}</dd>
      </div>)}
    </dl>
    {request.claim && <div className="claim"><h3>{t(turn?.plan ? 'approval.proposal' : 'approval.claim')}</h3><p>{request.claim}</p></div>}
    {request.live && <details className="mute small"><summary>SHA-256</summary><code>{request.digest}</code></details>}
    <div className="actions approval-choices">
      {(inline || onAnswered) && reject}
      <Button variant="primary" disabled={busy.current} aria-keyshortcuts="Control+Enter"
        onKeyDown={e => { if (e.key === 'Enter' && (!e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || e.repeat || e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229)) e.preventDefault(); }}
        onClick={() => void answer(true)}>{t(turn?.plan ? 'approval.confirmPlan' : request.live ? 'approval.approve' : 'approval.allow')} <span className="small">Ctrl + Enter</span></Button>
      {!inline && !onAnswered && reject}
      {!inline && !onAnswered && inShell() && <Button onClick={showApproval}>{t('approval.separate')}</Button>}
      <span role="status">{typeof notice === 'string' ? t(notice) : notice && refusalText(t, notice.reason)}</span>
    </div>
  </section>;
}
