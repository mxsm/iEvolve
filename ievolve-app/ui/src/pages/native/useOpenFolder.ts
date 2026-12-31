import { useLayoutEffect, useRef, useState } from 'react';
import { useBackend } from '../../backend/context';
import { useT } from '../../i18n';
import { actionProblem } from './Connections';

// The system picker returns no path to the webview. Only open the project the
// host has just placed at the top of the catalog, and ignore a late response.
export function useOpenFolder(select: (id: string) => void) {
  const backend = useBackend();
  const t = useT();
  const [error, report] = useState('');
  const [busy, setBusy] = useState(false);
  const active = useRef(false);
  useLayoutEffect(() => { active.current = true; return () => { active.current = false; }; }, []);
  async function browse() {
    if (busy) return;
    setBusy(true);
    report('');
    try {
      const result = await backend.act({ type: 'chooseProject' });
      if (!active.current) return;
      if (result.kind !== 'done') {
        if (result.kind !== 'refused' || result.reason.code !== 'approval_declined') report(actionProblem(t, result));
        return;
      }
      const [first] = (await backend.load('projects', {})).data;
      if (!active.current) return;
      if (!first?.id || !first.available) { report(t('nav.unavailable')); return; }
      select(first.id);
    } catch { if (active.current) report(t('common.failed')); }
    finally { if (active.current) setBusy(false); }
  }
  return { browse, busy, error, clear: () => report('') };
}
