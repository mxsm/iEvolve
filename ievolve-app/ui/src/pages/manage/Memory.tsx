import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, ChoiceMenu, Icon, Mark } from '../../components/ui';
import type { MemoryAction, MemoryData, MemoryDraft, MemoryRecord } from '../../domain/memory';
import { refusalText, useT } from '../../i18n';
import { useRoute } from '../../app/routes';
import { Waterline } from './Waterline';
import './memory.css';

type Success = 'memory.saved' | 'memory.pinDone' | 'memory.unpinDone' | 'memory.deleted'
  | 'memory.remembered' | 'memory.discarded' | 'memory.allDiscarded';
type Change = (action: MemoryAction, notice?: Success) => Promise<boolean>;

function Proposal({ draft, project, change }: { draft: MemoryDraft; project: string; change: Change }) {
  const t = useT();
  const [mode, set] = useState<'read' | 'edit' | 'remember' | 'dismiss'>('read');
  const [edited, edit] = useState<string>();
  const text = edited ?? draft.text;
  const id = draft.id;
  return <article className="memory-proposal card gold">
    {mode === 'edit' ? <textarea autoFocus aria-label={t('memory.suggestion')} value={text} rows={3} onChange={e => edit(e.target.value)}/> :
      <h2>{text}</h2>}
    <p className="small mute grow">{mode === 'dismiss' ? t('memory.discardEffect') :
      mode === 'read' ? draft.why : t('memory.rememberEffect')}</p>
    <div className="actions">
      {mode === 'read' ? <>
        <Button size="s" variant="primary" onClick={() => set('remember')}>{t('memory.remember')}</Button>
        <Button size="s" onClick={() => set('edit')}>{t('memory.edit')}</Button>
        <Button size="s" onClick={() => set('dismiss')}>{t('memory.discard')}</Button>
      </> : <>
        <Button size="s" onClick={() => { set('read'); edit(undefined); }}>{t('memory.cancel')}</Button>
        {mode === 'dismiss'
          ? <Button size="s" variant="danger" onClick={() => change({ type: 'memory', project, op: 'dismiss', id }, 'memory.discarded')}>{t('memory.confirmDiscard')}</Button>
          : <Button size="s" variant="primary" disabled={!text.trim()} onClick={() => change({
            type: 'memory', project, op: 'remember', text, id, asSuggested: edited === undefined,
          }, 'memory.remembered')}>{t('memory.confirmRemember')}</Button>}
      </>}
    </div>
  </article>;
}

function Detail({ item, project, change }: { item: MemoryRecord; project: string; change: Change }) {
  const t = useT();
  const [mode, set] = useState<'read' | 'edit' | 'delete' | 'pin'>('read');
  const [edited, edit] = useState<string>();
  const text = edited ?? item.text;
  const id = item.id;
  const cancel = () => { set('read'); edit(undefined); };
  async function submit() {
    let done = false;
    if (mode === 'edit') done = await change({ type: 'memory', op: 'edit', project, id, text }, 'memory.saved');
    if (mode === 'pin') done = await change({ type: 'memory', op: 'pin', project, id, pinned: !item.pinned }, item.pinned ? 'memory.unpinDone' : 'memory.pinDone');
    if (mode === 'delete') done = await change({ type: 'memory', op: 'delete', project, id, confirmed: true }, 'memory.deleted');
    if (done) cancel();
  }
  return <aside className="aside scroll memory-detail" aria-label={t('memory.details')} onKeyDown={e => {
    if (e.key === 'Escape' && !e.nativeEvent.isComposing) cancel();
  }}>
    <section>
      <div className="label"><Mark kind="mem"/>{item.topic}{item.pinned && <Icon name="pin" size={15}/>}<code>{id}</code></div>
      <h2>{item.text}</h2>
    </section>
    <section>
      <h3 className="label">{t('memory.source')}</h3>
      <blockquote className="card gold">{item.source}</blockquote>
    </section>
    <section>
      <h3 className="label">{t('memory.history')}</h3>
      <ol>{item.history.map((event, i) => <li key={i}><Mark kind={event.mark} size={15}/><span className="grow">{event.text}</span><span className="mute">{event.when}</span></li>)}</ol>
    </section>
    <section><h3 className="label">{t('memory.exceptions')}</h3>{item.except}</section>
    <section><h3 className="label">{t('memory.cues')}</h3>
      <div className="actions">{item.cues.map(c => <code className="chip" key={c}>{c}</code>)}</div>
    </section>
    <section><h3 className="label">{t('memory.verify')}</h3><div className="actions"><Mark kind="ok" size={15}/>{item.verify}</div></section>
    <p className="small mute"><Icon name={item.external ? 'globe' : 'lock'} size={16}/>{t(item.external ? 'memory.external' : 'memory.local')}</p>
    {mode === 'read' ? <div className="actions">
      <Button onClick={() => set('edit')}>{t('memory.editMemory')}</Button>
      <Button onClick={() => set('pin')}>{t(item.pinned ? 'memory.unpin' : 'memory.pin')}</Button>
      <Button variant="danger" onClick={() => set('delete')}>{t('memory.delete')}</Button>
    </div> : <section className="memory-confirm">
      {mode === 'edit' && <textarea aria-label={t('memory.text')} autoFocus rows={3} value={text} onChange={e => edit(e.target.value)}/>}
      <p>{t(mode === 'edit' ? 'memory.editEffect' : mode === 'delete' ? 'memory.deleteEffect' :
        item.pinned ? 'memory.unpinEffect' : 'memory.pinEffect')}</p>
      <div className="actions">
        <Button autoFocus={mode !== 'edit'} onClick={cancel}>{t('memory.cancel')}</Button>
        <Button disabled={mode === 'edit' && !text.trim()} variant={mode === 'delete' ? 'danger' : 'primary'} onClick={submit}>
          {t(mode === 'delete' ? 'memory.confirmDelete' : mode === 'edit' ? 'memory.save' :
            item.pinned ? 'memory.confirmUnpin' : 'memory.confirmPin')}
        </Button>
      </div>
    </section>}
  </aside>;
}

function ProjectMemories({ data }: { data: MemoryData }) {
  const { project, projects, drafts, records } = data;
  const { path } = useRoute();
  const pendingOnly = path === '/manage/suggestions';
  const showDrafts = path !== '/manage/memory';
  const t = useT();
  const backend = useBackend();
  const [id, select] = useState<string>();
  const [notice, report] = useState<Success | 'memory.stale' | 'memory.failed' | Refused>();
  const [dismiss, confirm] = useState(false);
  const [pending, wait] = useState(false);
  const item = records.find(r => r.id === id) ?? records[0];
  const change: Change = async (action, success) => {
    if (pending) return false;
    wait(true);
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') {
        report(result.kind === 'refused' ? result : 'memory.stale');
        return false;
      }
      report(success);
      if (action.op === 'remember') select(action.id);
      return true;
    } catch {
      report('memory.failed');
      return false;
    } finally {
      wait(false);
    }
  };
  return <main className="with-aside memory-page" aria-busy={pending}>
    <div className="page scroll">
      <header className="page-head">
        <h1>{pendingOnly ? t('nav.suggestions') : drafts.length ? t('memory.drafts', { count: drafts.length }) : t('memory.title')}</h1>
        {drafts.length > 0 && <p className="small">{t('memory.expiry')}</p>}
        <ChoiceMenu label={t('memory.project', { project })} options={projects.map(key => ({ key, name: key }))} value={project} placement="down" align="right"
          onChange={name => change({ type: 'memory', op: 'project', project: name })}/>
        {showDrafts && drafts.length > 0 && <Button onClick={() => confirm(!dismiss)}><Icon name="undo" size={16}/>{t('memory.discardAll')}</Button>}
      </header>
      {dismiss && drafts.length > 0 && <div className="actions">{t('memory.discardAllEffect')}
        <Button onClick={() => confirm(false)}>{t('memory.cancel')}</Button>
        <Button variant="danger" onClick={() => change({ type: 'memory', project, op: 'dismiss' }, 'memory.allDiscarded')}>{t('memory.confirmAll')}</Button>
      </div>}
      {showDrafts && drafts.length > 0 && <div className="memory-proposals">{drafts.map(draft =>
        <Proposal key={draft.id} draft={draft} project={project} change={change}/>)}</div>}
      {notice && <p role="status" className="small">{typeof notice === 'string' ? t(notice) : refusalText(t, notice.reason)}</p>}
      {pendingOnly && !drafts.length && <p role="status">{t('memory.noSuggestions')}</p>}
      {pendingOnly ? null : item ? <>
        <div className="actions"><h2 className="h2">{t('memory.waterline')}</h2><span className="small mute">{t('memory.ranking')}</span></div>
        <Waterline records={records} item={item} select={select}/>
      </> : <div className="state-page"><Icon name="memory" size={30}/><h2 className="h2">{t('memory.empty')}</h2><p>{t('memory.emptyHint')}</p></div>}
    </div>
    {!pendingOnly && item && <Detail key={item.id} item={item} project={project} change={change}/>}
  </main>;
}

export function Memory({ scene }: { scene?: string }) {
  const t = useT();
  const { snapshot, error } = useView('memory', { scene });
  if (!snapshot) return <main className="state-page">{error || t('common.loading')}</main>;
  return <ProjectMemories key={snapshot.data.project} data={snapshot.data}/>;
}
