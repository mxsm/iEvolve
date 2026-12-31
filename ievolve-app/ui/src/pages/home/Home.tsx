import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Trans } from 'react-i18next';
import { sendShortcut, useDefaults } from '../../app/shared';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { providerName } from '../../domain/native';
import { useDraft, type Drafts } from './drafts';
import { Atom, ChoiceMenu, Icon, IconButton, Mark, Menu } from '../../components/ui';
import { WorkspaceActions } from '../../components/WorkspaceActions';
import { TaskProblem } from '../../components/TaskProblem';
import type { ModelChoice } from '../../domain/generated';
import type { ExecutorId, GrantMode, Preflight, Project } from '../../domain/types';
import { refusalText, useT } from '../../i18n';
import { nextStep, ProjectReview, useConnections } from '../native/Connections';
import { HomeEmblem } from './HomeEmblem';
import { ModelPicker } from '../../components/ModelPicker';
import { DraftPermissions } from './DraftPermissions';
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

type Props = { filesOnly?: boolean; drafts?: Drafts; readOnly?: boolean; live?: boolean; project: string; projects: Project[]; scene?: string };

export function Home({ drafts, filesOnly, readOnly, live, project, projects, scene }: Props) {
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
  const defaults = useDefaults();
  const saved = defaults?.model && defaults.effort ? {model:defaults.model,effort:defaults.effort} : undefined;
  const { draft, update, begin } = useDraft(project, {
    who:defaults?.executor ?? 'native', mode:live ? defaults?.mode ?? 'read' : 'auto',
    plan:false, omit:[], original:saved,
  }, drafts);
  const { omit, problem, plan } = draft;
  const who = (readOnly || filesOnly) && live ? 'native' : draft.who;
  const mode = live ? !readOnly && draft.mode === 'each' ? 'each' : 'read' : draft.mode;
  const native = live && who === 'native';
  const connections = useConnections(native ? project : undefined);
  const busy = !!draft.sending || !!connections.pending;
  const input = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const active = useRef(false);
  const [expanded, setExpanded] = useState(scene === 'confirm' || problem === 'stale');
  useLayoutEffect(() => {
    active.current = true;
    const el = input.current;
    if (el && draft.caret) el.setSelectionRange(...draft.caret);
    return () => { active.current = false; };
  }, [project]);

  // Keep the destination of a draft created before a default change. A reset
  // explicitly adopts the current preference for this draft.
  const previous = draft.original;
  const pinned = previous && (previous.model !== saved?.model || previous.effort !== saved?.effort) ? previous : undefined;
  const choice = draft.choice ?? pinned;
  const override = native && choice ? { modelChoice: choice } : {};
  const prompt = draft.text?.trim() ?? '';
  const request = useMemo(() => ({prompt}), [prompt]);
  const [settled, settle] = useState(request);
  useEffect(() => {
    if (!live || request === settled) return;
    const timer = setTimeout(() => settle(request), 150);
    return () => clearTimeout(timer);
  }, [live, request, settled]);
  // Drop the old query immediately while typing, even on a rapid A → B → A.
  const review = useView('home', !live ? {project,text:draft.text?.trim()} : request === settled
    ? {project,text:prompt,mode,who,...override} : undefined);
  const { snapshot, error } = review;
  const data = live && review.pending ? undefined : snapshot?.data;
  const projectName = live ? projects.find(p => p.id === project)?.name ?? t('nav.project') : project;
  const choices = live ? { busy, omit, mode, toggle: (id: string) =>
    update({omit:omit.includes(id) ? omit.filter(key => key !== id) : [...omit,id]}) } : undefined;
  const included = (item: { choice?: string }) => !item.choice || !omit.includes(item.choice);
  const text = draft.text ?? (scene === 'confirm' ? data?.sample ?? '' : '');
  const carried = data?.carried.filter(included) ?? [];
  const memories = carried.filter(item => item.kind === 'mem').length;
  const packs = carried.length - memories;
  const names = { native: t('home.native'), dsh:'DSH', codex:'Codex', pi:'Pi', all:t('home.multi') };
  const executor = names[who];
  const executorIcon = who === 'native' ? <Atom size={19}/> : <Icon name="agent" size={16}/>;
  const configured = snapshot?.data?.executors;
  const executorProblem = (id: ExecutorId, reason?: string) =>
    reason ?? (id !== 'native' && mode !== 'each' ? 'executor_review' : undefined);
  const unavailable = executorProblem(who, configured?.find(o => o.id === who)?.reason);
  const expected = choice ?? saved;
  const mismatch = native && expected && data && (expected.model !== data.model || expected.effort !== data.effort);
  const catalog = connections.data;
  const target = expected?.model ?? snapshot?.data?.model;
  const profile = catalog?.profiles.find(p => p.name === target);
  const provider = catalog?.providers.find(p => p.provider === profile?.destination);
  const validModel = !native || (provider?.configured && !connections.loading && !connections.error &&
    !!data?.effort && profile?.efforts.includes(data.effort));
  const stale = live && problem === 'stale';
  const canSend = !!validModel && !!text.trim() && !busy && !error && !stale &&
    (!live || (!!data?.revision && !unavailable && !mismatch));
  const grant = modes.find(item => item.key === mode)?.name;

  function change(value: string) {
    update({text:value, problem:stale ? 'stale' : undefined});
    if (!live) setExpanded(Boolean(value.trim()));
  }

  async function selectModel(value?: ModelChoice, connect = false) {
    if (busy) return;
    const desired = value ?? saved;
    const destination = catalog?.profiles.find(p => p.name === desired?.model)?.destination;
    const row = catalog?.providers.find(p => p.provider === destination);
    if (value && row && !row.configured && connect) {
      if (!row.next || !await connections.run(row.provider)) return;
    }
    if (!active.current) return;
    update({choice:value,original:saved,problem:stale ? 'stale' : undefined});
  }

  async function send() {
    if (!canSend || composing.current) return;
    const finish = begin();
    if (!finish) return;
    try {
      const selection = data?.revision ? { selection: {
        revision: data.revision,
        omit: omit.filter(key => [...data.carried, ...data.criteria].some(item => item.choice === key)),
      } } : {};
      const result = await backend.act({type:'start',text:text.trim(),project,who,mode,...override,...selection,
        ...(native && plan ? {plan:true} : {})});
      if (result.kind === 'done' && result.session) {
        if (finish() && active.current) location.hash = href(`/session/${result.session}`);
      } else if (result.kind === 'refused') {
        finish(result);
        if (native) connections.refresh();
      } else {
        finish('stale');
        if (live && active.current) setExpanded(true);
      }
    } catch { finish('failed'); }
  }

  const selection = expected ?? (snapshot?.data?.model && snapshot.data.effort ?
    {model:snapshot.data.model, effort:snapshot.data.effort} : undefined);
  const model = snapshot?.data?.model ?? (!error ? t('common.loading') : '');
  const context = t('home.includes', {
    memories: t('home.memories', { count: memories }), packs: t('home.packs', { count: packs }),
  });
  const projectOptions = projects.map(({ name, id }) => ({ key: live && id ? id : name, name }));
  const chooseProject = (name: string) => { location.hash = href('/', { project: name }); };

  return <main className="home scroll" data-live={live || undefined} data-ready={live && !!data ? true : undefined}>
    <div className="home-body">
      {expanded ? <div id="home-review" className="home-review scroll">
        <h1>{t('home.confirm')}</h1>
        {data ? <Summary data={data} choices={choices}/> : live && <p role="status">{t('native.loadingPreview')}</p>}
        {stale && <button className="tool-btn" disabled={!data?.revision || busy || !!mismatch} onClick={() => update({problem:undefined})}>
          <Icon name="check" size={17}/>{t('native.reviewed')}
        </button>}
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
        {native && connections.pending && <ProjectReview project={project} busy/>}
        {native && connections.notice}
        {native && provider && !provider.configured && provider.next &&
          <button type="button" className="tool-btn home-connect" disabled={busy}
            onClick={() => void connections.run(provider.provider)}>
            <Icon name="cloud" size={17}/>{t('native.draftMissing',{provider:providerName[provider.provider],step:t(nextStep(provider))})}
          </button>}
        {native && provider && !provider.configured && !provider.next && <p role="alert">{t('native.cannotRead')}</p>}
        {native && catalog && target && !profile && <a className="tool-btn" href={href('/settings/model',{project})}>
          <Icon name="cloud"/>{t('native.legacyModel')}</a>}
        {mismatch && <p className="c-bad" role="alert">{t('home.modelMismatch')}</p>}
        {live && unavailable && <p className="c-bad" role="alert">{refusalText(t, { code: unavailable, details: {} })}</p>}
        {problem && typeof problem !== 'string' && problem.reason.code === 'disk_low'
          ? <TaskProblem problem={{ code: 'disk_low', choices: [] }}/>
          : (problem || error) && <p className="c-bad" role="alert">
            {typeof problem === 'string' ? t(`home.${problem}`) : problem ? refusalText(t, problem.reason) : error}
          </p>}
        {!live && <div className="home-meta">
          <span title={t('home.local')}><Icon name="desk" size={16}/><span>{t('home.local')}</span></span>
          <div className="home-project">
            <ChoiceMenu label={t('home.project', { name: projectName })} value={project}
              options={projectOptions}
              showValue={<><Icon name="folder" size={16}/><span className="clip" title={projectName}>{projectName}</span></>}
              onChange={chooseProject}/>
          </div>
          <WorkspaceActions home readOnly={readOnly}/>
          <span title="main"><Icon name="branch" size={15}/><span>main</span></span>
          <button className="tool-btn home-context" aria-label={context} title={context}
            aria-expanded={expanded} aria-controls={expanded ? "home-review" : undefined} onClick={() => setExpanded(!expanded)}>
            <Icon name="stack" size={16}/><span>{context}</span><Icon name={expanded ? 'down' : 'right'} size={14}/>
          </button>
        </div>}
        {live && filesOnly && mode === 'each' && <p className="small mute">{t('native.fileReviewHint')}</p>}
        <div className="home-box">
          <textarea ref={input} aria-label={t('home.description')} readOnly={busy} value={text}
            placeholder={t(defaults?.modifiedEnter ? 'settings.modifiedHint' : 'home.hint')}
            onChange={event => change(event.target.value)}
            onSelect={event => {
              if (live && draft.text !== undefined && !busy) {
                const { selectionStart, selectionEnd } = event.currentTarget;
                if (draft.caret?.[0] !== selectionStart || draft.caret?.[1] !== selectionEnd) {
                  update({caret:[selectionStart,selectionEnd]});
                }
              }
            }}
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
                {native && <button role="menuitemcheckbox" aria-checked={plan} disabled={busy} onClick={() => {
                  update({plan:!plan}); close(); input.current?.focus();
                }}><Icon name="plan" size={16}/><span className="grow">{t('native.plan')}</span>
                  {plan && <Icon name="check" size={15}/>}</button>}
                {live && <button role="menuitem" onClick={() => { close(); setExpanded(!expanded); }}>
                  <Icon name="stack" size={16}/>{t('native.context')}
                </button>}
                {live && !readOnly && !filesOnly && configured && <div role="group" aria-label={t('native.worker')} className="home-workers">
                  <span className="mute small">{t('native.worker')}</span>
                  {configured.map(({id,reason}) => {
                    const issue = executorProblem(id,reason);
                    return <button role="menuitemradio" key={id} aria-checked={id === who} disabled={busy || !!issue}
                      title={issue ? refusalText(t,{code:issue,details:{}}) : names[id]}
                      onClick={() => {
                        if (who !== id) update({who:id,plan:false,omit:[],problem:stale ? 'stale' : undefined});
                        close();
                      }}>
                      {id === 'native' ? <Atom size={16}/> : <Icon name="agent" size={16}/>}
                      <span className="grow">{names[id]}</span>{who === id && <Icon name="check" size={15}/>}
                    </button>;
                  })}
                </div>}
                {!live && <button role="menuitem" disabled={!data || busy} onClick={() => {
                  close();
                  if (data) change(text ? text + '\n' + data.sample : data.sample);
                  input.current?.focus();
                }}><Icon name="doc" size={16}/>{t('home.sample')}</button>}
                {suggestions.filter(([icon]) => !live || icon !== 'plan').map(([icon, name, prompt]) =>
                  <button role="menuitem" key={icon} disabled={busy} onClick={() => {
                    close();
                    change(text ? text + '\n' + prompt : prompt);
                    input.current?.focus();
                  }}><Icon name={icon} size={16}/>{name}</button>)}
              </>}
            </Menu>
            {live ? <DraftPermissions mode={mode} filesOnly={filesOnly} disabled={busy} locked={!!readOnly} choose={next => {
              if (busy) return;
              if (next === 'each' && readOnly) {
                update({mode:'read',who:'native'});
                location.hash = href('/setup',{scene:'sandbox',project,source:'draft'});
              } else update({mode:next,...(next === 'read' ? {who:'native'} : {})});
            }}/> : readOnly ? <span className="actions small" title={t('home.readonly')}>
              <Icon name="lock"/><span>{t('home.readonly')}</span><span className="home-read">{t('home.read')}</span>
            </span> :
              <ChoiceMenu label={t('home.grant', { name: grant })} options={modes} value={mode}
                onChange={next => update({mode:next})}
                showValue={<><Icon name="shield" size={16}/><span className="home-grant">{grant}</span></>}/>}
            {live && plan && native && <button type="button" className="plan-active" disabled={busy}
              title={t('native.planOn')} aria-label={t('native.planOn')} onClick={() => update({plan:false})}>
              <Icon name="plan" size={15}/>{t('native.plan')}<Icon name="close" size={12}/>
            </button>}
            <div className="home-dispatch">
              {native ? <ModelPicker catalog={catalog} selection={selection} disabled={busy} fallback={model}
                onChange={(value, connect) => void selectModel(value, connect)}/> :
                live && <span className="home-model clip" title={model} role="status">{executor} · {model}</span>}
              {!live && !readOnly && <ChoiceMenu label={t('home.executor',{name:executor})} options={executors} value={who}
                onChange={who => update({who})} align="right" showValue={<>{executorIcon}<span className="clip">{executor}</span></>}/>}
              {!live && <IconButton icon="plan" size={18} label={t('home.showCriteria')} aria-expanded={expanded} aria-controls={expanded ? "home-review" : undefined} onClick={() => setExpanded(!expanded)}/>}
              <button className="send" aria-label={t('home.send')} disabled={!canSend} onClick={send}>
                <Icon name="up" size={20} width={2.5}/>
              </button>
            </div>
          </div>
        </div>
        {live && <div className="draft-footer">
          <button className="tool-btn home-context" aria-expanded={expanded} aria-controls={expanded ? 'home-review' : undefined}
            onClick={() => setExpanded(!expanded)} title={context}>
            <Icon name="stack" size={15}/>{t('native.context')}<Icon name={expanded ? 'up' : 'down'} size={13}/>
          </button>
          {native && provider && <span>{t('native.providerDestination',{provider:providerName[provider.provider]})}</span>}
          <WorkspaceActions home live readOnly={readOnly}/>
        </div>}
      </div>
    </div>
  </main>;
}
