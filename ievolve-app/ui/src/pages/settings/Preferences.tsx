import { useRef, useState, type ReactNode } from 'react';
import { useBackend } from '../../backend/context';
import type { Result } from '../../backend/contract';
import { Icon, SelectValue } from '../../components/ui';
import type { IconName } from '../../components/icon-paths';
import type { SharedPreferences, UserPreferences } from '../../domain/generated';
import { useT } from '../../i18n';
import { actionProblem } from '../native/Connections';
import './preferences.css';
import './pickers.css';
import './personal.css';

export function PageHeading({ title, detail, badge, notice, platform, control }: {
  title: string; detail?: string; badge?: string; notice?: ReactNode; platform?: string; control?: ReactNode;
}) {
  const t = useT();
  return <header className="pref-heading">
    <div className="pref-title">
      <h1>{title}</h1>
      {notice}
      {control ?? <span className="pref-device"><Icon name={badge ? 'folder' : 'desk'} size={16}/>
        <bdi className="clip">{badge || platform || t('settings.onDevice')}</bdi>
      </span>}
    </div>
    {detail && <p>{detail}</p>}
  </header>;
}

export function PreferencesSection({ heading, scope, children }: {
  heading: string; scope?: ReactNode; children: ReactNode;
}) {
  return <section className="pref-section" aria-label={heading}>
    <header><h2>{heading}</h2>{scope}</header>
    <div className="pref-list">{children}</div>
  </section>;
}

export function SelectField({ title, icon, disabled, value, change, children, note }: {
  title: string; icon: IconName; note?: string; disabled?: boolean; value: string; change: (value:string) => void; children: ReactNode;
}) {
  return <label className="pref-row">
    <Icon name={icon}/><span>{title}{note && <small>{note}</small>}</span>
    <span className="pref-select">
      <select aria-label={title} disabled={disabled} value={value} onChange={event => change(event.target.value)}>
        <SelectValue/>
        {children}
      </select>
      <Icon name="down" size={15}/>
    </span>
  </label>;
}

export function Toggle({ title, icon, value, disabled, change, note }: {
  title: string; icon: IconName; note?: string; value: boolean; disabled: boolean; change: (value:boolean) => void;
}) {
  return <label className="pref-row">
    <Icon name={icon}/><span>{title}{note && <small>{note}</small>}</span>
    <input type="checkbox" aria-label={title} className="pref-toggle" checked={value} disabled={disabled}
      onChange={event => change(event.target.checked)}/>
  </label>;
}

export function Disclosure({ title, icon, note, children, status }: {
  title: string; icon: IconName; note?: string; children: ReactNode; status?: ReactNode;
}) {
  return <details className="pref-expand">
    <summary className="pref-row"><Icon name={icon}/><span>{title}{note && <small>{note}</small>}</span>
      <span className="pref-end">{status}<Icon name="right" size={16}/></span>
    </summary>
    <div className="pref-expanded">{children}</div>
  </details>;
}

// Always patch the revision the user saw. A stale result invalidates the host
// view in RuntimeBackend and is never retried with someone else's changes.
export function usePreferences(prefs: SharedPreferences) {
  const t = useT();
  const backend = useBackend();
  const lock = useRef(false);
  const [saving, setSaving] = useState(false);
  const [response, report] = useState<Result>();
  async function save(patch: Partial<UserPreferences>): Promise<Result> {
    if (lock.current) return {kind:'stale'};
    lock.current = true;
    setSaving(true);
    try {
      const result = await backend.act({type:'configure', revision:prefs.revision, values:{...prefs.values,...patch}});
      report(result);
      return result;
    } catch {
      const failed = {kind:'refused',reason:{code:'runtime_unavailable',details:{}}} as const;
      report(failed);
      return failed;
    } finally { lock.current = false; setSaving(false); }
  }
  const notice = saving || response?.kind === 'done'
    ? <span className="pref-saved small" role="status">{t(saving ? 'native.saving' : 'native.saved')}</span>
    : response && <p className="pref-error small" role="alert">{actionProblem(t, response)}</p>;
  return { saving, save, notice };
}
