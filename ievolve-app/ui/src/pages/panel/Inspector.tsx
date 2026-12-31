import { useState, type ReactNode } from 'react';
import { href } from '../../app/routes';
import type { SessionView } from '../../backend/contract';
import { Icon, IconButton, Mark } from '../../components/ui';
import { formatNumber, useT } from '../../i18n';
import { FileStat } from './FileStat';
import { sessionTabs } from './Panel';
import './inspector.css';

const previewLimit = 6;

function Section({ label, count, children }: { label: string; count?: string; children: ReactNode }) {
  const [expanded, setExpanded] = useState(true);
  return <section>
    <h2>
      <button aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
        {label}{count && <span>{count}</span>}
        <Icon name={expanded ? 'down' : 'right'} size={14} width={2}/>
      </button>
    </h2>
    {expanded && <div className="inspector-list">{children}</div>}
  </section>;
}

type Props = {
  session: SessionView;
  readOnly?: boolean;
  onOpen: (target: string) => void;
};

function Environment({ session, readOnly }: Pick<Props, 'session' | 'readOnly'>) {
  const t = useT();
  const project = session.previewProject ? { project: session.previewProject } : undefined;
  return <Section label={t('panel.environment')}>
    <a className="inspector-row" href={href('/setup')}>
      <Icon name="desk"/><span className="grow">{t('nav.localAccess')}</span>
      {readOnly === undefined ? <Icon name="right" size={13}/> : readOnly
        ? <span className="inspector-meta">{t('nav.viewOnly')}</span>
        : <span className="inspector-ready"><Icon name="check" size={13} width={2.5}/>{t('nav.enabled')}</span>}
    </a>
    <div className="inspector-row">
      <Icon name="folder"/><span className="clip" title={session.project}>{session.project}</span>
    </div>
    {session.note && <p className="inspector-note">{session.note}</p>}
    <div className="inspector-row">
      <Icon name="shield"/><span className="grow">{t('panel.permission')}</span>
      <span className="inspector-meta">{t(`home.${session.mode}`)}</span>
    </div>
    {(['mem', 'pack'] as const).map(kind => {
      const count = session.carried.filter(item => item.kind === kind).length;
      const memory = kind === 'mem';
      return <a key={kind} className="inspector-row" href={href(memory ? '/manage/memory' : '/manage/packs', project)}>
        <Icon name={memory ? 'stack' : 'pack'}/>
        <span className="grow">{t(memory ? 'memory.title' : 'nav.packs')}</span>
        {count > 0 && <span className="inspector-meta" title={t('panel.carried')}>
          {t(memory ? 'panel.memories' : 'panel.packs', { count })}
        </span>}
        <Icon name="right" size={13}/>
      </a>;
    })}
  </Section>;
}

function Commands({ session, onOpen }: Props) {
  const t = useT();
  const current = session.commands.find(command => command.state === 'now');
  const failed = session.commands.filter(command => command.state === 'bad').length;
  const completed = failed + session.commands.filter(command => command.state === 'ok').length;
  return <Section label={t('panel.history')}>
    {current && <button className="inspector-row" data-inspect="current" onClick={() => onOpen('term')}>
      <Icon name="terminal" size={17}/><span className="grow clip" title={current.cmd}>{current.cmd}</span>
      <span className="inspector-meta">{current.result || t('common.statusNow')}</span>
    </button>}
    <button className="inspector-row" data-inspect="term" onClick={() => onOpen('term')}>
      <Icon name="clock" size={17}/>
      <span className="grow">{session.commands.length ? t('panel.completed', { count: completed }) : t('panel.emptyCommands')}</span>
      {failed > 0 ? <span className="inspector-failed">{t('panel.failed', { count: failed })}</span> : <Icon name="right" size={13}/>}
    </button>
  </Section>;
}

export function Inspector({ session, readOnly, onOpen }: Props) {
  const t = useT();
  const tabs = sessionTabs(session);
  const { files, checks, criteria } = session;
  return <aside className="session-inspector scroll" aria-label={t('panel.details')}>
    <div className="inspector-head">
      <strong>{t('panel.details')}</strong>
      <IconButton icon="close" label={t('panel.close')} size={17} onClick={() => onOpen('')}/>
    </div>
    <Environment session={session} readOnly={readOnly}/>
    {tabs.includes('diff') && <Section label={t('panel.changedFiles')} count={formatNumber(files.length)}>
      {files.slice(0, previewLimit).map(file =>
        <button key={file.token ?? file.dir + file.name} className="inspector-file" data-inspect={'file:' + file.dir + file.name}
          title={file.dir + file.name} onClick={() => onOpen('review:' + file.dir + file.name)}>
          <Icon name={file.name.endsWith('.md') ? 'doc' : 'file'} size={17}/>
          <span className="clip">{file.name}</span>
          <span className="clip">{file.dir.replace(/[\\/]$/, '')}</span>
          <FileStat add={file.add} del={file.del}/>
        </button>)}
      <button className="inspector-all" data-inspect="diff" onClick={() => onOpen('diff')}>
        {t(files.length ? 'panel.viewChanges' : 'panel.emptyDiff')}<Icon name="right" size={13}/>
      </button>
    </Section>}
    {tabs.includes('check') && <Section label={t('panel.check')} count={formatNumber(checks.passed) + ' / ' + formatNumber(checks.total)}>
      {session.verdict && <button className="inspector-row" data-inspect="verdict" onClick={() => onOpen('check')}>
        <Mark kind={session.verdict === 'passed' ? 'ok' : session.verdict === 'failed' ? 'bad' : 'idle'}/>
        {t(`panel.task.${session.verdict}`)}
      </button>}
      {criteria.slice(0, previewLimit).map(({ name, state }, index) =>
        <button key={index} className="inspector-row" data-inspect={'check:' + index} onClick={() => onOpen('check')}>
          <Mark kind={state} size={17}/><span className="grow clip" title={name}>{name}</span>
          <span className="inspector-meta">{state === 'idle' && session.canControl !== undefined
            ? t('panel.noEvidence') : t(`panel.result.${state}`)}</span>
        </button>)}
      {(!criteria.length || criteria.length > previewLimit) && <button className="inspector-checks" data-inspect="checks" onClick={() => onOpen('check')}>
        {t(criteria.length ? 'panel.criteria' : 'panel.emptyCriteria')}<Icon name="right" size={13}/>
      </button>}
    </Section>}
    {tabs.includes('term') && <Commands session={session} onOpen={onOpen}/>}
  </aside>;
}
