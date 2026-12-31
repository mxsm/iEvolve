import { useEffect, useState } from 'react';
import { useBackend } from '../../backend/context';
import { Button, Icon } from '../../components/ui';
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
    try {
      const result = (await backend.load('previewPick', { project })).data;
      if (pick?.revision !== result?.revision) comment('');
      select(result);
    }
    catch { fail(true); }
    finally { read(false); }
  };
  return <div className="panel-content knowledge scroll local-preview" tabIndex={0}>
    <div className="review-head">
      <h2>{t('panel.webTitle')}</h2>
      <span className="mute small"><Icon name="lock" size={14}/>{t('panel.readOnly')}</span>
    </div>
    <Decisions project={project} refresh={reset}>{act => <>
      <section className="preview-access">
        <h3><Icon name={projectFile ? 'file' : 'terminal'}/>{projectFile ? session.project : t('panel.webServer')}</h3>
        <p className="mute">{t(projectFile ? 'panel.projectHint' : 'panel.previewHint')}</p>
        {canForward && <label className="panel-line"><input type="checkbox" checked={projectFile} disabled={reading}
          onChange={e => { enable(e.target.checked); reset(); }}/>{t('panel.projectFile')}</label>}
        <div className="preview-source">
          {!projectFile && <label className="panel-line"><span>{t('panel.port')}</span><input value={number}
            disabled={reading} inputMode="numeric" placeholder="8080" aria-invalid={!!number && !valid}
            onChange={e => { edit(e.target.value); reset(); }}/></label>}
          <Button variant="primary" disabled={reading || (projectFile ? !canForward : !valid)} onClick={() => {
            reset();
            act({ type: 'openPreview', project, port: projectFile ? 0 : Number(number), ...(projectFile && { sourceSession: session.id }) });
          }}><Icon name="eye" size={16}/>{t('panel.openPreview')}</Button>
        </div>
        {!projectFile && number && !valid && <p className="c-bad small" role="alert">{t('panel.portInvalid')}</p>}
      </section>
      <section className="preview-access">
        <h3><Icon name="pick"/>{t('panel.pageElement')}</h3>
        <p className="mute">{t('panel.pickHint')}</p>
        <Button disabled={reading} onClick={load}>{t('panel.readPick')}</Button>
      </section>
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
