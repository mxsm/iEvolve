import { useContext, useState } from 'react';
import { AvatarIcon, avatars, saveProfile, useProfile, type Avatar } from '../../app/profile';
import { LocalUser } from '../../app/shared';
import { Button, Icon } from '../../components/ui';
import { useT } from '../../i18n';
import { PageHeading, PreferencesSection } from './Preferences';

export function ProfileSettings() {
  const t = useT();
  const local = useContext(LocalUser) || t('nav.profile.fallback');
  const profile = useProfile();
  const [draft, edit] = useState(profile);
  const [status, report] = useState<'saved' | 'error'>();
  const name = draft.name.trim() || local;
  const dirty = draft.name !== profile.name || draft.avatar !== profile.avatar;
  return <main className="preferences scroll" data-ready>
    <form className="pref-content identity-form" onSubmit={e => {
      e.preventDefault();
      if (!dirty) return;
      const next = { ...draft, name: draft.name.trim() };
      if (!saveProfile(next)) { report('error'); return; }
      edit(next);
      report('saved');
    }}>
      <PageHeading title={t('nav.profile.edit')} detail={t('nav.profile.hint')}/>
      <div className="identity-preview">
        <AvatarIcon name={name} avatar={draft.avatar}/>
        <div><bdi>{name}</bdi><small>{t('nav.account')}</small></div>
      </div>
      <label className="identity-name">{t('nav.profile.name')}
        <span><Icon name="user" size={20}/>
          <input type="text" maxLength={32} value={draft.name} placeholder={local} dir="auto" autoComplete="off"
            onChange={event => { edit({ ...draft, name: event.target.value }); report(undefined); }}/>
        </span>
      </label>
      <PreferencesSection heading={t('settings.accountChoices')}>
        <div className="pref-row pref-static">
          <Icon name="palette"/><span>{t('nav.profile.avatar')}<small>{t('settings.avatarHint')}</small></span>
          <div role="radiogroup" aria-label={t('nav.profile.avatar')} className="identity-options">
            {(Object.keys(avatars) as Avatar[]).map(id => <label key={id} title={t(`nav.profile.${id}`)}>
              <input className="sr" type="radio" name="avatar" checked={draft.avatar === id}
                aria-label={t(`nav.profile.${id}`)} onChange={() => { edit({ ...draft, avatar: id }); report(undefined); }}/>
              <AvatarIcon avatar={id} name={name}/>
            </label>)}
          </div>
        </div>
        <div className="pref-row pref-static">
          <Icon name="lock"/><span>{t('settings.visibility')}<small>{t('settings.deviceOnly')}</small></span>
          <span>{t('nav.profile.device')}</span>
        </div>
      </PreferencesSection>
      <footer className="pref-actions">
        {status === 'error' && <p className="pref-error" role="alert">{t('nav.profile.saveFailed')}</p>}
        {status === 'saved' && <span className="pref-saved" role="status"><Icon name="check"/>{t('settings.profileSaved')}</span>}
        {dirty && <Button onClick={() => { edit(profile); report(undefined); }}>{t('settings.cancel')}</Button>}
        <Button type="submit" variant="primary" disabled={!dirty}>{t('settings.saveIdentity')}</Button>
      </footer>
    </form>
  </main>;
}
