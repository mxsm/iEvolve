import { useId } from 'react';
import { Icon, Menu } from '../../components/ui';
import type { GrantMode } from '../../domain/generated';
import { useT } from '../../i18n';

type Mode = Exclude<GrantMode,'auto'>;

export function DraftPermissions({mode,disabled,locked,filesOnly,choose}:{
  mode:GrantMode; disabled:boolean; locked:boolean; filesOnly?:boolean; choose:(value:Mode) => void;
}) {
  const t = useT();
  const id = useId();
  const entries = [
    {key:'read', name:t('home.read'), note:t('native.readNote'), icon:'eye'},
    {key:'each', name:t(filesOnly ? 'native.fileReview' : 'native.ask'), note:t(filesOnly ? 'native.fileReviewReason' : 'native.askNote'), icon:'shield'},
  ] as const;
  const selected = mode === 'each' ? entries[1] : entries[0];
  return <Menu align="right" disabled={disabled} className="tool-btn draft-permission"
    label={t('home.grant',{name:selected.name})}
    trigger={<><Icon name={selected.icon} size={17}/><span className="home-grant">{selected.name}</span><Icon name="down" size={13}/></>}>
    {close => <>
      <p className="permission-title small mute">{t('native.permissionsTitle')}</p>
      {entries.map(({key,name,note,icon}) => <button key={key} type="button" role="menuitemradio" aria-checked={mode === key}
        aria-label={name} aria-describedby={id + key} onClick={() => { close(); choose(key); }}>
        <Icon name={icon} size={17}/>
        <span className="grow">{name}
          <small id={id + key}>{note}{locked && key === 'each' && ' ' + t('native.firstCheck')}</small>
        </span>
        {mode === key && <Icon name="check" size={17} width={2.3}/>}
      </button>)}
    </>}
  </Menu>;
}
