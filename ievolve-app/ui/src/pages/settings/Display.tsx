import { useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { href } from '../../app/routes';
import type { Theme } from '../../app/theme';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Icon } from '../../components/ui';
import { useT } from '../../i18n';
import { HomeEmblem } from '../home/HomeEmblem';
import { PreferencesSection, SelectField } from './Preferences';
import './appearance.css';

export function Themes({ current, change, busy }: { current: string; change: (theme: Theme) => void; busy?: boolean }) {
  const t = useT();
  return <div className="theme-gallery" role="group" aria-label={t('settings.theme')}>
    {(['light', 'dark', 'system'] as const).map(key => <button key={key} type="button" data-theme-choice={key}
      disabled={busy} aria-pressed={key === current} onClick={() => { if (current !== key) change(key); }}>
      <span className="theme-example" aria-hidden="true">
        <span className="theme-side"><i/><i/><i/><i/></span>
        <span className="theme-main"><i/><i/><i/><i/></span>
      </span>
      <span className="theme-name"><span aria-hidden="true">{key === current && <Icon name="check" size={13}/>}</span>
        {key === 'system' ? t('common.system') : t(`nav.${key}`)}</span>
    </button>)}
  </div>;
}

export function MotionPreview({ reduced }: { reduced: boolean }) {
  const t = useT();
  const id = useId();
  const [show, toggle] = useState(false);
  const preview = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (show) preview.current?.scrollIntoView({ block: 'nearest' });
  }, [show]);
  return <div className="motion-demo" ref={preview}>
    <button type="button" className="library-link" aria-expanded={show} aria-controls={id} onClick={() => toggle(!show)}>
      {t(show ? 'settings.motionStop' : 'settings.motionPreview')}<Icon name={show ? 'up' : 'right'} size={16}/>
    </button>
    <div id={id} hidden={!show}>
      {show && <HomeEmblem/>}
      <p className="motion-calm small mute" data-reduced={reduced}>{t('settings.motionReduced')}</p>
    </div>
  </div>;
}

type Behavior = { modifiedEnter: boolean; queue: boolean };

export function SessionDefaults({ values, save, busy, project, model, children }: {
  values: Behavior; save: (patch: Partial<Behavior>) => void; busy?: boolean; project?: string; model?: string; children?: ReactNode;
}) {
  const t = useT();
  const options = project ? { project } : undefined;
  return <PreferencesSection heading={t('common.sessions')}>
    <LanguageSelector row/>
    <SelectField title={t('settings.sendKey')} icon="compose" note={t('settings.lineHint')}
      value={values.modifiedEnter ? 'modified' : 'plain'} disabled={busy} change={key => save({ modifiedEnter: key === 'modified' })}>
      <option value="plain">Enter</option><option value="modified">Ctrl+Enter</option>
    </SelectField>
    <SelectField title={t('settings.during')} icon="stack" note={t('settings.duringHint')}
      value={values.queue ? 'queue' : 'steer'} disabled={busy} change={mode => save({ queue: mode === 'queue' })}>
      <option value="steer">{t('settings.steer')}</option><option value="queue">{t('settings.queue')}</option>
    </SelectField>
    <a className="pref-row" href={href('/settings/model', options)}>
      <Icon name="cpu"/><span>{t('native.defaultModel')}<small>{t('native.subtitle')}</small></span>
      <span className="pref-end"><bdi className="clip">{model}</bdi><Icon name="right" size={16}/></span>
    </a>
    {children}
  </PreferencesSection>;
}

export function AppearanceLink({ project }: { project?: string }) {
  const t = useT();
  return <a className="pref-related" href={href('/settings/appearance', project ? { project } : {})}>
    <Icon name="palette"/>{t('settings.switchAppearance')}<Icon name="right" size={16}/>
  </a>;
}
