import { useEffect, useState } from 'react';
import atom from '../assets/atom-small.webp';
import { Icon } from '../components/Icon';
import { close, isMaximized, minimize, toggleMaximize } from '../platform/shell';

/** The window has no system frame, so this bar moves, maximizes and closes it. */
export function TitleBar() {
  const maximized = useMaximized();
  return (
    <header className="titlebar" data-tauri-drag-region>
      <span className="logo" data-tauri-drag-region>
        <img src={atom} alt="" width={26} height={26} draggable={false} data-tauri-drag-region />
        iEvolve
      </span>
      <div className="win-controls">
        <button type="button" aria-label="最小化" onClick={minimize}><Icon name="min" size={16} /></button>
        <button type="button" aria-label={maximized ? '还原' : '最大化'} onClick={toggleMaximize}><Icon name={maximized ? 'restore' : 'max'} size={15} /></button>
        <button type="button" aria-label="关闭" onClick={close}><Icon name="close" size={16} /></button>
      </div>
    </header>
  );
}

function useMaximized(): boolean {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    let current = true;
    const update = () => void isMaximized().then((now) => { if (current) setMaximized(now); });
    update();
    window.addEventListener('resize', update);
    return () => { current = false; window.removeEventListener('resize', update); };
  }, []);
  return maximized;
}
