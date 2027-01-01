import type { ReactNode } from 'react';
import { href } from '../../app/routes';
import { useView } from '../../backend/context';
import { Icon } from '../../components/ui';
import type { SharedPreferences } from '../../domain/generated';
import { displayName, knownEffort, providerName } from '../../domain/native';
import { useT } from '../../i18n';
import { ProjectReview, useConnections } from '../native/Connections';
import { ProviderRows } from '../native/ProviderRows';
import { Advanced } from './Advanced';
import { PageHeading, PreferencesSection, SelectField, usePreferences } from './Preferences';

type Props = { prefs: SharedPreferences; project?: string; projectName?: string; picker: (busy:boolean) => ReactNode };

export function NativeSettings({ prefs, project, projectName, picker }: Props) {
  const t = useT();
  const connection = useConnections(project);
  const { data, pending, run } = connection;
  const { save, saving, notice } = usePreferences(prefs);
  const busy = saving || !!pending;
  const catalog = useView('userData', project ? undefined : {});
  const profiles = data?.profiles ?? catalog.snapshot?.data?.profiles ?? [];
  const values = prefs.values;
  const current = profiles.find(p => p.name === values.model);
  const providers = data?.providers ?? [];
  const external = values.executor !== 'native';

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
    if (mode === 'each' && values.startup !== 'local' && values.startup !== 'fileReview') {
      location.hash = href('/setup', {scene:'access', source:'defaults', ...(project ? {project} : {})});
    } else if (mode === 'each' || (mode === 'read' && !external)) void save({mode});
  }

  return <main className="preferences scroll" data-ready>
    <div className="pref-content">
      <PageHeading title={t('nav.model')} detail={t('native.subtitle')} control={picker(busy)}/>
      <PreferencesSection heading={t('native.defaults')} scope={
        <span className="pref-scope">{notice}<span>{t('native.global')}</span></span>
      }>
        <SelectField icon="stack" title={t('native.defaultModel')} value={current?.name ?? ''}
          disabled={busy || !data} change={selectModel}>
          {!current && <option disabled value="">{t('settings.choose')}</option>}
          {providers.map(row => <optgroup label={providerName[row.provider]} key={row.provider}>
            <legend data-provider={row.provider}>
              <Icon name={row.provider === 'openai' ? 'cloud' : 'depth'} size={16}/>
              {providerName[row.provider]}
            </legend>
            {profiles.filter(p => p.destination === row.provider).map(p => {
              const name = displayName(p.name);
              const hint = !row.configured && p.name !== current?.name
                ? t(row.next ? 'native.connect' : 'tools.unavailable') : undefined;
              return <option key={p.name} value={p.name} disabled={!row.configured && !row.next}
                aria-label={hint && `${name} · ${hint}`}>
                {name}{hint && <span className="pref-model-hint"> {hint}</span>}
              </option>;
            })}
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
          <option value="read">{t('home.read')}</option><option value="each">{t(values.startup === 'fileReview' ? 'native.fileReview' : 'native.ask')}</option>
        </SelectField>
      </PreferencesSection>
      <p className="pref-help small"><Icon name="clock" size={15}/>{t(external ? 'native.externalNote' : 'native.defaultsNote')}</p>
      <PreferencesSection heading={t('native.connections')}>
        {!project ? <p className="pref-note">{t('native.missingProject')}</p> :
          data ? <ProviderRows key={project} disabled={busy} connection={connection} projectName={projectName}/> :
          !connection.error && <p role="status" className="pref-note">{t('common.loading')}</p>}
      </PreferencesSection>
      {connection.notice}
      {project && <ProjectReview key={project} project={project} busy={!!pending}/>}
      <Advanced prefs={prefs} save={save} busy={busy} project={project} profiles={profiles}/>
      {project && <a className="pref-related" href={href('/manage/access', {project})}>
        <Icon name="shield"/>{t('tools.viewPolicy')}<Icon name="right" size={16}/>
      </a>}
    </div>
  </main>;
}
