import { useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { Icon } from '../../components/ui';
import type { Project, SharedPreferences } from '../../domain/generated';
import { displayName, knownEffort, providerName } from '../../domain/native';
import { useT } from '../../i18n';
import { HomeEmblem } from '../home/HomeEmblem';
import { actionProblem, ProjectPicker, ProjectReview, useConnections } from '../native/Connections';
import { ProviderRows } from '../native/ProviderRows';
import { Advanced } from './Advanced';
import { PreferencesSection, SelectField, usePreferences } from './Preferences';

type Props = { projects: Project[]; prefs: SharedPreferences; initial?: string };

export function NativeSettings({ projects, prefs, initial }: Props) {
  const t = useT();
  const backend = useBackend();
  const [selected, choose] = useState(initial);
  const project = projects.find(p => p.id === selected)?.id ?? projects[0]?.id;
  const [picker, setPicker] = useState(false);
  const [problem, report] = useState('');
  const connection = useConnections(project);
  const { data, pending, run } = connection;
  const { save, saving, notice } = usePreferences(prefs);
  const busy = picker || saving || !!pending;
  const catalog = useView('userData', project ? undefined : {});
  const profiles = data?.profiles ?? catalog.snapshot?.data?.profiles ?? [];
  const values = prefs.values;
  const current = profiles.find(p => p.name === values.model);
  const providers = data?.providers ?? [];
  const external = values.executor !== 'native';

  async function open() {
    if (busy) return;
    setPicker(true);
    report('');
    try {
      const result = await backend.act({type:'chooseProject'});
      if (result.kind !== 'done') { report(actionProblem(t,result)); return; }
      const next = (await backend.load('projects',{})).data.find(p => p.available && p.id)?.id;
      if (next) changeProject(next);
    } catch { report(t('common.failed')); }
    finally { setPicker(false); }
  }

  function changeProject(id: string) {
    choose(id);
    report('');
    location.hash = href('/settings/model', {project:id});
  }

  function selectModel(name: string) {
    const model = profiles.find(p => p.name === name);
    const row = providers.find(p => p.provider === model?.destination);
    if (!model || !row || busy) return;
    const effort = current && model.efforts.includes(values.effort) ? values.effort : model.defaultEffort;
    const apply = () => save({model:name, effort});
    if (row.configured) void apply();
    else if (row.next) void run(row.provider, undefined, apply);
  }

  function permission(mode: string) {
    if (mode === 'each' && values.startup !== 'checked') {
      location.hash = href('/setup', {scene:'sandbox', ...(project ? {project} : {})});
    } else if (mode === 'each' || (mode === 'read' && !external)) void save({mode});
  }

  return <main className="preferences scroll" data-ready>
    <div className="pref-content">
      <header className="pref-heading">
        <div><h1>{t('native.heading')}</h1><p>{t('native.subtitle')}</p></div>
        <HomeEmblem/>
      </header>
      <PreferencesSection heading={t('native.connections')} scope={
        <ProjectPicker projects={projects} project={project} choose={changeProject} disabled={busy} open={() => void open()}/>
      }>
        {!project ? <p className="pref-note">{t('native.missingProject')}</p> :
          data ? <ProviderRows key={project} disabled={busy} connection={connection}/> :
          !connection.error && <p role="status" className="pref-note">{t('common.loading')}</p>}
      </PreferencesSection>
      {problem && <p role="alert">{problem}</p>}
      {connection.notice}
      {project && <ProjectReview key={project} project={project} busy={!!pending}/>}
      <PreferencesSection heading={t('native.defaults')} scope={
        <span className="pref-scope">{notice}<span>{t('native.global')}</span></span>
      }>
        <SelectField icon="stack" title={t('native.defaultModel')} value={current?.name ?? ''}
          disabled={busy || !data} change={selectModel}>
          {!current && <option disabled value="">{t('settings.choose')}</option>}
          {providers.map(row => <optgroup label={providerName[row.provider]} key={row.provider}>
            {profiles.filter(p => p.destination === row.provider).map(p =>
              <option key={p.name} value={p.name} disabled={!row.configured && !row.next}>
                {displayName(p.name)}{!row.configured && p.name !== current?.name ? ' · ' + t('native.connect') : ''}
              </option>)}
          </optgroup>)}
          {!data && current && <option value={current.name}>{displayName(current.name)}</option>}
        </SelectField>
        {profiles.length > 0 && !current && <p role="status" className="pref-note">{t('settings.unsupportedModel')}</p>}
        <SelectField icon="effort" title={t('home.effort')} value={current ? values.effort : ''}
          disabled={busy || !current} change={effort => void save({effort})}>
          {!current && <option value="">—</option>}
          {current?.efforts.map(level => <option key={level} value={level}>{knownEffort(level) ? t(`home.levels.${level}`) : level}</option>)}
        </SelectField>
        <SelectField icon="shield" title={t('native.permission')} value={values.mode}
          disabled={busy || external} change={permission}>
          <option value="read">{t('home.read')}</option><option value="each">{t('native.ask')}</option>
        </SelectField>
      </PreferencesSection>
      <p className="pref-help small"><Icon name="clock" size={15}/>{t(external ? 'native.externalNote' : 'native.defaultsNote')}</p>
      <Advanced prefs={prefs} save={save} busy={busy} project={project} profiles={profiles}/>
    </div>
  </main>;
}
