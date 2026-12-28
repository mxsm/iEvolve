import { useId, useLayoutEffect, useRef, useState } from 'react';
import { useBackend, useView } from '../backend/context';
import type { Refused } from '../backend/refusal';
import type { ErrorNotice } from '../domain/errors';
import { refusalText, useT } from '../i18n';
import { Button, Icon, Mark } from './ui';
import './errors.css';

function Notice({ notice, compact }: { notice: ErrorNotice; compact?: boolean }) {
  const t = useT();
  const backend = useBackend();
  const heading = useId();
  const card = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    if (card.current?.closest('[role=log]')) card.current.scrollIntoView?.({ block: 'nearest' });
  }, [notice.id, notice.result]);
  const [pending, setPending] = useState(false);
  const [error, report] = useState<'failed' | 'stale' | Refused>();
  const { id, title, tone, what, now, actions, result } = notice;
  async function respond(index: number) {
    setPending(true);
    report(undefined);
    try {
      const response = await backend.act({ type: 'error', id, index });
      if (response.kind !== 'done') report(response.kind === 'stale' ? 'stale' : response);
    } catch {
      report('failed');
    } finally {
      setPending(false);
    }
  }
  return <article ref={card} className={'error-card' + (compact ? ' compact' : '')} aria-labelledby={heading} data-error={id}>
    <div className="error-info">
      <h2 id={heading}>{tone === 'warn' || tone === 'term'
        ? <span className={tone === 'warn' ? 'c-sun' : 'mute'}><Icon name={tone}/></span>
        : <Mark kind={tone} size={18}/>}{title}</h2>
      <dl>
        <dt>{t('errors.what')}</dt><dd>{what}</dd>
        <dt>{t('errors.now')}</dt><dd>{now}</dd>
      </dl>
    </div>
    <div className="actions" aria-label={t('errors.actions')} role="group">
      {actions.map(({ label }, index) => <Button key={index} size={compact ? 's' : undefined}
        variant={index ? 'plain' : 'primary'} disabled={pending} onClick={() => respond(index)}>{label}</Button>)}
    </div>
    <p role="status">{pending ? t('errors.pending') : error
      ? typeof error === 'string' ? t(`errors.${error}`) : refusalText(t, error.reason)
      : result && t('errors.example', { result })}</p>
  </article>;
}

export function ErrorCard({ id, compact }: { id: string; compact?: boolean }) {
  const t = useT();
  const { snapshot, error } = useView('errors', {});
  const notice = snapshot?.data.find(item => item.id === id);
  if (error) return <p role="alert">{error}</p>;
  if (!notice) return null;
  const card = <Notice key={id} notice={notice} compact={compact}/>;
  return compact ? <section aria-label={t('errors.alerts')}>{card}</section> : card;
}

export function ErrorGallery() {
  const t = useT();
  const { snapshot, error } = useView('errors', {});
  if (!snapshot) return <p>{error || t('common.loading')}</p>;
  return <section className="error-gallery">
    <h1 className="h1">{t('errors.title')}</h1>
    <p className="mute">{t('errors.hint')}</p>
    <div className="error-grid">{snapshot.data.map(notice =>
      <section key={notice.id}>
        <p className="mute small"><span className="error-location" data-place={notice.id} aria-hidden="true"/>{notice.place}</p>
        <Notice notice={notice}/>
      </section>)}</div>
  </section>;
}
