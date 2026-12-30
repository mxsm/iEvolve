import { useEffect, useRef, useState } from 'react';
import { Trans } from 'react-i18next';
import { sendShortcut, useDefaults } from '../../app/shared';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Atom, ChoiceMenu, Icon, IconButton, Mark, Menu } from '../../components/ui';
import { WorkspaceActions } from '../../components/WorkspaceActions';
import { TaskProblem } from '../../components/TaskProblem';
import type { ModelChoice } from '../../domain/generated';
import type { ExecutorId, GrantMode, Preflight, Project } from '../../domain/types';
import { refusalText, useT } from '../../i18n';
import { useConnections } from '../native/Connections';
import { HomeEmblem } from './HomeEmblem';
import { ModelPicker } from './ModelPicker';
import './home.css';

type Choices = { omit: string[]; toggle: (key: string) => void; busy: boolean; mode: GrantMode };

function Summary({ data, choices }: { data: Preflight; choices?: Choices }) {
  const t = useT();
  function option(key: string | undefined, label: string) {
    if (!choices || !key) return null;
    return <input type="checkbox" checked={!choices.omit.includes(key)} aria-label={label}
      disabled={choices.busy} onChange={() => choices.toggle(key)}/>;
  }
  return <div className="home-summary" id="home-summary">
    <section>
      <h2 className="h2">{t('home.criteria')}</h2>
      {choices && !data.criteria.length && <p className="mute">{t(choices.mode === 'read' ? 'home.noChecks' : 'approval.noChecks')}</p>}
      <ul>{data.criteria.map(({ mark, name, from, how, choice }, index) =>
        <li key={index}>
          {option(choice, name)}
          {mark === 'folder' ? <Icon name="folder" size={16}/> : <Mark kind={mark}/>}
          <div>{name}<p className="small mute">{from} · {how}</p></div>
        </li>)}</ul>
    </section>
    <section>
      <h2 className="h2">{t('home.carried')}</h2>
      {!data.carried.length && <p className="mute">{t('home.empty')}</p>}
      <ul>{data.carried.map(({ kind, text, note, choice }) =>
        <li key={choice ?? text}>
          {option(choice, text)}
          {kind === 'mem' ? <Mark kind="mem"/> : <Icon name="pack" size={16}/>}
          <div>{text}<p className="small mute">{note}</p></div>
        </li>)}</ul>
    </section>
  </div>;
}

type Props = { readOnly?: boolean; live?: boolean; project: string; projects: Project[]; scene?: string };

export function Home({ readOnly, live, project, projects, scene }: Props) {
  const t = useT();
  const executors = [
    { key: 'native', name: t('home.native') }, { key: 'codex', name: 'Codex' },
    { key: 'dsh', name: 'DSH' }, { key: 'all', name: t('home.multi') },
  ] as const;
  const modes = [
    { key: 'read', name: t('home.read') }, { key: 'each', name: t('home.each') }, { key: 'auto', name: t('home.auto') },
  ] as const;
  const suggestions = [
    ['branch', t('home.review'), t('home.reviewPrompt')],
    ['bug', t('home.bug'), t('home.bugPrompt')],
    ['plan', t('home.task'), t('home.taskPrompt')],
    ['doc', t('home.doc'), t('home.docPrompt')],
  ] as const;
  const backend = useBackend();
  const [draft, setDraft] = useState<string>();
  const [expanded, setExpanded] = useState(scene === 'confirm');
  const defaults = useDefaults();
  const [who, setWho] = useState<ExecutorId>(defaults?.executor ?? 'native');
  const [choice, setChoice] = useState<ModelChoice>();
  const [mode, setMode] = useState<GrantMode>(live ? defaults?.mode ?? 'read' : 'auto');
  const [busy, setBusy] = useState(false);
  const [plan, setPlan] = useState(false);
  const [problem, setProblem] = useState<Refused | 'stale' | 'failed'>();
  const input = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const [omit, exclude] = useState<string[]>([]);
  const [query, setQuery] = useState('');
  const prompt = draft?.trim() ?? '';
  useEffect(() => {
    if (!live) return;
    const timer = setTimeout(() => setQuery(prompt), 150);
    return () => clearTimeout(timer);
  }, [live, prompt]);
  const native = live && who === 'native';
  const override = native && choice ? { modelChoice: choice } : {};
  const { snapshot, error } = useView('home', live ? { project, text: query, mode, who, ...override } : { project, text: draft?.trim() });
  const data = live && query !== prompt ? undefined : snapshot?.data;
  const projectName = live ? projects.find(p => p.id === project)?.name ?? t('nav.project') : project;
  const choices = live ? { busy, omit, mode, toggle: (id: string) =>
    exclude(ids => ids.includes(id) ? ids.filter(key => key !== id) : [...ids, id]) } : undefined;
  const included = (item: { choice?: string }) => !item.choice || !omit.includes(item.choice);
  const text = draft ?? (scene === 'confirm' ? data?.sample ?? '' : '');
  const carried = data?.carried.filter(included) ?? [];
  const memories = carried.filter(item => item.kind === 'mem').length;
  const packs = carried.length - memories;
  const names = { native: t('home.native'), dsh: 'DSH', codex: 'Codex', pi: 'Pi', all: t('home.multi') };
  const executor = names[who];
  const executorIcon = who === 'native' ? <Atom size={19}/> : <Icon name="agent" size={16}/>;
  const configured = snapshot?.data.executors;
  const options = configured ?? [{ id: who, reason: undefined }];
  const executorProblem = (id: ExecutorId, reason?: string) =>
    reason ?? (id !== 'native' && mode !== 'each' ? 'executor_review' : undefined);
  const unavailable = executorProblem(who, configured?.find(o => o.id === who)?.reason);
  const mismatch = native && choice && data && (choice.model !== data.model || choice.effort !== data.effort);
  const connections = useConnections(native ? project : undefined);
  const destination = connections.data?.profiles.find(p => p.name === data?.model)?.destination;
  const connected = !native || connections.data?.providers.some(p => p.provider === destination && p.configured);
  const canSend = !!connected && !!text.trim() && !busy && !error && (!live || (!!data?.revision && !unavailable && !mismatch));
  const grant = modes.find(item => item.key === mode)?.name;

  function change(value: string) {
    setDraft(value);
    setExpanded(Boolean(value.trim()));
    setProblem(undefined);
  }

  async function send() {
    if (!canSend || composing.current) return;
    setBusy(true);
    try {
      const selection = data?.revision ? { selection: {
        revision: data.revision,
        omit: omit.filter(key => [...data.carried, ...data.criteria].some(item => item.choice === key)),
      } } : {};
      const result = await backend.act({ type: 'start', text: text.trim(), project, who, mode, ...override, ...selection, ...(plan && { plan }) });
      if (result.kind === 'done' && result.session) location.hash = href(`/session/${result.session}`);
      else setProblem(result.kind === 'refused' ? result : 'stale');
    } catch {
      setProblem('failed');
    } finally {
      setBusy(false);
    }
  }

  const model = snapshot?.data.model ?? (!error ? t('common.loading') : '');
  const context = t('home.includes', {
    memories: t('home.memories', { count: memories }), packs: t('home.packs', { count: packs }),
  });
  const projectOptions = projects.map(({ name, id }) => ({ key: live && id ? id : name, name }));
  const chooseProject = (name: string) => { location.hash = href('/', { project: name }); };

  return <main className="home scroll" data-ready={live && !!data ? true : undefined}>
    <div className="home-body">
      {expanded ? <div id="home-review" className="home-review scroll">
        <h1>{t('home.confirm')}</h1>
        {data && <Summary data={data} choices={choices}/>}
      </div> : <div className="home-intro">
        <HomeEmblem/>
        <h1>
          <Trans i18nKey="home.headline" components={{
            project: <ChoiceMenu inline placement="down" className="home-target" label={projectName}
              options={projectOptions} value={project} onChange={chooseProject}
              showValue={<span className="clip" title={projectName}>{projectName}</span>}/>,
          }}/>
        </h1>
      </div>}

      <div className="home-composer">
        {native && !connected && (connections.error || (!!data && !!connections.data)) &&
          <a className="tool-btn" href={href('/setup', {project})}><Icon name="cloud"/>{t('native.setup')}</a>}
        {mismatch && <p className="c-bad" role="alert">{t('home.modelMismatch')}</p>}
        {live && unavailable && <p className="c-bad" role="alert">{refusalText(t, { code: unavailable, details: {} })}</p>}
        {problem && typeof problem !== 'string' && problem.reason.code === 'disk_low'
          ? <TaskProblem problem={{ code: 'disk_low', choices: [] }}/>
          : (problem || error) && <p className="c-bad" role="alert">
            {typeof problem === 'string' ? t(`home.${problem}`) : problem ? refusalText(t, problem.reason) : error}
          </p>}
        <div className="home-meta">
          <span title={t('home.local')}><Icon name="desk" size={16}/><span>{t('home.local')}</span></span>
          <div className="home-project">
            <ChoiceMenu label={t('home.project', { name: projectName })} value={project}
              options={projectOptions}
              showValue={<><Icon name="folder" size={16}/><span className="clip" title={projectName}>{projectName}</span></>}
              onChange={chooseProject}/>
          </div>
          <WorkspaceActions home live={live} readOnly={readOnly}/>
          {!live && <span title="main"><Icon name="branch" size={15}/><span>main</span></span>}
          <button className="tool-btn home-context" aria-label={context} title={context}
            aria-expanded={expanded} aria-controls={expanded ? "home-review" : undefined} onClick={() => setExpanded(!expanded)}>
            <Icon name="stack" size={16}/><span>{context}</span><Icon name={expanded ? 'down' : 'right'} size={14}/>
          </button>
        </div>
        <div className="home-box">
          <textarea ref={input} aria-label={t('home.description')} readOnly={busy} value={text}
            placeholder={t(defaults?.modifiedEnter ? 'settings.modifiedHint' : 'home.hint')}
            onChange={event => change(event.target.value)}
            onCompositionStart={() => { composing.current = true; }}
            onCompositionEnd={() => { composing.current = false; }}
            onKeyDown={event => {
              if (event.key !== 'Enter' || !sendShortcut(event, defaults?.modifiedEnter) || composing.current ||
                  event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
              event.preventDefault();
              if (!event.repeat) void send();
            }}/>
          <div className="home-tools">
            <Menu label={t('home.shortcuts')} trigger={<Icon name="plus" size={21}/>} className="icon-btn home-shortcuts">
              {close => <>
                {!live && <button role="menuitem" disabled={!data || busy} onClick={() => {
                  close();
                  if (data) change(text ? text + '\n' + data.sample : data.sample);
                  input.current?.focus();
                }}><Icon name="doc" size={16}/>{t('home.sample')}</button>}
                {suggestions.map(([icon, name, prompt]) =>
                  <button role="menuitem" key={icon} disabled={busy} onClick={() => {
                    close();
                    change(text ? text + '\n' + prompt : prompt);
                    input.current?.focus();
                  }}><Icon name={icon} size={16}/>{name}</button>)}
              </>}
            </Menu>
            {readOnly ? <span className="actions small" title={t('home.readonly')}>
              <Icon name="lock"/><span>{t('home.readonly')}</span><span className="home-read">{t('home.read')}</span>
            </span> :
              <ChoiceMenu label={t('home.grant', { name: grant })} options={live ? modes.filter(m => m.key !== 'auto') : modes} value={mode}
                onChange={next => { setMode(next); if (live && next === 'read') setWho('native'); }}
                showValue={<><Icon name="shield" size={16}/><span className="home-grant">{grant}</span></>}/>}
            {live && who === 'native' && <label className="actions small"><input type="checkbox" checked={plan} disabled={busy}
              onChange={event => setPlan(event.target.checked)}/>{t('home.task')}</label>}
            <div className="home-dispatch">
              {native ? <ModelPicker preview={snapshot?.data} choice={choice} disabled={busy} fallback={model}
                onChange={value => { setChoice(value); setProblem(undefined); }}/> :
                live && <span className="home-model clip" title={model} role="status">{model}</span>}
              {!readOnly && (live ? <div className="home-executor">
                {executorIcon}
                <select className="executor-select" aria-label={t('home.executor', { name: executor })} title={executor}
                  value={who} disabled={busy || !configured} onChange={event => {
                    const choice = configured?.find(o => o.id === event.target.value);
                    if (!choice || executorProblem(choice.id, choice.reason)) return;
                    setWho(choice.id);
                    setPlan(false);
                    setProblem(undefined);
                    exclude([]);
                  }}>
                  {options.map(({ id, reason }) => {
                    const issue = executorProblem(id, reason);
                    return <option key={id} value={id} disabled={!!issue}>
                      {names[id]}{issue && ' · ' + refusalText(t, { code: issue, details: {} })}
                    </option>;
                  })}
                </select>
                <Icon name="down" size={13}/>
              </div> : <ChoiceMenu label={t('home.executor', { name: executor })} options={executors} value={who}
                onChange={setWho} align="right" showValue={<>{executorIcon}<span className="clip">{executor}</span></>}/>)}
              <IconButton icon="plan" size={18} label={t('home.showCriteria')} aria-expanded={expanded} aria-controls={expanded ? "home-review" : undefined} onClick={() => setExpanded(!expanded)}/>
              <button className="send" aria-label={t('home.send')} disabled={!canSend} onClick={send}>
                <Icon name="up" size={20} width={2.5}/>
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  </main>;
}
