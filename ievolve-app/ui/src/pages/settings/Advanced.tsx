import { useId, useState } from 'react';
import { href } from '../../app/routes';
import { Button, Icon } from '../../components/ui';
import type { ModelDetails, SharedPreferences } from '../../domain/generated';
import { displayName, knownEffort } from '../../domain/native';
import { getLocale, useT } from '../../i18n';
import { SelectField, type usePreferences } from './Preferences';

type Props = {
  prefs: SharedPreferences; busy: boolean; project?: string; profiles: ModelDetails[];
  save: ReturnType<typeof usePreferences>['save'];
};

function micros(amount: string) {
  if (amount === '') return null;
  if (!/^\d{1,4}(?:\.\d{1,6})?$/.test(amount)) return undefined;
  const [units, fraction = ''] = amount.split('.');
  const value = Number(units) * 1_000_000 + Number(fraction.padEnd(6, '0'));
  return value > 4_294_967_295 ? undefined : value;
}

function Limit({ prefs, busy, save }: Pick<Props,'prefs'|'busy'|'save'>) {
  const t = useT();
  const id = useId();
  const original = prefs.values.maxMicros;
  const initial = original === null ? '' : String(original / 1_000_000);
  const [amount, set] = useState(initial);
  const value = micros(amount);
  return <div className="pref-limit">
    <label htmlFor={id}>{t('settings.limit')}</label>
    <div className="actions">
      <input id={id} inputMode="decimal" autoComplete="off" value={amount} aria-describedby={id + '-hint'}
        disabled={busy} aria-invalid={value === undefined} onChange={e => set(e.target.value)}/>
      <Button disabled={busy || value === undefined || original === value}
        onClick={() => value !== undefined && void save({maxMicros:value})}>{t('native.limitSave')}</Button>
      {amount !== initial && <Button disabled={busy} onClick={() => set(initial)}>{t('native.reset')}</Button>}
    </div>
    <p id={id + '-hint'} className={value === undefined ? 'small c-bad' : 'small mute'}>
      {t(value === undefined ? 'native.invalidLimit' : 'settings.limitHint')}
    </p>
    {original === 0 && <p className="small">{t('native.costWarning')}</p>}
  </div>;
}

function Profiles({ profiles, initial }: { profiles: ModelDetails[]; initial: string }) {
  const t = useT();
  const [selected, choose] = useState(initial);
  const model = profiles.find(p => p.name === selected) ?? profiles[0];
  if (!model) return null;
  return <div>
    <SelectField title={t('native.modelDetails')} icon="stack" value={model.name} change={choose}>
      {profiles.map(p => <option key={p.name} value={p.name}>{displayName(p.name)}</option>)}
    </SelectField>
    <dl className="pref-profile small">
      <dt>{t('settings.context')}</dt><dd>{Number(model.context).toLocaleString(getLocale())}</dd>
      <dt><Icon name="effort" size={16}/>{t('native.modelSupported')}</dt>
      <dd>{model.efforts.map(level => knownEffort(level) ? t(`home.levels.${level}`) : level).join(' · ')}</dd>
      <dt>{t('settings.tools')}</dt><dd>{t(model.tools ? 'settings.yes' : 'settings.no')}</dd>
      <dt>{t('settings.images')}</dt><dd>{t(model.images ? 'settings.yes' : 'settings.no')}</dd>
      <dt>{t('settings.profileHint')}</dt><dd>{model.results ?? t('native.noScore')}</dd>
    </dl>
    {model.destination === 'deepseek' && <p className="small pref-note">{t('settings.deepseekScope')}</p>}
    <p className="small pref-note">{t('settings.noFallback')}</p>
  </div>;
}

export function Advanced({ prefs, busy, save, project, profiles }: Props) {
  const t = useT();
  const options: Record<string,string> = project ? {project} : {};
  return <details className="pref-advanced pref-list">
    <summary className="pref-row">
      <Icon name="sliders"/><span>{t('native.advanced')}<small>{t('native.advancedHint')}</small></span>
      <Icon name="right" size={17}/>
    </summary>
    <Limit key={String(prefs.values.maxMicros)} prefs={prefs} busy={busy} save={save}/>
    <Profiles profiles={profiles} initial={prefs.values.model}/>
    <a className="pref-row" href={href('/setup',{...options,scene:'sandbox',source:'advanced'})}>
      <Icon name="shieldok"/><span>{t('native.sandbox')}</span><Icon name="right" size={17}/>
    </a>
    <a className="pref-row" href={href('/settings/project', options)}>
      <Icon name="folder"/><span>{t('native.projectAccess')}</span><Icon name="right" size={17}/>
    </a>
  </details>;
}
