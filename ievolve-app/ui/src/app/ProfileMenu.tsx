import { useContext, useLayoutEffect, useRef, useState } from 'react';
import { Icon, IconButton, Menu } from '../components/ui';
import { useT } from '../i18n';
import { close as closeWindow, inShell } from '../platform/shell';
import { href } from './routes';
import { LocalUser } from './shared';
import './profile.css';

const avatars = { initial: '', tiger: '🐯', panda: '🐼', fox: '🦊', penguin: '🐧' };
type Avatar = keyof typeof avatars;
type Profile = { name: string; avatar: Avatar };
type Panel = 'edit' | 'help';
const key = 'sidebarProfile';
const defaults: Profile = { name: '', avatar: 'initial' };

function loadProfile(): Profile {
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? 'null');
    if (typeof saved?.name === 'string' && saved.name.length <= 32 &&
        typeof saved.avatar === 'string' && Object.hasOwn(avatars, saved.avatar)) {
      return { name: saved.name.trim(), avatar: saved.avatar };
    }
  } catch { /* Storage can be unavailable or contain an older format. */ }
  return defaults;
}

function AvatarIcon({ name, avatar }: Profile) {
  const symbol = avatars[avatar] || Array.from(name)[0]?.toUpperCase();
  return <span className="side-avatar" data-avatar={avatar} data-symbol={symbol} aria-hidden="true"/>;
}

export function ProfileMenu({ project, settings }: { project?: string; settings: string }) {
  const t = useT();
  const local = useContext(LocalUser) || t('nav.profile.fallback');
  const [profile, setProfile] = useState(loadProfile);
  const [panel, setPanel] = useState<Panel>();
  const name = profile.name || local;
  const options = project ? { project } : undefined;
  const identity = <><AvatarIcon name={name} avatar={profile.avatar}/><bdi className="clip grow">{name}</bdi></>;
  return <div className="side-profile grow">
    <Menu className="side-user" label={t('nav.profile.menu', { name })} trigger={identity}>
      {close => <>
        <div className="profile-heading" aria-hidden="true">
          {identity}<span>{t('nav.profile.device')}</span>
        </div>
        <div role="separator"/>
        <a role="menuitem" href={href('/settings/model', options)} onClick={close}>
          <Icon name="cpu"/>{t('nav.profile.models')}
        </a>
        <a role="menuitem" href={href('/settings/appearance', options)} onClick={close}>
          <Icon name="palette"/>{t('nav.profile.personalize')}
        </a>
        <button role="menuitem" aria-haspopup="dialog" onClick={() => { close(); setPanel('edit'); }}>
          <Icon name="user"/>{t('nav.profile.edit')}
        </button>
        <a role="menuitem" href={settings} onClick={close}>
          <Icon name="gear"/>{t('nav.settings')}<kbd aria-hidden="true">Ctrl+,</kbd>
        </a>
        <div role="separator"/>
        <button role="menuitem" aria-haspopup="dialog" onClick={() => { close(); setPanel('help'); }}>
          <Icon name="help"/>{t('nav.profile.help')}<Icon name="right" size={15}/>
        </button>
        {inShell() && <button role="menuitem" onClick={() => { close(); void closeWindow(); }}>
          <Icon name="leave"/>{t('nav.profile.closeWindow')}
        </button>}
      </>}
    </Menu>
    {panel && <ProfileDialog panel={panel} profile={profile} local={local}
      dismiss={() => setPanel(undefined)} onSave={setProfile}/>}
  </div>;
}

function ProfileDialog({ panel, profile, local, dismiss, onSave }: {
  panel: Panel; profile: Profile; local: string; dismiss: () => void; onSave: (value: Profile) => void;
}) {
  const t = useT();
  const dialog = useRef<HTMLDialogElement>(null);
  const [name, setName] = useState(profile.name);
  const [avatar, setAvatar] = useState(profile.avatar);
  const [failed, setFailed] = useState(false);
  useLayoutEffect(() => {
    const el = dialog.current!;
    const opener = document.activeElement;
    if (el.showModal) el.showModal();
    else el.open = true;
    el.querySelector<HTMLElement>(panel === 'edit' ? 'input[type="text"]' : 'button')?.focus();
    return () => {
      el.close?.();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus({ preventScroll: true });
    };
  }, [panel]);
  function save() {
    const next = { name: name.trim(), avatar };
    try {
      if (!next.name && avatar === 'initial') localStorage.removeItem(key);
      else localStorage.setItem(key, JSON.stringify(next));
    } catch { setFailed(true); return; }
    onSave(next);
    dismiss();
  }
  return <dialog ref={dialog} className="profile-dialog" aria-labelledby="profile-title"
    onCancel={dismiss} onKeyDown={e => {
      if (e.key !== 'Escape') return;
      e.stopPropagation();
      if (!e.nativeEvent.isComposing) { e.preventDefault(); dismiss(); }
    }}>
    <header>
      <h2 className="grow" id="profile-title">{t(panel === 'edit' ? 'nav.profile.edit' : 'nav.profile.shortcuts')}</h2>
      <IconButton icon="close" label={t('nav.close')} onClick={dismiss}/>
    </header>
    {panel === 'help' ? <dl>
      {([['nav.newSession', 'Ctrl+N'], ['nav.search', 'Ctrl+K'], ['nav.settings', 'Ctrl+,'],
        ['nav.close', 'Esc']] as const).map(([label, shortcut]) =>
        <div key={label}><dt>{t(label)}</dt><dd><kbd>{shortcut}</kbd></dd></div>)}
    </dl> : <form onSubmit={e => { e.preventDefault(); save(); }}>
      <fieldset>
        <legend>{t('nav.profile.avatar')}</legend>
        {(Object.keys(avatars) as Avatar[]).map(id => <label key={id} title={t(`nav.profile.${id}`)}>
          <input className="sr" type="radio" name="avatar" checked={avatar === id}
            aria-label={t(`nav.profile.${id}`)} onChange={() => setAvatar(id)}/>
          <AvatarIcon avatar={id} name={name.trim() || local}/>
        </label>)}
      </fieldset>
      <label>{t('nav.profile.name')}
        <input type="text" maxLength={32} value={name} placeholder={local} dir="auto"
          onChange={event => setName(event.target.value)}/>
      </label>
      <p>{t('nav.profile.hint')}</p>
      {failed && <p role="alert">{t('nav.profile.saveFailed')}</p>}
      <footer>
        <button type="button" className="btn" onClick={dismiss}>{t('settings.cancel')}</button>
        <button type="submit" className="btn primary">{t('nav.profile.save')}</button>
      </footer>
    </form>}
  </dialog>;
}
