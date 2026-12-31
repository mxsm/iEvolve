import { href } from '../../app/routes';
import { useDefaults } from '../../app/shared';
import { useView } from '../../backend/context';
import { Button, Icon, Mark } from '../../components/ui';
import type { Equipment as Data, ExecutorChoice, Project, ToolChange } from '../../domain/generated';
import { displayName } from '../../domain/native';
import { formatNumber, refusalText, useT } from '../../i18n';
import { PreferencesSection } from '../settings/Preferences';
import { Management, type Act } from './Management';
import { McpServices } from './McpServices';
import './tool-settings.css';

type Submit = (change: ToolChange) => void;

function Program({ row, data, submit, project }: {
  row: ExecutorChoice; data: Data; submit: Submit; project: string;
}) {
  const t = useT();
  const current = useDefaults()?.executor;
  const { id, reason } = row;
  if (id === 'all') return null;
  const names = { native: t('home.native'), codex: 'Codex', dsh: 'DSH', pi: 'Pi' };
  const native = id === 'native';
  const trial = data.trial;
  const local = native ? data.local : id !== 'codex';
  const model = native ? data.model : local ? 'qwen3:1.7b' : 'gpt-5.4-mini';
  const control = t(native ? 'tools.live.controlNative' : id === 'pi' ? 'tools.live.controlPi'
    : id === 'codex' ? 'tools.live.controlCodex' : 'tools.live.controlDsh');
  const budgets = native ? trial && [
    t('tools.duration', { value: formatNumber(trial.seconds) }),
    formatNumber(trial.turns), formatNumber(trial.tokens),
    local ? t('tools.live.zero') : 'USD ' + trial.maxMicros / 1_000_000,
  ] : [
    t('tools.live.time'), id === 'dsh' ? t('tools.live.observed') : t('tools.live.calls', { count: id === 'pi' ? 8 : 4 }),
    t('tools.live.observed'), local ? t('tools.live.zero') : t('tools.live.unknown'),
  ];
  const destination = local ? t('tools.live.local') : native ? trial?.host : t('tools.live.cloud');
  return <details className="pref-expand" data-executor={id}>
    <summary className="pref-row">
      <Icon name={native ? 'agent' : id === 'codex' ? 'terminal' : id === 'dsh' ? 'cpu' : 'stack'}/>
      <span>{names[id]}{current === id && <span className="tool-default">{t('tools.default')}</span>}
        <small>{displayName(model)} · {reason ? refusalText(t, {code: reason, details: {}}) : control}</small>
      </span>
      <span className="pref-end"><span className="tool-state" data-state={reason ? 'idle' : 'ready'}>
        <Mark kind={reason ? 'idle' : 'ok'} size={15}/>{t(reason ? 'tools.unavailable' : 'tools.live.ready')}
      </span><Icon name="right" size={16}/></span>
    </summary>
    <div className="pref-expanded">
      {reason && <p>{control}</p>}
      <dl className="program-facts">
        <dt>{t('tools.executor.project')}</dt><dd>{t(native ? 'tools.live.native' : 'tools.live.copy')}</dd>
        {!native && <><dt>{t('tools.executor.inside')}</dt><dd>{t('tools.live.inside')}</dd>
          <dt>{t('tools.executor.excluded')}</dt><dd>{t('tools.live.excluded')}</dd></>}
        <dt>{t('tools.executor.outside')}</dt><dd>{destination || '—'}</dd>
      </dl>
      {budgets && <dl className="program-budget" aria-label={t('tools.executor.budget')}>
        {(['time', 'rounds', 'tokens', 'cost'] as const).map((item, i) =>
          <div key={item}><dt>{t(`tools.executor.${item}`)}</dt><dd>{budgets[i]}</dd></div>)}
      </dl>}
      <div className="tool-callout"><Icon name="task" size={17}/><p>{data.exercise}</p></div>
      <div className="actions">
        {!reason && <Button variant="primary" data-exercise onClick={() => submit({op:'trial',who:id})}>
          {t('tools.executor.trial')}</Button>}
        <a className="section-link" href={href(native ? '/settings/model' : '/manage/access', {project})}>
          {t(native ? 'nav.model' : 'nav.access')}<Icon name="right" size={15}/>
        </a>
      </div>
    </div>
  </details>;
}

function Board({ project, version, act, servers }: { project: string; version: string; act: Act; servers: boolean }) {
  const t = useT();
  const {snapshot, error} = useView('equipment', { project }, version);
  const data = snapshot?.data;
  if (!data) return <p role="status">{error ?? t('common.loading')}</p>;
  const submit: Submit = change => act({type: 'manageTools', project, revision: data.revision, change});
  if (servers) return <McpServices data={data} submit={submit} project={project}/>;
  if (!data.executors.some(row => row.id !== 'all')) return <p role="status">{t('tools.executor.empty')}</p>;
  return <>
    {[true, false].map(native => {
      const rows = data.executors.filter(row => row.id !== 'all' && (row.id === 'native') === native);
      return rows.length > 0 && <PreferencesSection key={String(native)} heading={t(native ? 'tools.internal' : 'tools.external')}>
        {rows.map(row => <Program key={row.id} row={row} data={data} submit={submit} project={project}/>)}
      </PreferencesSection>;
    })}
    <a className="pref-related" href={href('/monitor/compare', { project })}>
      <Icon name="branch"/>{t('tools.compare')}<Icon name="right" size={16}/>
    </a>
  </>;
}

export function Equipment({ projects, servers }: { projects: Project[]; servers: boolean }) {
  const t = useT();
  return <Management projects={projects} title={t(servers ? 'nav.mcp' : 'nav.executors')}
    detail={t(servers ? 'tools.serverHint' : 'tools.live.hint')}>
    {(project, version, act) => <Board project={project} version={version} act={act} servers={servers}/>}
  </Management>;
}
