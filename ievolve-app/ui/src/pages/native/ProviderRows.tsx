import { useState } from 'react';
import { Button, Icon, Mark } from '../../components/ui';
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

function ProviderDetails({ row, run, disabled }: {
  row: ProviderStatus; run: Connection['run']; disabled: boolean;
}) {
  const t = useT();
  const { provider, hasKey, importedAt, operations } = row;
  const when = importedAt ? new Date(Number(importedAt) * 1000) : null;
  return <div className="provider-details">
    <p><Icon name="globe" size={16}/>{row.host}</p>
    <p><Icon name="folder" size={16}/>{t(row.granted ? 'native.granted' : 'native.noGrant')}</p>
    <p><Icon name="key" size={16}/>{t(hasKey ? 'native.keySaved' : row.reason === 'credential_unavailable' ? 'native.cannotRead' : 'native.noneSaved')}
      {when && Number.isFinite(when.getTime()) && <span className="mute small">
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
  </div>;
}

export function ProviderRows({ connection, disabled = false }: { connection: Connection; disabled?: boolean }) {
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
          <button disabled={locked} aria-label={[label,t(hint(row)),t(statusText(row))].join(' ')} onClick={() => {
            if (configured || !row.next) toggle();
            else void run(provider);
          }}>
            <ProviderMark provider={provider}/>
            <span className="provider-summary"><strong>{label}</strong><small>{t(hint(row))}</small></span>
            <span className="provider-status" data-configured={configured}>
              <Mark kind={configured ? 'ok' : row.next ? 'idle' : 'bad'} size={15}/>{t(statusText(row))}
            </span>
          </button>
          <button disabled={locked} aria-expanded={open} aria-label={t('native.providerDetails',{provider:label})} onClick={toggle}>
            <Icon name={open ? 'down' : 'right'} size={17}/>
          </button>
        </div>
        {open && <ProviderDetails row={row} run={run} disabled={locked}/>}
      </div>;
    })}
  </>;
}
