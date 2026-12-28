import { useEffect, useRef, useState } from 'react';
import { sendShortcut, useDefaults } from '../../app/shared';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Atom, ChoiceMenu, Icon, IconButton, Mark } from '../../components/ui';
import { TaskProblem } from '../../components/TaskProblem';
import type { ExecutorId, GrantMode, Preflight, Project } from '../../domain/types';
import { refusalText, useT } from '../../i18n';
import './home.css';

/** Static decoration keeps the first frame identical across reloads. */
function Emblem() {
  return <div className="home-emblem" aria-hidden="true">
    <svg viewBox="-360 -100 720 200" fill="none" stroke="var(--sun)">
      {Array.from({ length: 12 }, (_, i) =>
        <ellipse key={i} rx={338 - 10 * i} ry={60 - i * 2.9} transform={`rotate(${5 - i * 1.15})`}
          opacity={0.10 + i * 0.02} strokeWidth={0.65} strokeDasharray={i % 2 ? '3 5' : undefined}/>)}
      {Array.from({ length: 92 }, (_, i) =>
        <circle key={i} cx={Math.sin(i * 27) * (40 + i * 3.2)} cy={Math.cos(i * 17) * (93 - i * 0.7)}
          r={0.6 + (i % 4) * 0.49} fill="var(--sun)" stroke="none" opacity={0.12 + (i % 7) * 0.05}/>)}
    </svg>
    <Atom size={150}/>
  </div>;
}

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
    ['review', t('home.review'), t('home.reviewPrompt')],
    ['bug', t('home.bug'), t('home.bugPrompt')],
    ['task', t('home.task'), t('home.taskPrompt')],
    ['doc', t('home.doc'), t('home.docPrompt')],
  ] as const;
  const backend = useBackend();
  const [draft, setDraft] = useState<string>();
  const [expanded, setExpanded] = useState(scene === 'confirm');
  const defaults = useDefaults();
  const [who, setWho] = useState<ExecutorId>(defaults?.executor ?? 'native');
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
  const { snapshot, error } = useView('home', live ? { project, text: query, mode, who } : { project, text: draft?.trim() });
  const data = live && query !== prompt ? undefined : snapshot?.data;
  const projectName = live ? projects.find(p => p.id === project)?.name : project;
  const choices = live ? { busy, omit, mode, toggle: (id: string) =>
    exclude(ids => ids.includes(id) ? ids.filter(key => key !== id) : [...ids, id]) } : undefined;
  const included = (item: { choice?: string }) => !item.choice || !omit.includes(item.choice);
  const text = draft ?? (scene === 'confirm' ? data?.sample ?? '' : '');
  const carried = data?.carried.filter(included) ?? [];
  const memories = carried.filter(item => item.kind === 'mem').length;
  const packs = carried.length - memories;
  const names = { native: t('home.native'), dsh: 'DSH', codex: 'Codex', pi: 'Pi', all: t('home.multi') };
  const executor = names[who];
  const configured = snapshot?.data.executors;
  const options = configured ?? [{ id: who, reason: undefined }];
  const executorProblem = (id: ExecutorId, reason?: string) =>
    reason ?? (id !== 'native' && mode !== 'each' ? 'executor_review' : undefined);
  const unavailable = executorProblem(who, configured?.find(o => o.id === who)?.reason);
  const grant = modes.find(item => item.key === mode)?.name;

  function change(value: string) {
    setDraft(value);
    setExpanded(Boolean(value.trim()));
    setProblem(undefined);
  }

  async function send() {
    if (!text.trim() || busy || composing.current || error) return;
    if (live && (!data?.revision || unavailable)) return;
    setBusy(true);
    try {
      const selection = data?.revision ? { selection: {
        revision: data.revision,
        omit: omit.filter(key => [...data.carried, ...data.criteria].some(item => item.choice === key)),
      } } : {};
      const result = await backend.act({ type: 'start', text: text.trim(), project, who, mode, ...selection, ...(plan && { plan }) });
      if (result.kind === 'done' && result.session) location.hash = href(`/session/${result.session}`);
      else setProblem(result.kind === 'refused' ? result : 'stale');
    } catch {
      setProblem('failed');
    } finally {
      setBusy(false);
    }
  }

  return <main className="home scroll" data-ready={live && !!data ? true : undefined}>
    <div className={expanded ? 'home-body expanded' : 'home-body'}>
      {!expanded && <Emblem/>}
      <h1>{t(expanded ? 'home.confirm' : 'home.headline')}</h1>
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
          {!live && <IconButton icon="plus" label={t('home.sample')} disabled={!data || busy}
            onClick={() => { if (data) change(text ? text + '\n' + data.sample : data.sample); input.current?.focus(); }}/>}
          {readOnly ? <span className="actions small"><Icon name="lock"/>{t('home.readonly')}</span> : <>
          {live ? <select className="executor-select" aria-label={t('home.executor', { name: executor })}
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
          </select> : <ChoiceMenu label={t('home.executor', { name: executor })} options={executors} value={who} onChange={setWho} placement={expanded ? 'down' : 'up'}
            showValue={<>{who === 'native' ? <Atom size={20}/> : <Icon name="agent" size={16}/>}
              {executor}</>}/>}
          <ChoiceMenu label={t('home.grant', { name: grant })} options={live ? modes.filter(m => m.key !== 'auto') : modes} value={mode}
            onChange={next => { setMode(next); if (live && next === 'read') setWho('native'); }} placement={expanded ? 'down' : 'up'}
            showValue={<><Icon name="shield" size={16}/>{grant}</>}/>
          </>}
          {live && who === 'native' && <label className="actions small"><input type="checkbox" checked={plan} disabled={busy}
            onChange={event => setPlan(event.target.checked)}/>{t('home.task')}</label>}
          <span className="grow"/>
          <IconButton icon="task" label={t('home.showCriteria')} aria-expanded={expanded} onClick={() => setExpanded(!expanded)}/>
          <button className="send" aria-label={t('home.send')} disabled={!text.trim() || busy || !!error || (live && (!data?.revision || !!unavailable))} onClick={send}>
            <Icon name="up" size={20} width={2}/>
          </button>
        </div>
      </div>
      <div className="home-meta small mute">
        {live && unavailable && <span role="alert">{refusalText(t, { code: unavailable, details: {} })}</span>}
        <ChoiceMenu label={t('home.project', { name: projectName })} value={project} options={projects.map(({ name, id }) => ({ key: live && id ? id : name, name }))}
          showValue={<><Icon name="folder" size={16}/>{projectName}</>}
          onChange={name => { location.hash = href('/', { project: name }); }}
          placement={expanded ? 'down' : 'up'}/>
        {live ? <span role="status">{data?.model ?? (!error && t('common.loading'))}</span>
          : <span><Icon name="branch" size={16}/>main</span>}
        <button className="tool-btn" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
          <Mark kind="mem" size={14}/>{t('home.includes', {
            memories: t('home.memories', { count: memories }), packs: t('home.packs', { count: packs }),
          })}<Icon name={expanded ? 'down' : 'right'} size={14}/>
        </button>
      </div>
      {problem && typeof problem !== 'string' && problem.reason.code === 'disk_low'
        ? <TaskProblem problem={{ code: 'disk_low', choices: [] }}/>
        : (problem || error) && <p className="c-bad" role="alert">
        {typeof problem === 'string' ? t(`home.${problem}`) : problem ? refusalText(t, problem.reason) : error}
      </p>}
      {expanded ? data && <Summary data={data} choices={choices}/> :
        <div className="home-shortcuts">
          {suggestions.map(([icon, name, prompt]) =>
            <button key={icon} onClick={() => { change(prompt); input.current?.focus(); }}>
              <Icon name={icon} size={16}/>{name}
            </button>)}
        </div>}
    </div>
  </main>;
}
