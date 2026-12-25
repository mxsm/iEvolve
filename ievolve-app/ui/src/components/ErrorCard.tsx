import { useId, useLayoutEffect, useRef, useState } from 'react';
import { useBackend, useView } from '../backend/context';
import type { ErrorNotice } from '../domain/errors';
import { Button, Icon, Mark } from './ui';
import './errors.css';

function Notice({ notice, compact }: { notice: ErrorNotice; compact?: boolean }) {
  const backend = useBackend();
  const heading = useId();
  const card = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    if (card.current?.closest('[role=log]')) card.current.scrollIntoView?.({ block: 'nearest' });
  }, [notice.id, notice.result]);
  const [pending, setPending] = useState(false);
  const [error, report] = useState('');
  const { id, title, tone, what, now, actions, result } = notice;
  async function respond(index: number) {
    setPending(true);
    report('');
    try {
      const response = await backend.act({ type: 'error', id, index });
      if (response.kind !== 'done') report(response.kind === 'stale' ? '状态已变化，请重新选择。' : response.reason);
    } catch {
      report('操作失败，请重试。');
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
        <dt>怎么了</dt><dd>{what}</dd>
        <dt>现在怎样</dt><dd>{now}</dd>
      </dl>
    </div>
    <div className="actions" aria-label="你能怎么办" role="group">
      {actions.map(({ label }, index) => <Button key={label} size={compact ? 's' : undefined}
        variant={index ? 'plain' : 'primary'} disabled={pending} onClick={() => respond(index)}>{label}</Button>)}
    </div>
    <p role="status">{pending ? '正在处理…' : error || (result && '示例结果：' + result)}</p>
  </article>;
}

export function ErrorCard({ id, compact }: { id: string; compact?: boolean }) {
  const { snapshot, error } = useView('errors', {});
  const notice = snapshot?.data.find(item => item.id === id);
  if (error) return <p role="alert">{error}</p>;
  if (!notice) return null;
  const card = <Notice key={id} notice={notice} compact={compact}/>;
  return compact ? <section aria-label="会话和存储提醒">{card}</section> : card;
}

export function ErrorGallery() {
  const { snapshot, error } = useView('errors', {});
  if (!snapshot) return <p>{error || '正在加载…'}</p>;
  return <section className="error-gallery">
    <h1 className="h1">怎么了，现在怎样，你能怎么办</h1>
    <p className="mute">每张出错卡都按这个顺序说完，左上角标出它出现在哪</p>
    <div className="error-grid">{snapshot.data.map(notice =>
      <section key={notice.id}>
        <p className="mute small"><span className="error-location" data-place={notice.id} aria-hidden="true"/>{notice.place}</p>
        <Notice notice={notice}/>
      </section>)}</div>
  </section>;
}
