import { useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { Button, Mark } from '../../components/ui';
import { passed, sandboxReady, type SetupAction, type SetupData } from '../../domain/setup';
import './setup.css';

const alternatives = [
  ['update', '更新 Windows', '更新并重启后，回来再检查一次。', '查看更新步骤'],
  ['wsl', '改用 WSL2', '示例电脑已安装。读写 Windows 里的文件会慢一些。', '用 WSL2'],
  ['docker', '改用 Docker', '没找到，需要先安装 Docker Desktop。', '看怎么装'],
  ['readonly', '先只看代码', '能读代码、回答问题、出计划。不跑命令，也不改文件。', '先这样用'],
] as const;

type Choose = (operation: SetupAction['op']) => void;

function Preferences({ data, choose }: { data: SetupData; choose: Choose }) {
  return <div className="setup-preferences">
    <section>
      <h2>模型</h2>
      <p>在这台电脑上找到一个模型</p>
      <code>{data.model}</code>
      <p className="small mute">{data.server}</p>
      <Button onClick={() => choose('model')}>换一个</Button>
    </section>
    <section>
      <h2>从哪个项目开始</h2>
      <code>{data.path}</code>
      <p className="small mute">Git 仓库，所有改动均已提交</p>
      <Button onClick={() => choose('project')}>选别的文件夹</Button>
    </section>
    <section>
      <h2>要不要从任务里学</h2>
      <p className="small mute">根据你的原话、纠正和验收结果整理记忆，等你点头才生效。这里的选择只在本次示例中有效。</p>
      <div className="actions">
        <Button aria-pressed={data.learning === true} onClick={() => choose('learn')}>学</Button>
        <Button aria-pressed={data.learning === false} onClick={() => choose('skip')}>先不学</Button>
      </div>
    </section>
  </div>;
}

export function Setup({ scene }: { scene?: string }) {
  const backend = useBackend();
  const { snapshot, error } = useView('setup', { scene });
  const [problem, setProblem] = useState('');
  const [busy, setBusy] = useState(false);
  if (!snapshot) return <main className="state-page" role="status">{error || '正在加载示例检查…'}</main>;
  const data = snapshot.data;
  const ready = sandboxReady(data.checks);

  async function choose(op: SetupAction['op']) {
    if (busy) return;
    setBusy(true);
    setProblem('');
    try {
      const result = await backend.act({ type: 'setup', scene, op });
      if (result.kind !== 'done') setProblem(result.kind === 'refused' ? result.reason : '检查结果已变化，请重新核对。');
      else if (op === 'start' || op === 'readonly') location.hash = href('/', { project: data.project });
    } catch {
      setProblem('操作失败，请重试。');
    } finally {
      setBusy(false);
    }
  }

  return <main className="setup scroll">
    <div className="setup-body" aria-busy={busy}>
      <header>
        <h1>{ready ? '该拦的都拦住了' : '沙箱还用不了，先别让它跑命令'}</h1>
        <p className="mute">示例检查，未实际访问这台电脑。{ready ? '沙箱会拦住越界操作，允许修改项目。' : data.reason}</p>
      </header>
      <ul className="setup-checks" aria-label="沙箱检查结果（示例数据）" data-ready={ready}>
        {data.checks.map(check => <li key={check.operation} data-outcome={check.outcome} data-passed={passed(check)}>
          <span>{check.operation}</span>
          <span className="check-path" aria-hidden="true">
            {check.outcome === 'blocked' && <Mark kind="bad" size={20}/>}
          </span>
          <span className="check-result">
            {check.target}<span className={passed(check) ? 'c-ok' : 'c-bad'}>{check.detail}</span>
            <span className="sr">{passed(check) ? '符合预期' : '不符合预期'}</span>
          </span>
        </li>)}
      </ul>
      {ready ? <Preferences data={data} choose={choose}/> :
        <div className="setup-alternatives">
          {alternatives.map(([op, title, note, action]) => <section key={op}>
            <h2>{title}</h2>
            <p className="mute small">{note}</p>
            <Button variant={op === 'update' ? 'primary' : 'plain'} onClick={() => choose(op)}>{action}</Button>
          </section>)}
        </div>}
      {(problem || data.notice) && <p className={problem ? 'c-bad' : 'chip'} role={problem ? 'alert' : 'status'}>{problem || data.notice}</p>}
      <footer>
        <p className="small mute">{ready ? '默认不学习。示例数据留在本机，无需注册或登录。' : '沙箱可用后，才能使用 Codex、DSH 等外部执行器。'}</p>
        {ready ? <Button variant="primary" size="l" onClick={() => choose('start')}>{data.readOnly ? '退出只读并开始' : '开始'}</Button> :
          <Button size="m" onClick={() => choose('retry')}>再检查一次</Button>}
      </footer>
    </div>
  </main>;
}
