import { useMemo, useState, type ReactNode } from 'react';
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
  onAdd?: () => void;
  details?: boolean;
  toggleDetails?: () => void;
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

function References({ session, onOpen, onAdd }: Props) {
  const t = useT();
  const [all, expand] = useState(false);
  const diff = sessionTabs(session).includes('diff');
  const { pulls, sources } = useMemo(() => {
    const pulls = new Set<string>();
    const sources = new Map<string, { name:string; target?:string }>();
    for (const item of session.items) {
      if (item.kind !== 'user' && item.kind !== 'text') continue;
      // Mentions are inert. Text from a model is never a remote status or an instruction to fetch.
      for (const match of item.text.matchAll(/https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+\b/gi)) pulls.add(match[0]);
      if (item.kind === 'user' && item.quote) sources.set(item.quote.label, {name:item.quote.label});
    }
    for (const file of session.files) {
      const path = file.dir + file.name;
      sources.set(path, {name:file.name, target:diff ? 'source:' + path : undefined});
    }
    for (const item of session.carried) sources.set(item.text, {name:item.text});
    return {pulls:[...pulls], sources:[...sources]};
  }, [session.items, session.files, session.carried, diff]);
  return <div className="summary-body">
    {diff ? <button className="summary-row inspector-all" data-inspect="diff" onClick={() => onOpen('diff')}>
      {t('nav.changesLabel')}<Icon name="right" size={14}/>
    </button> : <div className="summary-row">{t('nav.changesLabel')}<small>{t('nav.noChanges')}</small></div>}
    <h2 className="summary-row">{t('nav.pullRequests')}</h2>
    {pulls.length ? pulls.map(url => <details key={url}>
      <summary className="summary-row"><Icon name="branch" size={16}/><bdi className="clip">{url.slice(19).replace('/pull/', ' #')}</bdi><Icon name="right" size={14}/></summary>
      <p className="summary-url">{t('nav.mentioned')} · <bdi>{url}</bdi></p>
    </details>) : <div className="summary-row summary-empty"><Icon name="branch" size={16}/>{t('nav.noPullRequests')}</div>}
    <div className="summary-row summary-sources">
      <h2 className="grow">{t('nav.sources')}</h2>
      {onAdd && <IconButton small icon="plus" label={t('nav.addSource')} onClick={onAdd}/>}
    </div>
    {!sources.length && <p className="summary-row summary-empty">{t('nav.noSources')}</p>}
    {sources.slice(0,all ? undefined : 3).map(([path,source]) => {
      const row = <><Icon name={/\.(png|webp|jpe?g|gif)$/i.test(source.name) ? 'image':'file'} size={17}/>
        <bdi className="clip">{source.name}</bdi></>;
      const target = source.target;
      return target ? <button key={path} className="summary-row" title={path} data-inspect={target}
        onClick={() => onOpen(target)}>{row}</button> :
        <details key={path}><summary className="summary-row" title={path}>{row}</summary><p className="summary-url">{path}</p></details>;
    })}
    {sources.length > 3 && <button className="summary-row summary-more" aria-expanded={all} onClick={() => expand(!all)}>
      <Icon name="trail" size={16}/>{t(all ? 'nav.fewer':'nav.seeAll')}
    </button>}
  </div>;
}

export function Inspector({ session, readOnly, onOpen, onAdd, details, toggleDetails }: Props) {
  const t = useT();
  const tabs = sessionTabs(session);
  const { files, checks, criteria } = session;
  const title = t(details ? 'panel.details' : 'nav.summary');
  return <aside className="session-inspector scroll" aria-label={title}>
    <div className="inspector-head">
      <strong className="grow">{title}</strong>
      <IconButton icon="list" size={16} label={t(details ? 'nav.openSummary' : 'nav.showDetails')}
        aria-pressed={!details} onClick={toggleDetails}/>
      <IconButton icon="panel" label={t('panel.close')} size={17} onClick={() => onOpen('')}/>
    </div>
    {!details ? <References session={session} onOpen={onOpen} onAdd={onAdd}/> : <>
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
    </>}
  </aside>;
}
