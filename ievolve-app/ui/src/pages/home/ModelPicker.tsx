import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { Icon, IconButton } from '../../components/ui';
import type { ModelChoice, ModelDetails, Preflight } from '../../domain/generated';
import { useT } from '../../i18n';
import './model-picker.css';

type Props = {
  preview?: Preflight;
  choice?: ModelChoice;
  disabled: boolean;
  fallback: string;
  onChange: (choice?: ModelChoice) => void;
};

function displayName(id: string) {
  return id.replace(/^gpt-([\d.]+)-([a-z])/, (_, version, first) => 'GPT-' + version + ' ' + first.toUpperCase());
}

function knownEffort(value: string) {
  return value === 'none' || value === 'low' || value === 'medium' ||
    value === 'high' || value === 'xhigh' || value === 'max';
}

export function ModelPicker({ preview, choice, disabled, fallback, onChange }: Props) {
  const t = useT();
  const id = useId();
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const [page, show] = useState<'effort' | 'models'>();
  // Keep the controls mounted while preflight refreshes. Only Home owns the
  // current review revision and can authorize a submission.
  const [last, remember] = useState<Pick<Preflight, 'profiles' | 'model' | 'effort'>>();
  useEffect(() => {
    if (preview?.profiles) remember({ profiles: preview.profiles, model: preview.model, effort: preview.effort });
  }, [preview]);
  const source = preview ?? last;
  const profiles = source?.profiles ?? [];
  const model = choice?.model ?? source?.model;
  const effort = choice?.effort ?? source?.effort;
  const current = profiles.find(p => p.name === model);
  const index = effort ? current?.efforts.indexOf(effort) ?? -1 : -1;
  const fixed = current?.efforts.length === 1;

  useLayoutEffect(() => {
    if (!page) return;
    const selector = page === 'models' ? '[role=radio][aria-checked=true]' : fixed ? '.model-name' : 'input';
    root.current?.querySelector<HTMLElement>(selector)?.focus({ preventScroll: true });
  }, [page, fixed]);
  useEffect(() => {
    if (!page) return;
    function outside(event: Event) {
      if (!root.current?.contains(event.target as Node)) show(undefined);
    }
    document.addEventListener('pointerdown', outside);
    document.addEventListener('focusin', outside);
    return () => {
      document.removeEventListener('pointerdown', outside);
      document.removeEventListener('focusin', outside);
    };
  }, [page]);
  if (!current || !effort || index < 0) {
    return <span className="home-model clip" title={fallback} role="status">{fallback}</span>;
  }
  const local = current.destination === 'local';
  const level = knownEffort(effort) ? t(`home.levels.${effort}`) : effort;
  const name = displayName(current.name);
  const shortName = name.split(' ')[0] ?? name;
  const label = t('home.picker') + ' · ' + name + ' ' + (fixed ? t('home.localModel') : level);
  const max = current.efforts.length - 1;
  function choose(profile: ModelDetails) {
    const options = profile.efforts;
    const next = options.find(value => value === effort) ?? options.find(value => value === 'medium') ?? options[0];
    if (next) onChange({ model: profile.name, effort: next });
  }
  return <div className="model-control" data-local={local || undefined} ref={root} onKeyDown={event => {
    if (event.key !== 'Escape' || !page || event.nativeEvent.isComposing) return;
    event.stopPropagation();
    event.preventDefault();
    if (page === 'models') show('effort');
    else { show(undefined); trigger.current?.focus(); }
  }}>
    <button type="button" className="home-model" ref={trigger} disabled={disabled}
      title={label + ' · ' + t('home.sessionOnly')}
      aria-haspopup="dialog" aria-expanded={!!page} aria-controls={page ? id : undefined}
      onClick={() => show(page ? undefined : 'effort')}>
      <span className="sr">{t('home.picker')} · </span>
      <Icon name={local ? 'cpu' : 'bolt'} size={15}/>
      <span className="clip">{shortName}<span className="model-suffix">{name.slice(shortName.length)}</span></span>{' '}
      {!fixed && <strong>{level}</strong>}
    </button>
    {page && <div className="model-popover" role="dialog" id={id} aria-label={t('home.picker')}>
      {page === 'models' ? <>
        <div className="model-header">
          <IconButton icon="back" label={t('home.backToEffort')} small onClick={() => show('effort')}/>
          <strong>{t('home.chooseModel')}</strong>
        </div>
        <div className="model-list" role="radiogroup" aria-label={t('home.chooseModel')}>
          {profiles.map((profile, i) => <button type="button" role="radio" key={profile.name}
            aria-checked={profile === current} tabIndex={profile === current ? 0 : -1} aria-label={profile.name}
            onClick={() => { choose(profile); show('effort'); }}
            onKeyDown={event => {
              const step = ['ArrowDown', 'ArrowRight'].includes(event.key) ? 1 :
                ['ArrowUp', 'ArrowLeft'].includes(event.key) ? -1 : 0;
              if (!step) return;
              event.preventDefault();
              const next = (i + step + profiles.length) % profiles.length;
              choose(profiles[next]!);
              event.currentTarget.parentElement?.querySelectorAll('button')[next]?.focus();
            }}>
            <Icon name={profile.destination === 'local' ? 'cpu' : 'cloud'} size={16}/>
            <span className="clip">{displayName(profile.name)}</span>
            {profile === current && <Icon name="check" size={17} width={2.3}/>}
          </button>)}
        </div>
        <p className="model-note">{t('home.sessionOnly')}</p>
      </> : <>
        <div className="model-header">
          <Icon name={local ? 'cpu' : 'bolt'} size={17}/>
          <strong>{fixed ? t('home.localModel') : level}</strong>
          <IconButton small icon="reload" size={16} label={t('home.resetModel')} onClick={() => onChange()}/>
        </div>
        <button type="button" className="model-name" aria-label={t('home.chooseModel') + ' · ' + name} title={current.name}
          onClick={() => show('models')}>
          <span className="clip">{name}</span><Icon name="right" size={13}/>
        </button>
        <p className="model-note" id={id + '-hint'}>{fixed ? t('home.fixedEffort') :
          knownEffort(effort) ? t(`home.hints.${effort}`) : effort}</p>
        {current.destination === 'deepseek' && <p className="model-note">{t('settings.deepseekScope')}</p>}
        {!fixed && <div className="effort-controls">
          <div className="effort-track" style={{ '--fill': (index / max * 100) + '%' } as CSSProperties}>
            <div className="effort-ticks" aria-hidden="true">
              {current.efforts.map(value => <i key={value}/>)}
            </div>
            {index > 0 && <span className="effort-flow" aria-hidden="true"/>}
            <input type="range" min={0} max={max} step={1} value={index}
              aria-label={t('home.effort')} aria-valuetext={level} aria-describedby={id + '-hint'}
              onChange={event => onChange({ model: current.name, effort: current.efforts[event.target.valueAsNumber]! })}/>
          </div>
          <button type="button" className="effort-max" aria-label={t('home.maximum')} title={t('home.maximum')}
            aria-pressed={index === max} onClick={() => onChange({ model: current.name, effort: current.efforts[max]! })}>
            <Icon name="infinity" size={16}/>
          </button>
        </div>}
      </>}
    </div>}
  </div>;
}
