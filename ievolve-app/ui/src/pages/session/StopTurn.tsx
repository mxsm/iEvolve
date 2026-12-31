import { useId, useLayoutEffect, useRef } from 'react';
import { createPortal } from 'react-dom';
import { Button, IconButton } from '../../components/ui';
import { useT } from '../../i18n';

export function StopTurn({ task, cancel, confirm }: { task: string; cancel: () => void; confirm: () => void }) {
  const t = useT();
  const id = useId();
  const ref = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const dialog = ref.current!;
    const opener = document.activeElement;
    if (dialog.showModal) dialog.showModal();
    else dialog.open = true;
    dialog.querySelector<HTMLButtonElement>('footer button')?.focus();
    return () => {
      dialog.close?.();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus({ preventScroll: true });
    };
  }, []);
  return createPortal(<dialog ref={ref} className="stop-turn" aria-labelledby={id} aria-describedby={id + '-body'}
    onCancel={event => { event.preventDefault(); cancel(); }}
    onClick={event => {
      if (event.target !== event.currentTarget) return;
      const r = event.currentTarget.getBoundingClientRect();
      if (event.clientX < r.left || event.clientX > r.right || event.clientY < r.top || event.clientY > r.bottom) cancel();
    }}
    onKeyDown={event => {
      event.stopPropagation();
      if (event.key === 'Enter' && (event.ctrlKey || event.metaKey || event.repeat)) event.preventDefault();
      if (event.key !== 'Escape' || event.nativeEvent.isComposing || event.keyCode === 229) return;
      event.preventDefault();
      if (!event.repeat) cancel();
    }}>
    <header>
      <h2 id={id}>{t('session.stopTitle')}</h2>
      <IconButton icon="close" label={t('nav.close')} onClick={cancel}/>
    </header>
    <div id={id + '-body'}>
      <bdi className="clip" title={task}>{task}</bdi>
      <p>{t('session.stopBody')}</p>
    </div>
    <footer>
      <Button onClick={cancel}>{t('session.keepRunning')}</Button>
      <Button className="stop-confirm" onClick={confirm}>{t('session.confirmStop')}</Button>
    </footer>
  </dialog>, document.body);
}
