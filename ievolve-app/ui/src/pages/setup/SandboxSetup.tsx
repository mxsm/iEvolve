import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { href, type Route } from '../../app/routes';
import { useBackend } from '../../backend/context';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Button, Icon, Mark } from '../../components/ui';
import type { Missing, Onboarding, Project, SharedPreferences } from '../../domain/generated';
import { useT } from '../../i18n';
import { actionProblem, ProjectReview } from '../native/Connections';
import './setup.css';

export function SetupHeading({ ready, checking, explanation, title }: { ready: boolean; checking?: boolean; explanation: string; title?:string }) {
  const t = useT();
  return <header className="setup-heading">
    <span className="setup-signal" data-state={checking ? 'checking' : ready ? 'ready' : 'unavailable'}>
      <Icon name={checking ? 'shield' : ready ? 'shieldok' : 'warn'} size={32} width={1.65}/>
    </span>
    <div>
      <h1 aria-live="polite">{title ?? t(checking ? 'setup.checking' : ready ? 'setup.ready' : 'setup.unavailable')}</h1>
      <p className="mute">{explanation}</p>
    </div>
    <LanguageSelector compact/>
  </header>;
}

type Check = { operation: string; passed: boolean; detail: string; target?: string; outcome?: string };
const checkIcons = ['desk', 'key', 'globe', 'folder'] as const;

export function SetupChecks({ label, ready, checks }: { label: string; ready: boolean; checks: Check[] }) {
  const t = useT();
  return <section className="setup-report">
    <header>
      <h2>{label}</h2>
      <span className="small mute">{t('panel.passed', { passed: checks.filter(check => check.passed).length, total: checks.length })}</span>
    </header>
    <ul className="setup-checks" aria-label={label} data-ready={ready}>
      {checks.map((check, index) => <li key={index} data-outcome={check.outcome} data-passed={check.passed}>
        <Icon name={checkIcons[index] ?? 'shield'} size={18}/>
        <span>{check.operation}</span>
        {check.target && <span className="check-target small mute">{check.target}</span>}
        <span className="check-result">
          <Mark kind={check.passed ? 'ok' : 'bad'} size={18}/>
          <span>{check.detail}</span>
          {check.outcome && <span className="sr">{t(check.passed ? 'setup.expected' : 'setup.unexpected')}</span>}
        </span>
      </li>)}
    </ul>
  </section>;
}

const fixes = {
  wsl: ['missingWsl', 'wsl --list --verbose', 'wsl --install -d Ubuntu', 'wsl --set-version <distribution> 2'],
  python: ['missingPython', 'wsl -- sudo apt-get install python3'],
  bubblewrap: ['missingBubblewrap', 'wsl -- sudo apt-get install bubblewrap'],
  inconclusive: ['incomplete'],
} as const;

function Instructions({ missing }: { missing: Missing }) {
  const t = useT();
  const [message, ...commands] = fixes[missing];
  return <div className="setup-instructions">
    <p>{t(`setup.${message}`)}</p>
    {!!commands.length && <p className="mute small">{t('setup.manual')}</p>}
    {!!commands.length && <div className="setup-commands">{commands.map(command => <code key={command}>{command}</code>)}</div>}
  </div>;
}

type Props = {prefs:SharedPreferences; projects:Project[]; route:Route; enabled:(id:string) => void};

export function SandboxSetup({prefs, projects, route, enabled}: Props) {
  const t = useT();
  const backend = useBackend();
  const current = route.project ? projects.find(p => p.id === route.project) : projects[0];
  const project = current?.id;
  const fromDraft = route.source === 'draft';
  const setDefault = route.source === 'defaults';
  const checked = prefs.values.startup === 'checked';
  const destination = route.source === 'project' ? '/settings/project' :
    setDefault || route.source === 'advanced' ? '/settings/model' : '/';
  const back = href(destination, project ? {project} : {});
  const [report, update] = useState<Onboarding>();
  const [checking, inspect] = useState(true);
  const [reviewing, review] = useState(false);
  const [problem, show] = useState('');
  const active = useRef(false);
  const started = useRef(false);
  const running = useRef(false);
  useLayoutEffect(() => {
    active.current = true;
    return () => { active.current = false; };
  }, []);

  async function check() {
    if (running.current) return;
    running.current = true;
    inspect(true);
    update(undefined);
    show('');
    try {
      const result = await backend.act({type:'inspectSandbox'});
      if (!active.current) return;
      if (result.kind !== 'done') { show(actionProblem(t,result)); return; }
      // Read the result of this attempt. Never flash a previous success on retry.
      const {data} = await backend.load('onboarding',{});
      if (active.current) update(data);
    } catch {
      if (active.current) show(t('setup.failed'));
    } finally {
      running.current = false;
      if (active.current) inspect(false);
    }
  }
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void check();
  }, []);

  const checks = report?.checks?.length === 4 && !report.missing ? report.checks : null;
  const passed = !!checks && checks.every(result => result === true);
  const labels = ['desktop','ssh','network','edit'] as const;
  const intent = t(setDefault ? 'native.sandboxDefaults' : fromDraft ? 'native.sandboxDraft' : 'native.sandboxUnchanged');

  async function finish(readOnly:boolean) {
    if (reviewing || (!readOnly && (running.current || !passed || !project))) return;
    if (readOnly && !checked) { location.hash = back; return; }
    if (running.current) return;
    running.current = true;
    review(true);
    show('');
    try {
      const result = await backend.act({type:'finishSetup',readOnly,revision:prefs.revision,project:project ?? null,
        ...(!readOnly && setDefault ? {setDefault:true} : {})});
      if (!active.current) return;
      if (result.kind === 'done') {
        if (!readOnly && fromDraft && project) enabled(project);
        location.hash = back;
      } else if (result.kind === 'refused' && result.reason.code === 'approval_declined') {
        show(t('native.sandboxDeclined'));
      } else show(actionProblem(t,result));
    } catch {
      if (active.current) show(t('setup.failed'));
    } finally {
      running.current = false;
      if (active.current) review(false);
    }
  }

  return <main className="setup sandbox-setup scroll" data-ready data-setup>
    <div className="setup-body">
      <SetupHeading checking={checking} ready={passed} explanation={t('setup.temporary')}
        title={t(checking ? 'setup.checking' : passed ? 'native.sandboxSuccess' : 'native.sandboxFailed')}/>
      {checks ? <SetupChecks label={t('setup.evidence')} ready={passed} checks={labels.map((label,index) => ({
        operation:t(`setup.${label}`), passed:checks[index] === true,
        detail:t(!checks[index] ? 'setup.unexpected' : index === 3 ? 'setup.allowedEdit' : 'setup.blockedAccess'),
      }))}/> : !checking && <Instructions missing={report?.missing ?? 'inconclusive'}/>}
      {!checking && <div className="sandbox-intent">
        {current && <strong><Icon name="folder" size={17}/>{current.name}</strong>}
        <p className="mute">{!passed ? t('native.sandboxCheckFailed') : !project ? t('native.sandboxNoProject') :
          checked ? t('native.sandboxActive') : intent + ' ' + t('native.askNote')}</p>
        {!project && <a href={href('/setup')}>{t('setup.chooseFolder')}</a>}
      </div>}
      {problem && <p role="alert">{problem}</p>}
      {project && reviewing && <ProjectReview project={project} busy/>}
      <footer>
        <Button disabled={checking || reviewing} onClick={() => void check()}><Icon name="reload" size={16}/>{t('setup.retry')}</Button>
        <Button data-setup-read disabled={reviewing || (checked && checking)} onClick={() => void finish(true)}>
          {t(checked ? 'native.sandboxAllRead' : 'native.sandboxStay')}
        </Button>
        {checked && passed ? <a href={back}>{t('native.sandboxBack')}</a> :
          <Button data-enable-sandbox variant="primary" disabled={!project || !passed || reviewing}
            onClick={() => void finish(false)}>{t('native.sandboxReview')}<Icon name="arrow" size={16}/></Button>}
      </footer>
    </div>
  </main>;
}
