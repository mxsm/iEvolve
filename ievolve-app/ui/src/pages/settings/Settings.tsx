import { useState, type ReactNode } from 'react';
import { href, sections } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Button, Icon, Mark, Options, Switch } from '../../components/ui';
import type { ModelProfile, SettingsData } from '../../domain/settings';
import { useT } from '../../i18n';
import { Appearance } from './Appearance';
import './settings.css';

function Evaluation({ model }: { model: ModelProfile }) {
  const backend = useBackend();
  const [notice, report] = useState('');
  const passed = model.results.filter(item => !item.failure).length;
  return <section className="card model-results" aria-label="模型评测">
    <div className="model-score">
      <span aria-hidden="true">{passed}<span className="mute"> / {model.results.length}</span></span>
      <h2 className="h2">{model.results.length} 个小任务，做成了 {passed} 个</h2>
    </div>
    <ul>{model.results.map(({ name, failure }) =>
      <li key={name}><Mark kind={failure ? 'bad' : 'ok'} label/>
        <div>{name}{failure && <p className="mute small">{failure}</p>}</div>
      </li>)}
    </ul>
    <p>{model.advice}</p>
    <div className="actions small mute">
      <span>工具调用写对 {model.accuracy}%</span>
      <span>每秒 {model.speed} token</span>
      <span>{model.tested}</span>
      <Button onClick={async () => {
        const result = await backend.act({ type: 'settings', op: 'retest', model: model.name });
        report(result.kind === 'done' ? '示例评测已更新，没有实际调用模型。' : '请重新选择模型。');
      }}>重测，约 40 分钟</Button>
    </div>
    {notice && <p role="status" className="small mute">{notice}</p>}
  </section>;
}

function Address({ model }: { model: ModelProfile }) {
  const backend = useBackend();
  const [editing, edit] = useState(false);
  const [notice, report] = useState('');
  return <>
    {editing ? <form className="model-address" onSubmit={async event => {
      event.preventDefault();
      const address = String(new FormData(event.currentTarget).get('address'));
      const result = await backend.act({ type: 'settings', op: 'address', model: model.name, address });
      if (result.kind === 'done') {
        edit(false);
        report('已保存示例地址，没有实际连接。');
      } else report(result.kind === 'refused' ? result.reason : '请重新选择模型。');
    }}>
      <label>本机地址<input autoFocus className="mono" name="address" required defaultValue={model.address}/></label>
      <p className="small mute">仅修改示例地址，不会发起连接。</p>
      <div className="actions">
        <Button size="s" type="submit" variant="primary">保存地址</Button>
        <Button size="s" onClick={() => { edit(false); report(''); }}>取消</Button>
      </div>
    </form> : <button className="link" onClick={() => { edit(true); report(''); }}>填一个地址</button>}
    {notice && <p role="status" className={editing ? 'small c-bad' : 'small mute'}>{notice}</p>}
  </>;
}

function Model({ data }: { data: SettingsData }) {
  const backend = useBackend();
  const [notice, report] = useState('');
  const model = data.models.find(item => item.name === data.current);
  if (!model) return <p role="status">还没有可用的模型</p>;
  return <>
    <header className="page-head"><h1>现在用 {model.name}</h1><p>在这台电脑上运行，代码不出去</p></header>
    <div className="model-settings">
      <section>
        <h2>用哪个</h2>
        <Options label="用哪个" value={model.name} options={data.models.map(item => ({
          key: item.name, title: <code>{item.name}</code>, note: item.service + '，' + item.address,
          end: <span className="small c-ok">已连上</span>,
        }))} onChange={async name => {
          const result = await backend.act({ type: 'settings', op: 'select', model: name });
          report(result.kind === 'done' ? '' : '没有找到这个模型，请重试。');
        }}/>
        {notice && <p role="alert" className="small c-bad">{notice}</p>}
        <Address key={model.name} model={model}/>
        <h2>它的档案</h2>
        <dl className="kv">
          <dt>上下文</dt><dd>{model.context.toLocaleString('zh-CN')} token</dd>
          <dt>调用工具</dt><dd>{model.tools}</dd>
          <dt>看图</dt><dd>{model.images}</dd>
          <dt>改文件</dt><dd>{model.edits}</dd>
          <dt>推理强度</dt><dd>{model.reasoning}</dd>
        </dl>
        <div className="card model-limit">
          <span className="mute"><Icon name="lock" size={16}/></span>
          <div>连不上时，它会停下来告诉你<p className="small mute">不会自己换成云端模型，这一条改不了</p></div>
        </div>
      </section>
      <Evaluation key={model.name} model={model}/>
    </div>
  </>;
}

type Preference = keyof SettingsData['preferences'];
type PreferenceGroup = { heading: string; rows: [Preference, string, string][] };
const groups: Record<string, PreferenceGroup> = {
  project: {
    heading: '交付前检查',
    rows: [
      ['checkTests', '核对原有测试', '把原有测试没有新增失败列为完成标准。'],
      ['checkFormatting', '检查代码格式', '核对改过的文件是否符合这个项目的格式要求。'],
    ],
  },
  learning: {
    heading: '从任务里学习',
    rows: [
      ['reviewMemory', '新记忆先让我看', '从对话里整理出的经验，等你确认后再用于下次任务。'],
      ['evaluatePacks', '空闲时评估能力包', '用旧任务对比开启前后的结果，保留评测记录。'],
    ],
  },
  appearance: {
    heading: '通知',
    rows: [
      ['notifyApproval', '等我决定时提醒', '有新的授权请求或需要选择的结果时提醒我。'],
      ['notifyCompletion', '任务做完时提醒', '有任务完成验收时提醒我。'],
    ],
  },
  data: {
    heading: '更新',
    rows: [['notifyUpdates', '有新版本时提醒', '只记录提醒偏好，不会联网检查或下载更新。']],
  },
};

function Preferences({ data, tab }: { data: SettingsData; tab: string }) {
  const backend = useBackend();
  const t = useT();
  const [notice, report] = useState<{ key: Preference; value: boolean; ok: boolean }>();
  const group: PreferenceGroup | undefined = tab === 'general' ? {
    heading: t('common.sessions'),
    rows: [
      ['showHints', t('common.showHints'), t('common.showHintsDescription')],
      ['keepDrafts', t('common.keepDrafts'), t('common.keepDraftsDescription')],
    ],
  } : groups[tab];
  if (!group) return null;
  const label = group.rows.find(([key]) => key === notice?.key)?.[1];
  return <section className="settings-block">
    <h2 className="h2">{group.heading}</h2>
    <p className="small mute">{t('common.demoPreferences')}</p>
    {group.rows.map(([key, label, note]) => <div className="settings-option" key={key}>
      <div className="grow"><h3>{label}</h3><p className="small mute">{note}</p></div>
      <Switch label={label} on={data.preferences[key]} onChange={async value => {
        const result = await backend.act({ type: 'settings', op: 'preference', key, value });
        report({ key, value, ok: result.kind === 'done' });
      }}/>
    </div>)}
    {notice && <p role="status" className="small mute">
      {notice.ok ? t(notice.value ? 'common.preferenceOn' : 'common.preferenceOff', { label }) : t('common.preferenceError')}
    </p>}
  </section>;
}

export function Settings({ tab, errorCard }: { tab: string; errorCard?: ReactNode }) {
  const t = useT();
  const { snapshot, error } = useView('settings', {});
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const data = snapshot.data;
  const title = sections.settings.find(([path]) => path === '/settings/' + tab)?.[1];
  return <main className="page scroll settings-page" key={tab}>
    {tab === 'model' ? <Model data={data}/> : <>
      <header className="page-head"><h1>{title && t(title)}</h1>{tab === 'project' && <span>{data.project}</span>}</header>
      {tab === 'general' && <LanguageSelector/>}
      {tab === 'appearance' && <Appearance/>}
      {tab === 'data' && <>
        {errorCard}
        <section className="settings-block">
          <h2 className="h2">本机数据</h2>
          <p>iEvolve {data.version} · 示例版</p>
          <p className="mute">外观偏好保留在本机。会话、记忆和授权使用示例数据，退出后恢复原样。</p>
        </section>
      </>}
      <Preferences tab={tab} data={data}/>
      <div className="actions">
        {tab === 'general' && <a className="btn" href={href('/setup')}><Icon name="shield"/>{t('common.startupChecks')}</a>}
        {tab === 'project' && <a className="btn" href={href('/manage/access')}>查看授权和外发</a>}
        {tab === 'learning' && <>
          <a className="btn" href={href('/manage/memory')}>管理记忆</a>
          <a className="btn" href={href('/manage/packs')}>查看能力包</a>
        </>}
      </div>
    </>}
  </main>;
}
