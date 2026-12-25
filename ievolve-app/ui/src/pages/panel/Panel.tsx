import { useId, useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { SessionView } from '../../backend/contract';
import { Button, CheckBars, Icon, IconButton, Mark } from '../../components/ui';
import type { PanelTab } from '../../domain/types';
import { ErrorCard } from '../../components/ErrorCard';
import { Changes } from './Changes';
import './panel.css';

const labels: Record<PanelTab, string> = {
  diff: '改动', term: '终端', check: '验收', preview: '预览', log: '原始记录',
};
const tabs = Object.keys(labels) as PanelTab[];
const pageSize = 100;

type Props = {
  session: SessionView;
  scene?: string;
  target: string;
  onOpen: (target: string) => void;
  onClose: () => void;
};

export function Panel({ session, scene, target, onOpen, onClose }: Props) {
  const [wide, setWide] = useState(false);
  const id = useId();
  const active = tabs.find(key => key === target.split(':')[0]) ?? (session.preview ? 'preview' : 'diff');
  return <aside className="session-panel" data-wide={wide} aria-label="会话详情">
    <div className="panel-head">
      <div role="tablist" aria-label="详情类别" className="grow" onKeyDown={event => {
        const at = tabs.indexOf(active);
        const next = {
          ArrowRight: (at + 1) % tabs.length, ArrowLeft: (at + tabs.length - 1) % tabs.length,
          Home: 0, End: tabs.length - 1,
        }[event.key];
        if (next === undefined || !tabs[next]) return;
        event.preventDefault();
        event.currentTarget.querySelectorAll<HTMLButtonElement>('[role=tab]')[next]?.focus();
        onOpen(tabs[next]);
      }}>
        {tabs.map(tab => <button key={tab} role="tab" id={id + tab} aria-controls={id}
          aria-selected={active === tab} tabIndex={active === tab ? 0 : -1}
          onClick={() => onOpen(tab)}>{labels[tab]}</button>)}
      </div>
      <IconButton icon={wide ? 'restore' : 'expand'} label={wide ? '还原面板' : '放大面板'} onClick={() => setWide(!wide)}/>
      <IconButton icon="close" label="关闭面板" onClick={onClose}/>
    </div>
    <div className="panel-body" role="tabpanel" id={id} aria-labelledby={id + active}>
      {active === 'diff' && <Changes session={session} scene={scene} target={target}/>}
      {active === 'term' && <Terminal session={session} scene={scene}/>}
      {active === 'check' && <Checks session={session}/>}
      {active === 'preview' && (scene === 'preview' ? <div className="panel-content scroll"><ErrorCard id="preview"/></div> : <Preview session={session}/>)}
      {active === 'log' && <Log session={session} scene={scene}/>}
    </div>
  </aside>;
}

function Pager({ offset, total, move }: { offset: number; total: number; move: (offset: number) => void }) {
  if (total <= pageSize) return null;
  return <div className="panel-line small">
    <Button size="s" disabled={!offset} onClick={() => move(offset - pageSize)}>上一页</Button>
    <span className="grow mute" role="status">第 {offset + 1}–{Math.min(offset + pageSize, total)} 行，共 {total} 行</span>
    <Button size="s" disabled={offset + pageSize >= total} onClick={() => move(offset + pageSize)}>下一页</Button>
  </div>;
}

type ContentProps = Pick<Props, 'session' | 'scene'>;

function Terminal({ session, scene }: ContentProps) {
  const [offset, move] = useState(0);
  const { snapshot, error } = useView('output', { id: session.id, offset, limit: pageSize, scene });
  const output = snapshot?.data;
  return <div className="panel-content scroll" tabIndex={0}>
    <h2 className="panel-line h2"><Icon name="term"/>运行记录</h2>
    {session.commands.map(({ cmd, state, result }, i) =>
      <div key={i} className="panel-line panel-record">
        <Mark kind={state} label/><code className="grow">{cmd}</code><span className="small mute">{result}</span>
      </div>)}
    <h3 className="panel-line"><Icon name="lock" size={16}/>终端输出<span className="chip small mute">只读</span></h3>
    {output?.rows.length
      ? <pre role="region" aria-label="终端输出" className="terminal-output mono">{output.rows.join('\n')}</pre>
      : <p className="mute" role="status">{error ?? (output ? '还没有命令输出' : '正在加载…')}</p>}
    {output && <Pager offset={offset} total={output.total} move={move}/>}
  </div>;
}

function Log({ session, scene }: ContentProps) {
  const [offset, move] = useState(0);
  const { snapshot, error } = useView('log', { id: session.id, offset, limit: pageSize, scene });
  const log = snapshot?.data;
  return <div className="panel-content scroll" tabIndex={0}>
    <h2 className="panel-line h2"><Icon name="clock"/>原始记录</h2>
    {log?.rows.length
      ? <ol aria-label="原始记录">{log.rows.map(({ at, text, bad }, index) =>
          <li className="panel-line panel-record" key={index}>
            <time className="mono mute">{at}</time>
            {bad && <Mark kind="bad" label/>}
            <span className={bad ? 'mono c-bad' : 'mono'}>{text}</span>
          </li>)}</ol>
      : <p className="mute" role="status">{error ?? (log ? '还没有记录' : '正在加载…')}</p>}
    {log && <Pager offset={offset} total={log.total} move={move}/>}
  </div>;
}

function Checks({ session }: ContentProps) {
  const { criteria, checks, carried, scope } = session;
  return <div className="panel-content scroll" tabIndex={0}>
    <h2 className="panel-line h2">
      <span className="grow">完成标准</span><CheckBars {...checks}/>{checks.passed} / {checks.total} 通过
    </h2>
    {!criteria.length && <p className="mute">还没有完成标准</p>}
    {criteria.map(({ state, name, from, how }) =>
      <div key={name} className="panel-line panel-record">
        <Mark kind={state} label/>
        <div><p>{name}</p><p className="small mute">{from}{how && ' · ' + how}</p></div>
      </div>)}
    {carried.length > 0 && <h3 className="panel-line">带入的记忆和能力包</h3>}
    {carried.map(({ kind, text, note }) =>
      <div key={text} className="panel-line panel-record">
        {kind === 'mem' ? <Mark kind="mem" label/> : <Icon name="pack"/>}
        <div><p>{text}</p><p className="small mute">{note}</p></div>
      </div>)}
    {scope.length > 0 && <h3 className="panel-line">授权范围</h3>}
    {scope.map(({ icon, text }) => <p className="panel-line small mute" key={text}><Icon name={icon} size={16}/>{text}</p>)}
  </div>;
}

/** A local table with selectable elements. No URL, frame, HTML string or download. */
function Preview({ session }: ContentProps) {
  const backend = useBackend();
  const [selection, select] = useState('');
  const [notice, report] = useState('');
  const [busy, setBusy] = useState(false);
  const preview = session.preview;
  if (!preview) return <div className="state-page"><Icon name="eye" size={26}/>这个会话没有网页预览</div>;
  const { title, columns, rows, action } = preview;
  async function quote() {
    setBusy(true);
    try {
      const result = await backend.act({
        type: 'message', id: session.id, text: '请检查网页预览中「' + title + '」的「' + selection + '」。', queue: false,
      });
      report(result.kind === 'done' ? '已引用到对话' : result.kind === 'refused' ? result.reason : '预览已变更，请重新选取');
    } catch {
      report('引用失败，请重试');
    } finally {
      setBusy(false);
    }
  }
  function pick(value: string) {
    select(value === selection ? '' : value);
    report('');
  }
  return <div className="panel-content scroll" tabIndex={0}>
    <div className="panel-line small mute"><Icon name="eye" size={16}/>静态预览 · 仅示例数据</div>
    <section className="preview-sheet" aria-label="示例网页">
      <div className="panel-line">
        <h2 className="h2 grow">{title}</h2>
        <Button size="s" variant="primary" aria-pressed={selection === action} onClick={() => pick(action)}>{action}</Button>
      </div>
      <div className="scroll" tabIndex={0} role="region" aria-label="对账明细">
        <table className="table num" aria-label={title}>
          <thead><tr>{columns.map(column =>
            <th key={column} scope="col"><button aria-pressed={selection === column} onClick={() => pick(column)}>{column}</button></th>)}</tr></thead>
          <tbody>{rows.map((row, index) => <tr key={index}>{row.map((value, i) =>
            <td key={i} data-selected={columns[i] === selection}>{value}</td>)}</tr>)}</tbody>
        </table>
      </div>
    </section>
    <div className="panel-line">
      <Icon name="pick" size={17}/>
      <span className="grow small">{selection ? '已选「' + selection + '」' : '点选列名或按钮，将它引用到对话。'}</span>
      <Button size="s" disabled={!selection || busy} onClick={quote}>引用到对话</Button>
    </div>
    <p role="status" className="small mute">{notice}</p>
  </div>;
}
