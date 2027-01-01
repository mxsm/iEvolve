import { useContext, useState } from 'react';
import { AvatarIcon, avatars, readPhoto, saveProfile, useProfile, type Avatar } from '../../app/profile';
import { ProfileStats, type ActivityRecord } from './ProfileStats';
import { useView } from '../../backend/context';
import type { Project } from '../../domain/types';
import { LocalUser } from '../../app/shared';
import { Button, Icon } from '../../components/ui';
import { useT } from '../../i18n';
import { PageHeading, PreferencesSection } from './Preferences';

export function ProfilePage({projects}:{projects:Project[]}) {
  const revision = JSON.stringify(projects.map(p => [p.id, p.available, p.sessions.map(s => [s.id,s.status,s.revision])]));
  const { snapshot, error } = useView('overview', {}, revision);
  const records = snapshot?.data?.tasks.map(task => ({
    when: task.when, used: task.used, durationMs: Number(task.longestRunMs),
  }));
  return <ProfileSettings records={records} partial={!!error || !!snapshot?.data?.recorded?.unavailable}/>;
}

export function ProfileSettings({records = [], partial}:{records?:ActivityRecord[]; partial?:boolean}) {
  const t = useT();
  const local = useContext(LocalUser) || t('nav.profile.fallback');
  const profile = useProfile();
  const [draft, edit] = useState(profile);
  const [status, report] = useState<'saved' | 'error'>();
  const name = draft.name.trim() || local;
  const [picture, setPicture] = useState<'error'|'reading'>();
  const dirty = draft.name !== profile.name || draft.avatar !== profile.avatar ||
    draft.username !== profile.username || draft.photo !== profile.photo;
  return <main className="preferences scroll" data-ready>
    <form className="pref-content identity-form" onSubmit={e => {
      e.preventDefault();
      if (!dirty) return;
      const next = { ...draft, name: draft.name.trim(), username:draft.username?.trim().replace(/^@/,'') };
      if (!saveProfile(next)) { report('error'); return; }
      edit(next);
      report('saved');
    }}>
      <PageHeading title={t('nav.profile.edit')} detail={t('nav.profile.hint')}/>
      <div className="identity-preview">
        <AvatarIcon {...draft} name={name}/>
        <div className="grow"><bdi>{name}</bdi><small>{draft.username ? '@'+draft.username : t('nav.account')}</small></div>
        <label className="picture-upload">
          <Icon name="image" size={15}/>{t('nav.photo')}
          <input type="file" className="sr" accept="image/png,image/jpeg,image/webp" disabled={picture === 'reading'}
            onChange={async e => {
              const file = e.target.files?.[0];
              if (!file) return;
              e.target.value = '';
              setPicture('reading');
              try {
                const photo = await readPhoto(file);
                edit(old => ({...old,photo}));
                report(undefined);
                setPicture(undefined);
              } catch { setPicture('error'); }
            }}/>
        </label>
      </div>
      {picture === 'error' && <p role="alert" className="pref-error">{t('nav.photoFail')}</p>}
      <div className="identity-fields">
      <label className="identity-name">{t('nav.profile.name')}
        <span><Icon name="user" size={20}/>
          <input type="text" maxLength={32} value={draft.name} placeholder={local} dir="auto" autoComplete="off"
            onChange={event => { edit({ ...draft, name: event.target.value }); report(undefined); }}/>
        </span>
      </label>
      <label className="identity-name">{t('nav.username')}
        <span>@<input type="text" aria-label={t('nav.username')} maxLength={32} value={draft.username ?? ''}
          autoComplete="off" onChange={event => {
            edit({...draft, username: event.target.value.replace(/^@/,'')}); report(undefined);
          }}/></span>
      </label>
      </div>
      <PreferencesSection heading={t('settings.accountChoices')}>
        <div className="pref-row pref-static">
          <Icon name="palette"/><span>{t('nav.profile.avatar')}<small>{t('settings.avatarHint')}</small></span>
          <div role="radiogroup" aria-label={t('nav.profile.avatar')} className="identity-options">
            {(Object.keys(avatars) as Avatar[]).map(id => <label key={id} title={t(`nav.profile.${id}`)}>
              <input className="sr" type="radio" name="avatar" checked={!draft.photo && draft.avatar === id}
                aria-label={t(`nav.profile.${id}`)} onChange={() => { edit({ ...draft, photo:undefined, avatar: id }); report(undefined); }}/>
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
        <Button type="submit" variant="primary" disabled={!dirty || picture === 'reading'}>{t('settings.saveIdentity')}</Button>
      </footer>
      {partial && <p role="status">{t('nav.catalogPartial')}</p>}
      <ProfileStats records={records} profile={{...draft,name}}/>
    </form>
  </main>;
}
