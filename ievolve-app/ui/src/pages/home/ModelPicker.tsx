import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { href } from '../../app/routes';
import { Icon } from '../../components/ui';
import type { ModelChoice, ModelDetails, NativeConnections } from '../../domain/generated';
import { displayName, knownEffort, providerName } from '../../domain/native';
import { useT } from '../../i18n';
import './model-picker.css';

type Props = {
  catalog?: NativeConnections;
  selection?: ModelChoice;
  disabled: boolean;
  fallback: string;
  onChange: (choice?: ModelChoice, connect?: boolean) => void;
};

function Effort({ profile, index, onChange }: {
  profile: ModelDetails; index:number; onChange:Props['onChange'];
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
    <div className="model-header">{t('home.effort')}<strong>{level}</strong></div>
    <span className="sr" id={hint}>{t(`home.hints.${value}`)}</span>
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
    <div className="effort-labels" aria-hidden="true">
      {options.map(option => <span key={option}>{knownEffort(option) ? t(`home.levels.${option}`) : option}</span>)}
    </div>
  </div>;
}

export function ModelPicker({ catalog, selection, disabled, fallback, onChange }: Props) {
  const t = useT();
  const id = useId();
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef(false);
  const [open, show] = useState(false);
  const [focused, focus] = useState<string>();
  // Group only the two supported cloud destinations. Never silently replace a
  // legacy preference or use a previous preview as authority for a new draft.
  const models = (['openai','deepseek'] as const).flatMap(provider => {
    const row = catalog?.providers.find(item => item.provider === provider);
    return row && catalog ? catalog.profiles.filter(p => p.destination === provider).map((profile,i) => ({
      row, profile, first:i === 0,
    })) : [];
  });
  const current = models.find(item => item.profile.name === selection?.model)?.profile;
  const position = selection ? current?.efforts.indexOf(selection.effort) ?? -1 : -1;
  const effort = position >= 0 ? selection?.effort : undefined;
  const level = effort && knownEffort(effort) ? t(`home.levels.${effort}`) : '';
  const name = current ? displayName(current.name) : t('home.chooseModel');
  const label = t('home.picker') + ' · ' + name + (level ? ' ' + level : '');

  useLayoutEffect(() => {
    if (!disabled && returnFocus.current) {
      returnFocus.current = false;
      trigger.current?.focus({preventScroll:true});
    }
    if (!open) return;
    if (disabled) { show(false); return; }
    root.current?.querySelector<HTMLElement>('[role=radio][tabindex="0"]')?.focus();
  }, [open, disabled]);
  useEffect(() => {
    if (!open) return;
    function outside(event: Event) {
      if (!root.current?.contains(event.target as Node)) show(false);
    }
    document.addEventListener('pointerdown', outside);
    document.addEventListener('focusin', outside);
    return () => {
      document.removeEventListener('pointerdown', outside);
      document.removeEventListener('focusin', outside);
    };
  }, [open]);
  if (!models.length || !catalog) {
    return <span className="home-model clip" title={fallback} role="status">{fallback}</span>;
  }

  function choose({profile,row}:typeof models[number]) {
    const next = effort && profile.efforts.includes(effort) ? effort : profile.defaultEffort;
    if (!profile.efforts.includes(next)) return;
    if (!row.configured) {
      if (!row.next) return;
      returnFocus.current = true;
      show(false);
    }
    onChange({model:profile.name,effort:next}, !row.configured);
  }
  return <div className="model-control" ref={root} onKeyDown={event => {
    if (event.key !== 'Escape' || !open || event.nativeEvent.isComposing) return;
    event.stopPropagation();
    event.preventDefault();
    show(false);
    trigger.current?.focus();
  }}>
    <button type="button" className="home-model" ref={trigger} disabled={disabled}
      title={label + ' · ' + t('home.sessionOnly')} aria-label={label}
      aria-haspopup="dialog" aria-expanded={open} aria-controls={open ? id : undefined}
      onClick={() => { focus(current?.name ?? models[0]?.profile.name); show(!open); }}>
      <span className="clip">{name}</span>{level && <strong>{level}</strong>}
    </button>
    {open && <div className="model-popover" role="dialog" id={id} aria-label={t('home.picker')}>
      <div className="model-caption">{t('native.chatModel')}</div>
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
            <span>{displayName(profile.name)}</span>
            {missing && <span className="model-missing" id={id + '-status-' + i}>{status}</span>}
            {selected && <Icon name="check" size={17} width={2.3}/>}
          </button>;
        })}
      </div>
      {current && <Effort profile={current} index={position} onChange={onChange}/>}
      {current?.destination === 'deepseek' && <p className="model-note">{t('settings.deepseekScope')}</p>}
      <div className="model-actions">
        <button type="button" onClick={() => onChange()}><Icon name="reload" size={16}/>{t('home.resetModel')}</button>
        <a href={href('/settings/model',{project:catalog.project})}><Icon name="gear" size={16}/>{t('native.manageModels')}</a>
      </div>
    </div>}
  </div>;
}
