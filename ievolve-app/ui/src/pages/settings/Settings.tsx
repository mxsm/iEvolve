import { useId, useState, type ReactNode } from 'react';
import { href, sections } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { usePreferences } from '../../app/preferences';
import { SessionDefaults, AppearanceLink } from './Display';
import { PageHeading, PreferencesSection } from './Preferences';
import { Button, Icon, Mark, Options, Switch } from '../../components/ui';
import type { ModelProfile, SettingsData } from '../../domain/settings';
import { formatNumber, refusalText, useT } from '../../i18n';
import { Appearance } from './Appearance';
import './settings.css';

function Evaluation({ model }: { model: ModelProfile }) {
  const t = useT();
  const backend = useBackend();
  const [notice, report] = useState<Refused | 'settings.retested' | 'settings.reselectModel' | 'settings.retestFailed'>();
  const passed = model.results.filter(item => !item.failure).length;
  return <section className="card model-results" aria-label={t('settings.modelEvaluation')}>
    <div className="model-score">
      <span aria-hidden="true">{formatNumber(passed)}<span className="mute"> / {formatNumber(model.results.length)}</span></span>
      <h2 className="h2">{t('settings.score', { count: model.results.length, passed })}</h2>
    </div>
    <ul>{model.results.map(({ name, failure }) =>
      <li key={name}><Mark kind={failure ? 'bad' : 'ok'} label/>
        <div>{name}{failure && <p className="mute small">{failure}</p>}</div>
      </li>)}
    </ul>
    <p>{model.advice}</p>
    <div className="actions small mute">
      <span>{t('settings.accuracy', { accuracy: formatNumber(model.accuracy / 100, { style: 'percent' }) })}</span>
      <span>{t('settings.speed', { count: model.speed })}</span>
      <span>{model.tested}</span>
      <Button onClick={async () => {
        try {
          const result = await backend.act({ type: 'settings', op: 'retest', model: model.name });
          report(result.kind === 'done' ? 'settings.retested' : result.kind === 'refused' ? result : 'settings.reselectModel');
        } catch { report('settings.retestFailed'); }
      }}>{t('settings.retest')}</Button>
    </div>
    {notice && <p role="status" className="small mute">{typeof notice === 'string' ? t(notice) : refusalText(t, notice.reason)}</p>}
  </section>;
}

function Address({ model }: { model: ModelProfile }) {
  const t = useT();
  const backend = useBackend();
  const feedback = useId();
  const [editing, edit] = useState(false);
  const [notice, report] = useState<Refused | 'settings.addressSaved' | 'settings.addressInvalid' | 'settings.reselectModel' | 'common.preferenceError'>();
  const invalid = notice === 'settings.addressInvalid' || (typeof notice === 'object' && notice.reason.code === 'invalid_address');
  return <>
    {editing ? <form className="model-address" onSubmit={async event => {
      event.preventDefault();
      const address = String(new FormData(event.currentTarget).get('address'));
      try {
        const result = await backend.act({ type: 'settings', op: 'address', model: model.name, address });
        if (result.kind === 'done') {
          edit(false);
          report('settings.addressSaved');
        } else report(result.kind === 'refused' ? result : 'settings.reselectModel');
      } catch { report('common.preferenceError'); }
    }}>
      <label>{t('settings.address')}<input autoFocus className="mono" name="address" required defaultValue={model.address}
        aria-invalid={invalid} aria-describedby={notice ? feedback : undefined}
        onChange={() => report(undefined)}
        onInvalid={event => {
          event.preventDefault();
          report('settings.addressInvalid');
          event.currentTarget.focus();
        }}/></label>
      <p className="small mute">{t('settings.addressHint')}</p>
      <div className="actions">
        <Button size="s" type="submit" variant="primary">{t('settings.saveAddress')}</Button>
        <Button size="s" onClick={() => { edit(false); report(undefined); }}>{t('settings.cancel')}</Button>
      </div>
    </form> : <button className="link" onClick={() => { edit(true); report(undefined); }}>{t('settings.editAddress')}</button>}
    {notice && <p id={feedback} role="status" className={editing ? 'small c-bad' : 'small mute'}>
      {typeof notice === 'string' ? t(notice) : refusalText(t, notice.reason)}
    </p>}
  </>;
}

function Model({ data }: { data: SettingsData }) {
  const t = useT();
  const backend = useBackend();
  const [notice, report] = useState<Refused | 'settings.notFound' | 'common.preferenceError'>();
  const model = data.models.find(item => item.name === data.current);
  if (!model) return <p role="status">{t('settings.noModels')}</p>;
  return <>
    <header className="page-head"><h1>{t('settings.model', { name: model.name })}</h1><p>{t('settings.local')}</p></header>
    <div className="model-settings">
      <section>
        <h2>{t('settings.choose')}</h2>
        <Options label={t('settings.choose')} value={model.name} options={data.models.map(item => ({
          key: item.name, title: <code>{item.name}</code>, note: t('settings.endpoint', { service: item.service, address: item.address }),
          end: <span className="small c-ok">{t('settings.connected')}</span>,
        }))} onChange={async name => {
          try {
            const result = await backend.act({ type: 'settings', op: 'select', model: name });
            report(result.kind === 'done' ? undefined : result.kind === 'refused' ? result : 'settings.notFound');
          } catch { report('common.preferenceError'); }
        }}/>
        {notice && <p role="alert" className="small c-bad">{typeof notice === 'string' ? t(notice) : refusalText(t, notice.reason)}</p>}
        <Address key={model.name} model={model}/>
        <h2>{t('settings.profile')}</h2>
        <dl className="kv">
          <dt>{t('settings.context')}</dt><dd>{t('settings.tokens', { count: model.context })}</dd>
          <dt>{t('settings.tools')}</dt><dd>{model.tools}</dd>
          <dt>{t('settings.images')}</dt><dd>{model.images}</dd>
          <dt>{t('settings.edits')}</dt><dd>{model.edits}</dd>
          <dt>{t('settings.reasoning')}</dt><dd>{model.reasoning}</dd>
        </dl>
        <div className="card model-limit">
          <span className="mute"><Icon name="lock" size={16}/></span>
          <div>{t('settings.connection')}<p className="small mute">{t('settings.noFallback')}</p></div>
        </div>
      </section>
      <Evaluation key={model.name} model={model}/>
    </div>
  </>;
}

type Preference = keyof SettingsData['preferences'];
const groups = {
  general: { heading: 'native.desktop', rows: ['showHints', 'keepDrafts'] },
  project: { heading: 'settings.checks', rows: ['checkTests', 'checkFormatting'] },
  learning: { heading: 'settings.learning', rows: ['reviewMemory', 'evaluatePacks'] },
  appearance: { heading: 'settings.notifications', rows: ['notifyApproval', 'notifyCompletion'] },
  data: { heading: 'settings.updates', rows: ['notifyUpdates'] },
} as const satisfies Record<string, { heading: string; rows: Preference[] }>;

function preferenceKey(key: Preference) {
  return key === 'showHints' || key === 'keepDrafts' ? `common.${key}` as const : `settings.${key}` as const;
}

function Preferences({ data, tab }: { data: SettingsData; tab: string }) {
  const backend = useBackend();
  const t = useT();
  const [notice, report] = useState<Refused | { key: Preference; value: boolean; ok: boolean }>();
  if (!Object.hasOwn(groups, tab)) return null;
  const group = groups[tab as keyof typeof groups];
  return <PreferencesSection heading={t(group.heading)} scope={<span className="small mute">{t('common.demoPreferences')}</span>}>
    {group.rows.map(key => {
      const name = preferenceKey(key);
      return <div className="pref-row" key={key}>
        <Icon name={tab === 'appearance' ? 'bell' : tab === 'learning' ? 'memory' : 'settings'}/>
        <span>{t(name)}<small>{t(`${name}Description`)}</small></span>
        <Switch label={t(name)} on={data.preferences[key]} onChange={async value => {
          try {
            const result = await backend.act({ type: 'settings', op: 'preference', key, value });
            report(result.kind === 'refused' ? result : { key, value, ok: result.kind === 'done' });
          } catch { report({ key, value, ok: false }); }
        }}/>
      </div>;
    })}
    {notice && <p role="status" className="small mute">
      {'reason' in notice ? refusalText(t, notice.reason) : notice.ok
        ? t(notice.value ? 'common.preferenceOn' : 'common.preferenceOff', { label: t(preferenceKey(notice.key)) })
        : t('common.preferenceError')}
    </p>}
  </PreferencesSection>;
}

function General({ model, project }: { model: string; project?: string }) {
  const prefs = usePreferences();
  return <SessionDefaults values={prefs} save={prefs.update} project={project} model={model}/>;
}

export function Settings({ tab, errorCard, project }: { tab: string; errorCard?: ReactNode; project?: string }) {
  const t = useT();
  const { snapshot, error } = useView('settings', {});
  if (!snapshot) return <main className="state-page" role="status">{t(error ? 'settings.loadFailed' : 'common.loading')}</main>;
  const data = snapshot.data;
  if (tab === 'model') return <main className="page scroll settings-page" data-ready><Model data={data}/></main>;
  const title = sections.settings.find(([path]) => path === '/settings/' + tab)?.[1] ?? 'nav.settings';
  const scoped = tab === 'project' || tab === 'learning';
  const options = project ? { project } : undefined;
  const detail = tab === 'appearance' ? 'settings.lookDescription' : tab === 'general' ? 'settings.globalDefaults' :
    tab === 'learning' ? 'native.learningDescription' : tab === 'project' ? 'native.projectDescription' : 'native.dataDescription';
  return <main className="preferences scroll sample-preferences" data-ready key={tab}>
    <div className="pref-content">
      <PageHeading title={t(title)} detail={t(detail)} badge={scoped ? project ?? data.project : undefined}/>
      {tab === 'general' && <General model={data.current} project={project}/>}
      {tab === 'appearance' && <Appearance/>}
      {tab === 'data' && <>
        {errorCard}
        <PreferencesSection heading={t('settings.localData')}>
          <div className="pref-row pref-static"><Icon name="disk"/>
            <span>{t('settings.version', { version: data.version })}<small>{t('settings.localDataDescription')}</small></span>
          </div>
        </PreferencesSection>
      </>}
      <Preferences tab={tab} data={data}/>
      {tab === 'general' && <>
        <AppearanceLink project={project}/>
        <a className="library-link" href={href('/setup')}><Icon name="shield"/>{t('common.startupChecks')}</a>
      </>}
      {tab === 'project' && <a className="pref-related" href={href('/manage/access', options)}><Icon name="shield"/>{t('settings.access')}</a>}
      {tab === 'learning' && <div className="actions">
        <a className="btn" href={href('/manage/memory', options)}>{t('settings.memory')}</a>
        <a className="btn" href={href('/manage/packs', options)}>{t('settings.packs')}</a>
      </div>}
      {tab === 'data' && <a className="pref-related" href={href('/history', options)}>
        <Icon name="clock"/>{t('settings.relatedHistory')}<Icon name="right" size={16}/>
      </a>}
    </div>
  </main>;
}
