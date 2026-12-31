import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { href } from '../app/routes';
import { useView } from '../backend/context';
import type { ModelChoice, ModelDetails, NativeConnections } from '../domain/generated';
import { displayName, knownEffort, providerName } from '../domain/native';
import { useT } from '../i18n';
import { Icon, IconButton } from './ui';
import './model-picker.css';

type Props = {
  catalog?: NativeConnections;
  session?: { project?: string; saved: ModelChoice };
  selection?: ModelChoice;
  disabled: boolean;
  fallback: string;
  onChange: (choice?: ModelChoice, connect?: boolean) => void;
};

function Effort({ profile, index, onChange, compact }: {
  profile: ModelDetails; index:number; onChange:Props['onChange']; compact?:boolean;
}) {
  const t = useT();
  const hint = useId();
  const options = profile.efforts;
  const value = options[index];
  if (!value || !knownEffort(value) || options.length < 2) return null;
  const level = t(`home.levels.${value}`);
  const max = options.length - 1;
  function change(position:number) {
    const effort = options[position];
    if (effort && position !== index) onChange({model:profile.name,effort});
  }
  return <div className="model-effort">
    {!compact && <div className="model-header">{t('home.effort')}<strong>{level}</strong></div>}
    <span className={compact ? 'model-note' : 'sr'} id={hint}>{t(`home.hints.${value}`)}</span>
    <div className="effort-controls">
      <div className="effort-track" style={{ '--fill': (index / max * 100) + '%' } as CSSProperties}>
        <div className="effort-ticks" aria-hidden="true">
          {options.map(option => <i key={option}/>)}
        </div>
        {index > 0 && <span className="effort-flow" aria-hidden="true"/>}
        <input type="range" min={0} max={max} step={1} value={index}
          aria-label={t('home.effort')} aria-valuetext={level} aria-describedby={hint}
          onChange={event => change(event.target.valueAsNumber)}/>
      </div>
      <button type="button" className="effort-max" aria-label={t('home.maximum')} title={t('home.maximum')}
        aria-pressed={index === max} onClick={() => change(max)}>
        <Icon name="infinity" size={18}/>
      </button>
    </div>
    {!compact && <div className="effort-labels" aria-hidden="true">
      {options.map(option => <span key={option}>{knownEffort(option) ? t(`home.levels.${option}`) : option}</span>)}
    </div>}
  </div>;
}

export function ModelPicker({ catalog: home, selection, disabled, fallback, onChange, session }: Props) {
  const t = useT();
  const id = useId();
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef(false);
  const [page, show] = useState<'effort' | 'models'>();
  const open = !!page && !disabled;
  const [focused, focus] = useState<string>();
  // Opening a conversation only needs its saved choice. Fetch the project catalog on demand.
  const { snapshot, error } = useView('nativeConnections',
    open && session?.project ? { project: session.project } : undefined);
  const catalog = session ? snapshot?.data : home;
  const destination = catalog?.profiles.find(p => p.name === session?.saved.model)?.destination;
  // Group only the two supported cloud destinations. Never silently replace a
  // legacy preference or use a previous preview as authority for a new draft.
  const models = (['openai','deepseek'] as const).flatMap(provider => {
    const row = catalog?.providers.find(item => item.provider === provider);
    if (session && (provider !== destination || !row?.configured || catalog?.project !== session.project)) return [];
    return row && catalog ? catalog.profiles.filter(p => p.destination === provider).map((profile,i) => ({
      row, profile, first:i === 0,
    })) : [];
  });
  const current = models.find(item => item.profile.name === selection?.model)?.profile;
  const position = selection ? current?.efforts.indexOf(selection.effort) ?? -1 : -1;
  const display = session || current ? selection : undefined;
  const effort = session || position >= 0 ? display?.effort : undefined;
  const level = effort && knownEffort(effort) ? t(`home.levels.${effort}`) : '';
  const name = display ? displayName(display.model) : t('home.chooseModel');
  const label = t('home.picker') + ' · ' + name + (level ? ' ' + level : '');
  const scope = session ? (disabled ? 'session.modelLocked' : 'session.nextModel') : 'home.sessionOnly';
  const ready = !!catalog && models.length > 0 && (!session || position >= 0);

  useLayoutEffect(() => {
    if (!disabled && returnFocus.current) {
      returnFocus.current = false;
      trigger.current?.focus({preventScroll:true});
    }
    if (disabled) { show(undefined); return; }
    if (!page || !ready) return;
    const target = page === 'models' ? '[role=radio][tabindex="0"]' : 'input[type=range]';
    root.current?.querySelector<HTMLElement>(target)?.focus();
  }, [page, disabled, ready]);
  useEffect(() => {
    if (!open) return;
    function outside(event: Event) {
      if (!root.current?.contains(event.target as Node)) show(undefined);
    }
    document.addEventListener('pointerdown', outside);
    document.addEventListener('focusin', outside);
    return () => {
      document.removeEventListener('pointerdown', outside);
      document.removeEventListener('focusin', outside);
    };
  }, [open]);
  if (!session && !ready) {
    return <span className="home-model clip" title={fallback} role="status">{fallback}</span>;
  }

  function choose({profile,row}:typeof models[number]) {
    const next = effort && profile.efforts.includes(effort) ? effort : profile.defaultEffort;
    if (!profile.efforts.includes(next)) return;
    if (!row.configured) {
      if (!row.next) return;
      returnFocus.current = true;
      show(undefined);
    }
    onChange({model:profile.name,effort:next}, !row.configured);
    if (session) show('effort');
  }
  return <div className="model-control" ref={root} onKeyDown={event => {
    if (event.key !== 'Escape' || !open || event.nativeEvent.isComposing) return;
    event.stopPropagation();
    event.preventDefault();
    if (session && page === 'models') { show('effort'); return; }
    show(undefined);
    trigger.current?.focus();
  }}>
    <button type="button" className="home-model" ref={trigger} disabled={disabled}
      title={label + ' · ' + t(scope)} aria-label={label}
      aria-haspopup="dialog" aria-expanded={open} aria-controls={open ? id : undefined}
      onClick={() => {
        focus(current?.name ?? models[0]?.profile.name);
        show(open ? undefined : session ? 'effort' : 'models');
      }}>
      {!session && <Icon name="cpu" size={17}/>}
      <span className="clip">{name}</span>{!session && <Icon name="down" size={13}/>}
      {level && <strong>{!session && <Icon name="effort" size={16}/>}{' '}{level}</strong>}
    </button>
    {open && <div className="model-popover" role="dialog" id={id} aria-label={t('home.picker')}>
      {!ready && <p className="model-note" role="status">
        {error ? t('common.failed') : catalog ? t('session.modelUnavailable') : t('common.loading')}
      </p>}
      {ready && session && page === 'effort' && <>
        <div className="model-header">
          <Icon name="bolt" size={16}/>
          <strong>{level}</strong>
          <IconButton icon="reload" size={16} label={t('session.resetModel')} onClick={() => onChange()}/>
        </div>
        <button type="button" className="model-name" title={name} aria-label={t('home.chooseModel') + ' · ' + name}
          onClick={() => { focus(current?.name); show('models'); }}>
          <span className="clip">{name}</span><Icon name="right" size={12}/>
        </button>
      </>}
      {ready && page === 'models' && <>
        {session ? <div className="model-header">
          <IconButton icon="back" label={t('home.effort')} onClick={() => show('effort')}/>
          {t('home.chooseModel')}
        </div> : <div className="model-caption">{t('native.chatModel')}</div>}
        <div className="model-list" role="radiogroup" aria-label={t('home.chooseModel')}>
          {models.map((item,i) => {
            const {profile,row,first} = item;
            const selected = profile === current;
            const missing = !row.configured;
            const status = row.next ? t('native.needsSetup') : t('native.cannotRead');
            return <button type="button" role="radio" key={profile.name} data-model={profile.name}
              data-group={first ? row.provider : undefined} aria-checked={selected}
              aria-disabled={missing && !row.next || undefined}
              aria-label={displayName(profile.name)}
              aria-describedby={missing ? id + '-status-' + i : undefined}
              title={providerName[row.provider] + ' · ' + profile.name}
              tabIndex={profile.name === focused ? 0 : -1} onFocus={() => focus(profile.name)}
              onClick={() => choose(item)}
              onKeyDown={event => {
                const step = ['ArrowDown', 'ArrowRight'].includes(event.key) ? 1 :
                  ['ArrowUp', 'ArrowLeft'].includes(event.key) ? -1 : 0;
                const next = event.key === 'Home' ? 0 : event.key === 'End' ? models.length - 1 :
                  step ? (i + step + models.length) % models.length : undefined;
                if (next === undefined) return;
                // Browsing the list never initiates a provider grant or import.
                event.preventDefault();
                event.currentTarget.parentElement?.querySelectorAll('button')[next]?.focus();
              }}>
              <Icon name={row.provider === 'deepseek' ? 'depth' : 'cloud'} size={16}/>
              <span className={session ? 'clip' : undefined}>{displayName(profile.name)}</span>
              {missing && <span className="model-missing" id={id + '-status-' + i}>{status}</span>}
              {selected && <Icon name="check" size={17} width={2.3}/>}
            </button>;
          })}
        </div>
      </>}
      {current && (!session || page === 'effort') &&
        <Effort profile={current} index={position} onChange={onChange} compact={!!session}/>}
      {!session && current?.destination === 'deepseek' && <p className="model-note">{t('settings.deepseekScope')}</p>}
      {!session && catalog && <div className="model-actions">
        <button type="button" onClick={() => onChange()}><Icon name="reload" size={16}/>{t('home.resetModel')}</button>
        <a href={href('/settings/model',{project:catalog.project})}><Icon name="gear" size={16}/>{t('native.manageModels')}</a>
      </div>}
    </div>}
  </div>;
}
