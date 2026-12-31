import { useEffect, useRef, useState } from 'react';
import type { SessionView } from '../../backend/contract';
import { useView } from '../../backend/context';
import { Button, Icon } from '../../components/ui';
import type { FileVersion } from '../../domain/generated';
import { useT } from '../../i18n';
import { fileIndex, hasSyntax, syntaxLine } from './Changes';
import { Pager, pageSize } from './Pager';

type Props = {
  session: SessionView;
  scene?: string;
  target: string;
  inspect: (path: string) => void;
  choose: (path: string) => void;
  preview: boolean;
};

export function Source({ session, scene, target, inspect, choose, preview }: Props) {
  const t = useT();
  const file = target.includes(':') ? fileIndex(session, target) : 0;
  const entry = session.files[file];
  return <div className="panel-content source-panel scroll" tabIndex={0}>
    <div className="review-head">
      <h2>{t('panel.projectFiles')}</h2>
      {preview && <Button size="s" onClick={() => inspect('preview')}>
        <Icon name="eye" size={16}/>{t('panel.rawSource')}
      </Button>}
    </div>
    <div className="source-card">
      <div className="source-path">
        <Icon name="file" size={17}/>
        <select aria-label={t('panel.selectFile')} value={file} disabled={!session.files.length}
          onChange={e => {
            const selected = session.files[Number(e.target.value)];
            if (selected) choose('source:' + selected.dir + selected.name);
          }}>
          {!entry && <option disabled value={file}>{t('panel.selectFile')}</option>}
          {session.files.map(({ name, dir, token }, index) =>
            <option key={token ?? dir + name} value={index}>{dir + name}</option>)}
        </select>
      </div>
      {entry ? <Version key={entry.token ?? entry.dir + entry.name}
        session={session} file={file} scene={scene}/> :
        <p role="status" className="mute review-note">{t(session.files.length ? 'panel.updatedFile' : 'panel.emptyDiff')}</p>}
    </div>
    <div className="review-end">
      <span className="mute small"><Icon name="lock" size={15}/>{t('panel.savedSource')} · {t('panel.readOnly')}</span>
      <Button variant="primary" onClick={() => inspect(entry ? 'review:' + entry.dir + entry.name : 'review')}>
        {t('panel.backToChanges')}
      </Button>
    </div>
  </div>;
}

function Version({ session, scene, file }: Pick<Props, 'session' | 'scene'> & { file: number }) {
  const t = useT();
  const { name, token, add, del } = session.files[file]!;
  const [source, setVersion] = useState<FileVersion>(add === 0 && del > 0 ? 'before' : 'after');
  const [offset, move] = useState(0);
  const { snapshot, error } = useView('diff', { id: session.id, scene, file, token, source, offset, limit: pageSize });
  const data = snapshot?.data;
  const code = hasSyntax(name);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { if (ref.current) ref.current.scrollTop = 0; }, [offset, source]);
  return <>
    <div className="version-bar" role="group" aria-label={t('panel.readVersion')}>
      {(['before', 'after'] as const).map(key => <button key={key} aria-pressed={source === key}
        onClick={() => { move(0); setVersion(key); }}>{t(`panel.${key}`)}</button>)}
      {data && <span className="small mute">{t('panel.fileRows', { total: data.total })}</span>}
    </div>
    <div ref={ref} className="source-code scroll mono" tabIndex={0} role="region" aria-label={t('panel.sourceFile')}>
      {data?.rows.length ? data.rows.map(({ text, n }, index) =>
        <div key={index} className="source-line">
          <span className="mute num">{n}</span><code>{code ? syntaxLine(text) : text}</code>
        </div>) : <p role="status" className="mute review-note">
          {error ?? t(data ? 'panel.emptyVersion' : 'panel.loadingSource')}
        </p>}
    </div>
    {data && <Pager offset={offset} total={data.total} move={move}/>}
  </>;
}
