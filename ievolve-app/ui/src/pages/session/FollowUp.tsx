import { useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react';
import { sendShortcut, useDefaults } from '../../app/shared';
import type { SessionView } from '../../backend/contract';
import { Icon, Menu } from '../../components/ui';
import { useT } from '../../i18n';
import { ContextChips, ContextPicker, useMentions, type ComposerContents } from '../home/Context';

const tabIcons = { diff: 'file', term: 'terminal', check: 'task', plan: 'plan', preview: 'eye', log: 'clock' } as const;

type Props = {
  session: SessionView;
  live: boolean;
  hint: string;
  help: string;
  executor: string;
  input: RefObject<HTMLTextAreaElement | null>;
  composing: RefObject<boolean>;
  busy: boolean;
  awaiting: boolean;
  queueFirst: boolean;
  settings: boolean;
  toggle: () => void;
  stop: () => void;
  submit: (queue: boolean) => void;
  draft: ComposerContents;
  change: (draft: ComposerContents) => void;
  onOpen?: (target: string) => void;
  model?: ReactNode;
};

export function FollowUp({ session, live, hint, help, executor, input, composing, busy, awaiting,
  queueFirst, settings, toggle, stop, submit, draft, change, onOpen, model }: Props) {
  const t = useT();
  const defaults = useDefaults();
  const project = live ? session.previewProject : session.project;
  const source = { project: project ?? '', live, native: session.who === 'native' };
  const [picker, pick] = useState(false);
  const restore = useRef<number | null>(null);
  const transfer = useRef(false);
  const { running, tabs, mode } = session;
  const text = draft.text ?? '';
  const hasText = !!text.trim();
  // Reserve slash commands such as /undo for the current conversation.
  const mentions = useMentions({ ...source, native: false }, draft, insert);
  function insert(patch: ComposerContents, caret = input.current?.selectionStart ?? 0) {
    if (awaiting) return;
    restore.current = caret;
    pick(false);
    change({ ...draft, ...patch });
  }
  useLayoutEffect(() => {
    if (!project || awaiting) { pick(false); mentions.close(); }
    if (restore.current === null || !input.current || picker || awaiting) return;
    input.current.focus({ preventScroll: true });
    input.current.setSelectionRange(restore.current, restore.current);
    restore.current = null;
  }, [project, awaiting, picker, input, draft]);
  const prompt = !running && !awaiting && project && !session.preview ? t('session.followUpHint') : hint;

  return <div className="chat-box">
    {picker && project && !awaiting && <ContextPicker {...source} draft={draft} kind="files"
      apply={insert} dismiss={() => pick(false)}/>}
    {!awaiting && mentions.menu}
    <textarea aria-label={t('session.message')} value={text} rows={1} disabled={awaiting}
      aria-describedby="chat-help" title={help} placeholder={prompt}
      aria-autocomplete="list" aria-controls={mentions.controls} aria-activedescendant={mentions.active}
      onCompositionStart={() => { composing.current = true; mentions.close(); }}
      onCompositionEnd={() => { composing.current = false; }}
      onBlur={mentions.close} onPointerDown={mentions.close}
      onPaste={() => { transfer.current = true; }} onDrop={() => { transfer.current = true; }}
      onChange={event => {
        const { value, selectionStart } = event.currentTarget;
        const action = (event.nativeEvent as InputEvent).inputType;
        const paste = transfer.current || action === 'insertFromPaste' || action === 'insertFromDrop';
        transfer.current = false;
        change({ ...draft, text: value, pasted: !!value && (paste || draft.pasted) });
        if (paste || composing.current || !project) mentions.close();
        else mentions.change(value, selectionStart);
      }}
      ref={input} onKeyDown={e => {
        if (e.nativeEvent.isComposing || composing.current || e.nativeEvent.keyCode === 229 ||
          mentions.key(e) || !sendShortcut(e, e.key === 'Enter' && defaults?.modifiedEnter)) return;
        if (e.key === 'Enter' || (e.key === 'Tab' && running && hasText)) {
          e.preventDefault();
          if (!e.repeat) submit(e.key === 'Tab' ? !queueFirst : queueFirst);
        }
      }}/>
    <ContextChips {...source} draft={draft} apply={insert} disabled={awaiting}/>
    <div className="chat-tools">
      {(project || (onOpen && tabs.length > 0)) && <Menu label={t('session.context')} className="icon-btn"
        trigger={<Icon name="plus" size={20}/>}>
        {close => <>
          {project && <button role="menuitem" disabled={awaiting} onClick={() => { close(); pick(true); }}>
            <Icon name="file"/><span className="grow">{t('home.files')}</span><kbd>@</kbd>
          </button>}
          {onOpen && tabs.map(tab => <button key={tab} role="menuitem" onClick={() => { close(); onOpen(tab); }}>
            <Icon name={tabIcons[tab]}/>{t(`panel.${tab}`)}
          </button>)}
        </>}
      </Menu>}
      {model ?? <span className="chat-worker" title={executor}><Icon name="cpu" size={17}/><span className="clip">{executor}</span></span>}
      <button className="tool-btn chat-grant" aria-label={t('session.execution') + ' · ' + t(`home.${mode}`)} title={t('session.execution')}
        aria-expanded={settings} onClick={toggle}>
        <Icon name={mode === 'read' ? 'eye' : 'shield'} size={17}/>
        <span className="clip">{t(`home.${mode}`)}</span><Icon name="down" size={13}/>
      </button>
      {running && <button type="button" className="chat-stop" aria-label={t('session.interrupt')} aria-haspopup="dialog"
        title={awaiting ? t('approval.stopHint') : t('session.interrupt') + ' · Esc'} disabled={busy} onClick={stop}/>}
      {(!running || (!awaiting && hasText)) && <button className="send"
        aria-label={t(queueFirst ? 'settings.queue' : 'session.send')} disabled={busy || awaiting || !hasText}
        onClick={() => submit(queueFirst)}>
        <Icon name="up" size={21} width={2.4}/>
      </button>}
    </div>
  </div>;
}
