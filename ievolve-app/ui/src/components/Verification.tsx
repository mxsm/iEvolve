import type { PublicationDetails, VerificationDetails } from '../domain/generated';
import { useT } from '../i18n';
import './verification.css';

export function Publication({ status }: { status: PublicationDetails | undefined }) {
  const t = useT();
  if (!status) return null;
  return <div className="verification-proof" role="status">
    {status.revised && <p>{t('panel.proof.revised')}</p>}
    {(['applied', 'pending', 'conflicts'] as const).map(kind => status[kind].length > 0 &&
      <details key={kind}>
        <summary>{t(`panel.proof.${kind}`, { total: status[kind].length })}</summary>
        <ul>{status[kind].map(path => <li key={path}><code>{path}</code></li>)}</ul>
      </details>)}
  </div>;
}

export function Verification({ proof }: { proof: VerificationDetails | undefined }) {
  const t = useT();
  if (!proof) return null;
  return <div className="verification-proof">
    {proof.original && <p>{t('panel.proof.original', { result: t(`panel.proof.${proof.original}`) })}</p>}
    <p>{t('panel.proof.candidate', { result: t(`panel.proof.${proof.candidate}`) })}</p>
    {proof.review.length > 0 && <p className="c-bad">{t('panel.proof.manual')}</p>}
    <details>
      <summary>{t('panel.proof.details')}</summary>
      {(['review', 'changed', 'added', 'helpers'] as const).map(kind => proof[kind].length > 0 &&
        <div key={kind}><strong>{t(`panel.proof.${kind}`)}</strong>
          <ul>{proof[kind].map(path => <li key={path}><code>{path}</code></li>)}</ul>
        </div>)}
      {proof.omitted > 0 && <p>{t('panel.proof.omitted', { total: proof.omitted })}</p>}
      <dl>{(['baseline', 'snapshot', 'inputsSha256'] as const).map(kind =>
        <div key={kind}><dt>{t(`panel.proof.${kind}`)}</dt><dd><code>{proof[kind]}</code></dd></div>)}</dl>
    </details>
  </div>;
}
