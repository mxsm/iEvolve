import { useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { href } from '../../app/routes';
import { Button, Icon, IconButton, Mark } from '../../components/ui';
import type { NativeProvider, ProviderStatus } from '../../domain/generated';
import { providerName } from '../../domain/native';
import { getLocale, useT } from '../../i18n';
import { ProviderMark, type useConnections } from './Connections';
import './provider-rows.css';

type Connection = ReturnType<typeof useConnections>;

function statusText(row: ProviderStatus) {
  if (row.configured) return 'native.configured';
  if (!row.next) return 'native.unknown';
  if (row.granted) return 'native.needsKey';
  return row.hasKey ? 'native.needsGrant' : 'native.missing';
}

function hint(row: ProviderStatus) {
  if (row.configured) return 'native.configuredHint';
  if (!row.next) return 'native.cannotRead';
  if (row.granted) return 'native.hasGrant';
  if (row.hasKey) return 'native.hasKey';
  return row.provider === 'openai' ? 'native.missingOpenai' : 'native.missingDeepseek';
}

function ProviderDetails({ row, connection, projectName, disabled, close }: {
  row: ProviderStatus; connection: Connection; projectName?: string; disabled: boolean; close: () => void;
}) {
  const t = useT();
  const ref = useRef<HTMLDialogElement>(null);
  const { provider, hasKey, importedAt, operations } = row;
  const { data, run, notice } = connection;
  const title = t('tools.connectionCheck', { provider: providerName[provider] });
  useLayoutEffect(() => {
    const dialog = ref.current!;
    if (dialog.showModal) dialog.showModal();
    else dialog.open = true;
    return () => dialog.close?.();
  }, []);
  const when = importedAt ? new Date(Number(importedAt) * 1000) : null;
  return createPortal(<dialog ref={ref} className="provider-review scroll" aria-label={title}
    onCancel={event => { event.preventDefault(); if (!disabled) close(); }}
    onClick={event => {
      if (disabled || event.currentTarget !== event.target) return;
      const rect = event.currentTarget.getBoundingClientRect();
      if (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom) close();
    }}>
    <header><h2>{title}</h2><IconButton icon="close" label={t('nav.close')} onClick={close} disabled={disabled}/></header>
    <section>
      <h3>{t('tools.projectAccess')}</h3>
      <p className="provider-destination">
        <Icon name="folder" size={17}/><bdi>{projectName || data?.project}</bdi>
        <Icon name="arrow" size={16}/><code>{row.host}</code>
      </p>
      <p className={row.granted ? 'c-ok' : 'mute'}>
        <Mark kind={row.granted ? 'ok' : 'idle'} size={16}/>{t(row.granted ? 'native.granted' : 'native.noGrant')}
      </p>
      <p className="mute small">{t('native.grantsHint')} {t('native.noOther')}</p>
    </section>
    <section>
      <h3>{t('tools.secureStore')}</h3>
      <p className={hasKey ? 'c-ok' : 'mute'}>
        <Icon name="key" size={16}/>{t(hasKey ? 'native.keySaved' : row.reason === 'credential_unavailable' ? 'native.cannotRead' : 'native.noneSaved')}
        {hasKey && when && Number.isFinite(when.getTime()) && <span className="mute small">
          {t('native.imported', {time:when.toLocaleString(getLocale())})}
        </span>}
      </p>
      {operations.includes('test') && <p className="mute small">{t('native.testNote')}</p>}
      <div className="actions">
        {row.next && <Button size="s" variant="primary" disabled={disabled} onClick={() => void run(provider)}>
          {t(row.next === 'import' ? 'native.connectKey' : 'native.connectGrant')}
        </Button>}
        {(['test','replace','revoke','remove'] as const).map(op => operations.includes(op) &&
          <Button key={op} size="s" disabled={disabled} onClick={() => void run(provider,op)}>{t(`native.${op}`)}</Button>)}
      </div>
      {notice}
    </section>
    <footer>
      {data && <a className="section-link" href={href('/manage/access', { project: data.project })}>
        {t('tools.viewPolicy')}<Icon name="right" size={16}/>
      </a>}
      <Button variant="primary" onClick={close} disabled={disabled}>{t('tools.closeDetails')}</Button>
    </footer>
  </dialog>, document.body);
}

export function ProviderRows({ connection, disabled = false, projectName }: {
  connection: Connection; disabled?: boolean; projectName?: string;
}) {
  const t = useT();
  const [details, expand] = useState<NativeProvider>();
  const { data, run, pending } = connection;
  const locked = !!pending || disabled;
  return <>
    {data?.providers.map(row => {
      const { provider, configured } = row;
      const open = details === provider;
      const toggle = () => expand(open ? undefined : provider);
      const label = providerName[provider];
      return <div className="provider-entry" key={provider}>
        <div className="provider-row">
          <button disabled={locked} onClick={() => {
            if (configured || !row.next) toggle();
            else void run(provider);
          }}>
            <ProviderMark provider={provider}/>
            <span className="provider-summary"><strong>{label}</strong>{' '}<small>{t(hint(row))}</small></span>{' '}
            <span className="provider-status" data-configured={configured}>
              <Mark kind={configured ? 'ok' : row.next ? 'idle' : 'bad'} size={15}/>{t(statusText(row))}
            </span>
          </button>
          <button disabled={locked} aria-haspopup="dialog" aria-expanded={open} aria-label={t('native.providerDetails',{provider:label})} onClick={toggle}>
            <Icon name={open ? 'down' : 'right'} size={17}/>
          </button>
        </div>
        {open && <ProviderDetails row={row} connection={connection} disabled={locked} projectName={projectName} close={toggle}/>}
      </div>;
    })}
  </>;
}
