import { useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { ApprovalCard } from '../../components/ApprovalCard';
import { Button, IconButton } from '../../components/ui';
import type { ApprovalRequest } from '../../domain/generated';
import { useT } from '../../i18n';

export function ReviewDialog({ request, refresh }: { request: ApprovalRequest; refresh: () => void }) {
  const t = useT();
  const [hidden, hide] = useState(false);
  const ref = useRef<HTMLDialogElement>(null);
  const resume = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (hidden) {
      resume.current?.querySelector('button')?.focus();
      return;
    }
    const element = ref.current!;
    if (element.showModal) element.showModal();
    else element.open = true;
    element.scrollTop = 0;
    element.querySelector('button')?.focus();
    return () => element.close?.();
  }, [hidden]);
  if (hidden) return <div className="resume-review" ref={resume}>
    <Button onClick={() => hide(false)}>{t('memory.reviewAgain')}</Button>
  </div>;
  // Hiding the review never answers it. ApprovalCard keeps the host request and digest.
  return createPortal(<dialog className="project-review scroll" aria-label={t('memory.reviewRequest')} ref={ref}
    onCancel={e => e.preventDefault()} onClick={event => {
      if (event.target !== event.currentTarget) return;
      const box = event.currentTarget.getBoundingClientRect();
      if (event.clientX < box.left || event.clientX > box.right || event.clientY < box.top || event.clientY > box.bottom) hide(true);
    }}>
    <IconButton icon="close" label={t('memory.reviewLater')} onClick={() => hide(true)}/>
    <ApprovalCard request={request} onAnswered={refresh}/>
  </dialog>, document.body);
}
