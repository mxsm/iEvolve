import { useRef, useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { Atom, ChoiceMenu, Icon, IconButton, Mark } from '../../components/ui';
import type { ExecutorId, GrantMode, Preflight, Project } from '../../domain/types';
import './home.css';

const executors = [
  { key: 'native', name: '原生内核' }, { key: 'codex', name: 'Codex' },
  { key: 'dsh', name: 'DSH' }, { key: 'all', name: '几家一起做' },
] as const;
const modes = [
  { key: 'read', name: '只读' }, { key: 'each', name: '每次都问' }, { key: 'auto', name: '在授权内自动' },
] as const;
const suggestions = [
  ['review', '审查改动', '审查当前改动，列出可能影响兼容性的地方。'],
  ['bug', '排查问题', '排查测试失败的原因，给出最小复现步骤。'],
  ['task', '制定计划', '先不改代码，帮我把任务拆成可验收的步骤。'],
  ['doc', '补充文档', '为最近的改动补充文档，附上使用示例。'],
] as const;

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

function Summary({ data }: { data: Preflight }) {
  return <div className="home-summary" id="home-summary">
    <section>
      <h2 className="h2">完成标准</h2>
      <ul>{data.criteria.map(({ mark, name, from, how }, index) =>
        <li key={index}>
          {mark === 'folder' ? <Icon name="folder" size={16}/> : <Mark kind={mark}/>}
          <div>{name}<p className="small mute">{from} · {how}</p></div>
        </li>)}</ul>
    </section>
    <section>
      <h2 className="h2">会带上的记忆和能力包</h2>
      {!data.carried.length && <p className="mute">这个项目还没有相关记忆和能力包。</p>}
      <ul>{data.carried.map(({ kind, text, note }) =>
        <li key={text}>
          {kind === 'mem' ? <Mark kind="mem"/> : <Icon name="pack" size={16}/>}
          <div>{text}<p className="small mute">{note}</p></div>
        </li>)}</ul>
    </section>
  </div>;
}

type Props = { readOnly?: boolean; project: string; projects: Project[]; scene?: string };

export function Home({ readOnly, project, projects, scene }: Props) {
  const backend = useBackend();
  const [draft, setDraft] = useState<string>();
  const [expanded, setExpanded] = useState(scene === 'confirm');
  const [who, setWho] = useState<ExecutorId>('native');
  const [mode, setMode] = useState<GrantMode>('auto');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const input = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const { snapshot, error } = useView('home', { project, text: draft?.trim() });
  const data = snapshot?.data;
  const text = draft ?? (scene === 'confirm' ? data?.sample ?? '' : '');
  const memories = data?.carried.filter(item => item.kind === 'mem').length ?? 0;
  const packs = (data?.carried.length ?? 0) - memories;
  const executor = executors.find(item => item.key === who)?.name;
  const grant = modes.find(item => item.key === mode)?.name;

  function change(value: string) {
    setDraft(value);
    setExpanded(Boolean(value.trim()));
    setProblem('');
  }

  async function send() {
    if (!text.trim() || busy || composing.current || error) return;
    setBusy(true);
    try {
      const result = await backend.act({ type: 'start', text: text.trim(), project, who, mode });
      if (result.kind === 'done' && result.session) location.hash = href(`/session/${result.session}`);
      else setProblem(result.kind === 'refused' ? result.reason : '任务已变化，请重新确认。');
    } catch {
      setProblem('任务没有发出，请重试。');
    } finally {
      setBusy(false);
    }
  }

  return <main className="home scroll">
    <div className={expanded ? 'home-body expanded' : 'home-body'}>
      {!expanded && <Emblem/>}
      <h1>{expanded ? '发送前确认' : '今天想做什么？'}</h1>
      <div className="home-box">
        <textarea ref={input} aria-label="任务描述" readOnly={busy} value={text}
          placeholder="描述你的任务，按 Enter 发送，Shift + Enter 换行"
          onChange={event => change(event.target.value)}
          onCompositionStart={() => { composing.current = true; }}
          onCompositionEnd={() => { composing.current = false; }}
          onKeyDown={event => {
            if (event.key !== 'Enter' || event.shiftKey || composing.current ||
                event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
            event.preventDefault();
            if (!event.repeat) void send();
          }}/>
        <div className="home-tools">
          <IconButton icon="plus" label="插入示例任务" disabled={!data || busy}
            onClick={() => { if (data) change(text ? text + '\n' + data.sample : data.sample); input.current?.focus(); }}/>
          {readOnly ? <span className="actions small"><Icon name="lock"/>原生内核 · 只读</span> : <>
          <ChoiceMenu label={'执行器，' + executor} options={executors} value={who} onChange={setWho} placement={expanded ? 'down' : 'up'}
            showValue={<>{who === 'native' ? <Atom size={20}/> : <Icon name="agent" size={16}/>}
              {executor}</>}/>
          <ChoiceMenu label={'授权方式，' + grant} options={modes} value={mode} onChange={setMode} placement={expanded ? 'down' : 'up'}
            showValue={<><Icon name="shield" size={16}/>{grant}</>}/>
          </>}
          <span className="grow"/>
          <IconButton icon="task" label="查看完成标准" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}/>
          <button className="send" aria-label="发送任务" disabled={!text.trim() || busy || !!error} onClick={send}>
            <Icon name="up" size={20} width={2}/>
          </button>
        </div>
      </div>
      <div className="home-meta small mute">
        <ChoiceMenu label={'项目，' + project} value={project} options={projects.map(({ name }) => ({ key: name, name }))}
          showValue={<><Icon name="folder" size={16}/>{project}</>}
          onChange={name => { location.hash = href('/', { project: name }); }}
          placement={expanded ? 'down' : 'up'}/>
        <span><Icon name="branch" size={16}/>main</span>
        <button className="tool-btn" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
          <Mark kind="mem" size={14}/>{memories} 条记忆和 {packs} 个能力包<Icon name={expanded ? 'down' : 'right'} size={14}/>
        </button>
      </div>
      {(problem || error) && <p className="c-bad" role="alert">{problem || error}</p>}
      {expanded ? data && <Summary data={data}/> :
        <div className="home-shortcuts">
          {suggestions.map(([icon, name, prompt]) =>
            <button key={icon} onClick={() => { change(prompt); input.current?.focus(); }}>
              <Icon name={icon} size={16}/>{name}
            </button>)}
        </div>}
    </div>
  </main>;
}
