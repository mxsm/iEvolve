import atom from '../assets/atom.webp';
import { TitleBar } from './TitleBar';

/** Placeholder until the pages are added. The text box is there to try input methods. */
export function App() {
  return (
    <div className="app">
      <TitleBar />
      <main className="placeholder">
        <img src={atom} alt="" width={150} height={150} draggable={false} />
        <h1>页面正在制作</h1>
        <p id="hint">这里还没有接上功能，可以先试试输入文字。</p>
        <textarea rows={3} aria-label="试用输入框" aria-describedby="hint" placeholder="在这里输入" spellCheck={false} />
      </main>
    </div>
  );
}
