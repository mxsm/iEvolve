import { useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon, Mark } from '../../components/ui';
import type { AccessAction, Connection, Policy } from '../../domain/access';
import './access.css';

const policies = {
  local: ['仅本机', '代码不出这台电脑，要联网的执行器和服务停用'],
  listed: ['指定厂商', '只发给下面列出的几家'],
  any: ['不限', '可以发给其他厂商，没见过的网址第一次先问你'],
} as const;
const states = { granted: '已允许', revoked: '已收回', blocked: '已拦截', pending: '等你同意' };
const format = new Intl.NumberFormat('zh-CN');

function Flow({ row, selected, pick, local }: { row: Connection; selected: boolean; pick: () => void; local: boolean }) {
  const { agent, destination, host, count, status } = row;
  const open = status === 'granted' || status === 'revoked';
  const text = status === 'pending' ? states.pending : (status === 'blocked' ? '拦下 ' : '') + format.format(count) + ' 次';
  const statusText = open && local ? '已停用' : states[status];
  const showState = open && (local || status === 'revoked');
  return <button className="access-flow" data-state={status} onClick={pick} aria-expanded={selected}>
    <span className="access-source">{agent}</span>
    <span className="access-wire">
      <svg viewBox="0 0 100 20" preserveAspectRatio="none" aria-hidden="true">
        <path d={open ? 'M0 10H100' : 'M0 10H70'} stroke="currentColor" strokeWidth={Math.max(2, Math.sqrt(count) / 4)}
          strokeDasharray={status === 'pending' ? '4 3' : undefined} vectorEffect="non-scaling-stroke"/>
      </svg>
      {!open && <Mark kind={status === 'blocked' ? 'bad' : 'ask'} size={18}/>}
    </span>
    <span className="access-destination">
      <span>{destination}</span><code className="mute">{host}</code>
      {showState && <span className="small mute">{statusText}</span>}
    </span>
    <span>{text}</span>
    {!showState && status !== 'pending' && <span className="sr">{statusText}</span>}
  </button>;
}

type Confirmation = { action: AccessAction; effect: string; label: string };

export function Access({ scene }: { scene?: string }) {
  const backend = useBackend();
  const { snapshot, error } = useView('access', { scene });
  const [expanded, expand] = useState('');
  const [confirmation, ask] = useState<Confirmation>();
  const [notice, report] = useState('');
  const [busy, setBusy] = useState(false);
  if (!snapshot) return <main className="state-page" role="status">{error ?? '正在加载…'}</main>;
  const { connections, policy, rules } = snapshot.data;
  if (!connections.length) return <main className="state-page"><Icon name="shield" size={30}/><h1 className="h2">还没有外发记录</h1><p>这里会列出访问过的地址和被拦下的连接。</p></main>;
  const vendors = connections.filter(c => c.vendor && c.status === 'granted').length;
  const local = policy === 'local';
  async function confirm() {
    if (!confirmation || busy) return;
    setBusy(true);
    try {
      const result = await backend.act(confirmation.action);
      report(result.kind === 'done' ? '已更新示例授权，历史记录不变。' : result.kind === 'refused' ? result.reason : '授权已变更，请重新查看。');
    } catch {
      report('没有更新成功，请重试。');
    } finally {
      setBusy(false);
      ask(undefined);
    }
  }
  function prompt(value: Confirmation) {
    report('');
    ask(value);
  }
  function permit({ agent, host, status, payload }: Connection) {
    const allow = status === 'revoked';
    prompt({
      action: { type: 'access', op: 'permit', agent, host, allow },
      effect: allow ? agent + ' 可以再次向 ' + host + ' 发送' + payload + '。' : agent + ' 将不能再访问 ' + host + '。历史记录保留。',
      label: allow ? '确认允许' : '确认收回',
    });
  }
  return <main className="page scroll access-page">
    <header className="page-head">
      <h1>{local || (policy === 'listed' && !vendors) ? '代码留在本机' : policy === 'any' ? '不限代码外发厂商' : '代码会发给 ' + vendors + ' 家厂商'}</h1>
      <p>原生内核用的是本机模型，不往外发</p>
    </header>
    <div className="access-policies" role="group" aria-label="外发范围">
      {(Object.keys(policies) as Policy[]).map(key =>
        <button key={key} aria-pressed={policy === key} onClick={() => {
          if (key === policy) { ask(undefined); return; }
          prompt({ action: { type: 'access', op: 'policy', policy: key }, effect: '改为“' + policies[key][0] + '”后，' + policies[key][1] + '。', label: '确认切换' });
        }}>
          <b>{policies[key][0]}</b><span className="small mute">{policies[key][1]}</span>
        </button>)}
    </div>
    {confirmation && <div className="card gold access-confirm" role="group" aria-label="确认授权变化">
      <p className="grow" role="status">{confirmation.effect}只修改示例数据，不会实际联网。</p>
      <Button size="s" disabled={busy} onClick={() => ask(undefined)}>取消</Button>
      <Button size="s" disabled={busy} variant="primary" onClick={confirm}>{confirmation.label}</Button>
    </div>}
    {notice && <p role="status" className="small mute">{notice}</p>}
    <figure className="access-map card" aria-label="最近七天的连接记录">
      <div className="access-axis small mute"><span>这台电脑里</span><span>外面</span><span>最近 7 天</span></div>
      {connections.map(row => {
        const { agent, host, status, session, payload, blocked } = row;
        const key = agent + host;
        const selected = expanded === key;
        const pick = () => expand(selected ? '' : key);
        const label = status === 'granted' ? '收回' : '重新允许';
        return <div className="access-row" key={key}>
          <Flow row={row} selected={selected} pick={pick} local={local}/>
          {session ? <a className="link" href={href(`/session/${session}`)}>去处理</a>
            : blocked ? <button className="link" aria-expanded={selected} onClick={pick}>{selected ? '收起' : '看是哪些'}</button>
            : <button className="link" disabled={local} aria-label={label + ' ' + host} onClick={() => permit(row)}>{label}</button>}
          {selected && <div className="access-note small" role="status">
            <p>{agent} · {host} · {states[status]}　{payload}</p>
            {blocked?.map(item => <p key={item.host}><code>{item.host}</code>　拦下 {item.count} 次</p>)}
          </div>}
        </div>;
      })}
      <figcaption className="small mute">线越粗，次数越多。点选连线可查看内容。历史记录包含此前的授权，.env 这类被忽略的文件不在外发内容里。</figcaption>
    </figure>
    <section><div className="actions"><h2 className="h2">在这个项目里能做什么</h2><span className="small mute">不管交给谁做，都是这一份</span></div>
      <div className="access-rules">{rules.map(rule => <div key={rule.kind}>
        <h3 className="actions"><Mark kind={rule.kind}/>{rule.title}</h3>
        {rule.items.map(item => <p key={item} className="mute">{item}</p>)}
      </div>)}</div>
    </section>
  </main>;
}
