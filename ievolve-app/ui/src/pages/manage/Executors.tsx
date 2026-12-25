import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon, Mark } from '../../components/ui';
import type { Executor, ToolsAction } from '../../domain/tools';
import './tools.css';

const levels = ['只看结果', '看得到过程', '动手前会问你', '动手前能拦下'];
const resources = ['时间', '轮数', 'token', '费用'];

function Boundaries({ executor }: { executor: Executor }) {
  return <>
    <section className="executor-map" aria-label="沙箱边界">
      <div><h3>你的项目</h3><p className="mute">{executor.work}</p></div>
      <Icon name="arrow"/>
      <div className="executor-sandbox">
        <h3><span className="c-ok"><Icon name="shieldok" size={15}/></span>沙箱里只有这些</h3>
        <ul className="actions">{executor.sandbox.map(item => <li className="chip" key={item}>{item}</li>)}</ul>
      </div>
      <Icon name="arrow"/>
      <div><h3>出得去的</h3><p className="mute">{executor.permitted}</p></div>
    </section>
    <div className="executor-excluded mute small">
      <h3 className="c-bad">进不去</h3>{executor.excluded.map(item => <span key={item}>{item}</span>)}
    </div>
    {executor.note && <p className="mute small">{executor.note}</p>}
    <section>
      <h3>能管到哪一步</h3>
      <ol className="executor-levels small">
        {levels.map((title, i) => <li key={title} className={i < executor.level ? 'available' : 'mute'}>
          {title}<span className="sr">{i < executor.level ? '，支持' : '，不支持'}</span>
        </li>)}
      </ol>
    </section>
    <section>
      <h3>预算说到做到吗</h3>
      <dl className="executor-budget small">
        {executor.budgets.map((text, i) => <div key={resources[i]}>
          <dt className="mute">{resources[i]}</dt>
          <dd className={text === '它没说' ? 'c-sun' : undefined}>{text}</dd>
        </div>)}
      </dl>
    </section>
  </>;
}

export function Executors({ scene }: { scene?: string }) {
  const backend = useBackend();
  const { snapshot, error } = useView('tools', { scene });
  const [selected, select] = useState('Codex');
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  async function act(action: ToolsAction) {
    setBusy(true);
    setProblem('');
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') setProblem(result.kind === 'refused' ? result.reason : '执行器已变化，请重试。');
      else if (action.op === 'addExecutor' && snapshot?.data.availableExecutor) {
        select(snapshot.data.availableExecutor.name);
        setAdding(false);
      }
    } catch {
      setProblem('执行器状态更新失败，请重试。');
    } finally {
      setBusy(false);
    }
  }
  if (!snapshot) return <main className="state-page" role="status">{error || '正在加载执行器…'}</main>;
  const { executors, availableExecutor } = snapshot.data;
  const current = executors.find(item => item.name === selected) ?? executors[0];
  if (!current) return <main className="state-page">
    <Icon name="agent" size={32}/><h1 className="h1">还没有执行器</h1>
    <p>接入后可以在这里查看执行器的权限和预算。</p>
  </main>;
  const ready = executors.filter(item => !item.setup).length;
  return <main className="page scroll tools-page">
    <header className="page-head">
      <h1>{ready} 家能用，{executors.length - ready} 家还没接</h1>
      <p>换谁来做都行，验收按同一份标准</p>
    </header>
    <div className="executor-layout">
      <div aria-label="选择执行器" role="group">
        {executors.map(item => <button key={item.name} className="executor-row" aria-pressed={!adding && item === current}
          onClick={() => { select(item.name); setAdding(false); setProblem(''); }}>
          <Mark kind={item.setup ? 'idle' : 'ok'} size={14}/>
          <span>{item.name}<span className="small mute">{item.status}</span></span>
        </button>)}
        {availableExecutor && <p className="executor-add small mute">还能接 {availableExecutor.name}。
          <button className="link" aria-expanded={adding} onClick={() => setAdding(!adding)}>接一个新的</button>
        </p>}
      </div>
      {adding && availableExecutor ? <section className="executor-details">
        <h2>{availableExecutor.name}</h2>
        <p>将这个执行器加入示例列表。只模拟连接，不会安装软件或发送数据。</p>
        <Boundaries executor={availableExecutor}/>
        <div className="actions">
          <Button disabled={busy} onClick={() => act({ type: 'tools', op: 'addExecutor' })}>确认接入</Button>
          <Button onClick={() => setAdding(false)}>取消</Button>
        </div>
      </section> : <section aria-label="执行器详情" className="executor-details">
        <header>
          <h2>{current.name}</h2>
          <span className="small mute">{current.version && (/^\d/.test(current.version) ? '固定在 ' : '') + current.version}</span>
        </header>
        {current.setup ? <p className="tools-notice card">{current.setup}</p> : <Boundaries executor={current}/>}
        {current.update ? <div className="tools-notice card">
          <p className="grow" role="status">{current.tested
            ? '小任务通过了。切换后新任务将使用 ' + current.update + '，正在做的任务不变。'
            : '有新版本。先模拟跑一次小任务，通过了才换。'}</p>
          <Button disabled={busy} onClick={() => act({ type: 'tools', op: current.tested ? 'upgrade' : 'trial', name: current.name })}>
            {current.tested ? '切换到新版本' : '先跑一次小任务'}
          </Button>
        </div> : current.tested && <p className="c-ok" role="status">已切换到 {current.version}。</p>}
      </section>}
    </div>
    {problem && <p role="alert" className="c-bad">{problem}</p>}
  </main>;
}
