import { useEffect, useState } from 'react';
import { useBackend } from '../../backend/context';
import { Button } from '../../components/ui';
import type { PreviewElement, SessionView } from '../../domain/generated';
import { useT } from '../../i18n';
import { Decisions } from '../manage/Management';

export function LocalPreview({ project, session }: { project: string; session: SessionView }) {
  const t = useT();
  const backend = useBackend();
  const [number, edit] = useState('');
  const [projectFile, enable] = useState(false);
  const [pick, select] = useState<PreviewElement | null>();
  const [text, comment] = useState('');
  const [reading, read] = useState(false);
  const [failed, fail] = useState(false);
  const canForward = session.canControl && !session.running && session.mode === 'each' && session.who === 'native';
  const valid = /^[1-9]\d{0,4}$/.test(number) && Number(number) <= 65535;
  useEffect(() => { if (!canForward) enable(false); }, [canForward]);
  const reset = () => { select(undefined); fail(false); };
  const load = async () => {
    read(true);
    reset();
    try { select((await backend.load('previewPick', { project })).data); }
    catch { fail(true); }
    finally { read(false); }
  };
  return <div className="panel-content knowledge scroll local-preview" tabIndex={0}>
    <p className="mute small">{t('panel.previewHint')}</p>
    <Decisions project={project} refresh={reset}>{act => <>
      <label className="panel-line"><span>{t('panel.port')}</span><input value={number}
        inputMode="numeric" placeholder="8080" onChange={e => { edit(e.target.value); reset(); }}/></label>
      {canForward && <label className="panel-line"><input type="checkbox" checked={projectFile}
        onChange={e => { enable(e.target.checked); reset(); }}/>{t('panel.projectFile')}</label>}
      <Button variant="primary" disabled={!valid || reading || (projectFile && !canForward)} onClick={() => {
        reset();
        act({ type: 'openPreview', project, port: Number(number), ...(projectFile && { sourceSession: session.id }) });
      }}>{t('panel.openPreview')}</Button>
      <p className="mute small">{t('panel.pickHint')}</p>
      <Button disabled={reading} onClick={load}>{t('panel.readPick')}</Button>
      {failed && <p role="alert">{t('panel.previewChanged')}</p>}
      {pick === null && <p role="status">{t('panel.noSelection')}</p>}
      {pick && <section className="card knowledge-record">
        <h3>{t('panel.external')} · <code>{pick.tag}</code></h3>
        <p className="knowledge-value">{pick.text}</p>
        {session.canControl && <>
          <label>{t('panel.commentElement')}<textarea rows={3} value={text} onChange={e => comment(e.target.value)}/></label>
          <Button disabled={!text.trim()} onClick={() => act({ type: 'citePreview', id: session.id, revision: pick.revision, text })}>
            {t('panel.quote')}
          </Button>
        </>}
      </section>}
    </>}</Decisions>
  </div>;
}
