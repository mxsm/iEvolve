import { useContext } from 'react';
import { Icon, Menu } from '../components/ui';
import { useT } from '../i18n';
import { close as closeWindow, inShell } from '../platform/shell';
import { href } from './routes';
import { LocalUser } from './shared';
import './profile.css';
import { AvatarIcon, useProfile } from './profile';

export function ProfileMenu({ project, settings }: { project?: string; settings: string }) {
  const t = useT();
  const local = useContext(LocalUser) || t('nav.profile.fallback');
  const profile = useProfile();
  const name = profile.name || local;
  const options = project ? { project } : undefined;
  const identity = <><AvatarIcon {...profile} name={name}/><bdi className="clip grow">{name}</bdi></>;
  return <div className="side-profile grow">
    <Menu className="side-user" label={t('nav.profile.menu', { name: name + ' ' + t('nav.account') })} trigger={<>
      <AvatarIcon {...profile} name={name}/>
      <span className="profile-account grow"><bdi className="clip">{name}</bdi> <small>{t('nav.account')}</small></span>
    </>}>
      {close => <>
        <div className="profile-heading" aria-hidden="true">
          {identity}<span className="clip">{profile.username ? '@' + profile.username : t('nav.profile.device')}</span>
        </div>
        <div role="separator"/>
        <a role="menuitem" href={href('/settings/model', options)} onClick={close}>
          <Icon name="cpu"/>{t('nav.profile.models')}
        </a>
        <a role="menuitem" href={href('/settings/profile', options)} onClick={close}>
          <Icon name="user"/>{t('nav.profile.edit')}
        </a>
        <a role="menuitem" href={settings} onClick={close}>
          <Icon name="gear"/>{t('nav.settings')}
        </a>
        {inShell() && <button role="menuitem" onClick={() => { close(); void closeWindow(); }}>
          <Icon name="leave"/>{t('nav.profile.closeWindow')}
        </button>}
      </>}
    </Menu>
  </div>;
}
