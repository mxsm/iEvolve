import { useState, type RefObject } from 'react';
import { useT } from '../i18n';
import { IconButton } from './ui';

/** Leave dictation to Windows. The webview never requests microphone access. */
export function VoiceHelp({ input }: {input: RefObject<HTMLTextAreaElement | null>}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return <div className="voice-help" onBlur={e => {
    if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false);
  }} onKeyDown={e => {
    if (e.key === 'Escape' && open) {
      e.stopPropagation();
      setOpen(false);
    }
  }}>
    <IconButton icon="mic" size={16} label={t('nav.voice')} title={t('nav.voiceTip')}
      aria-expanded={open} onClick={() => setOpen(!open)}/>
    {open && <button className="voice-tip" onClick={() => { setOpen(false); input.current?.focus(); }}>
      {t('nav.voiceTip')}
    </button>}
  </div>;
}
