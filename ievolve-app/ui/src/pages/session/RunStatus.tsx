import type { ReactNode } from 'react';
import type { SessionView } from '../../backend/contract';
import { Icon, Mark } from '../../components/ui';
import { useT } from '../../i18n';

type Props = {
  session: SessionView;
  onOpen?: (target: string) => void;
  children?: ReactNode;
};

// Render only measured checks. An active worker has no known completion percentage.
export function RunStatus({ session, children, onOpen }: Props) {
  const t = useT();
  const { running, checks, verdict, tabs, runControl } = session;
  const waiting = runControl?.phase === 'paused' || runControl?.phase === 'requested';
  const status = running ? waiting ? 'paused' : 'active' : verdict;
  if (!status) return null;
  const done = status === 'passed';
  const phase = status === 'active'
    ? (session.planning ? 'session.planning' : checks.running ? 'session.verifying' : children ? 'session.inProgress' : 'nav.thinking')
    : status === 'paused' ? runControl?.phase === 'requested' ? 'session.pausing' : 'session.onPause'
    : done ? 'session.verified' : status === 'failed' ? 'session.checkFailed' : 'session.unverified';
  const view = tabs.includes('check') ? 'check' : tabs.includes('diff') ? 'diff' : undefined;
  const trail = !running && status === 'failed' && tabs.includes('term') ? 'term' : view;
  const label = t('session.passed', { passed: checks.passed, total: checks.total });
  return <section className="run-status" data-phase={status} data-live-step={!!children || undefined}>
    <header>
      <h2><span>{t(phase)}</span></h2>
      <span className="run-badge">
        {waiting && running ? <Icon name="pause" size={16}/> :
          <Mark kind={running ? 'now' : done ? 'ok' : status === 'failed' ? 'bad' : 'idle'} size={16}/>}
        {checks.total > 0 ? label : <span className={status === 'active' ? 'sr' : undefined}>{t(running ? 'session.activeTask' : 'session.noChecks')}</span>}
      </span>
    </header>
    {children}
    {checks.total > 0 && <progress max={checks.total} value={checks.passed} aria-label={label}/>}
    {onOpen && (trail || tabs.includes('diff')) && <footer>
      {tabs.includes('diff') && trail !== 'diff' && <button onClick={() => onOpen('diff')}>
        {t('session.openChanges')}<Icon name="right" size={14}/>
      </button>}
      {trail && <button className="btn" onClick={() => onOpen(trail)}>
        {t(trail === 'term' ? 'session.openOutput' : trail === 'diff' ? 'session.openChanges' : 'session.openChecks')}
      </button>}
    </footer>}
  </section>;
}
