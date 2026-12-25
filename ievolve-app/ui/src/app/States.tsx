import { ErrorGallery } from '../components/ErrorCard';
import { sections, href, type Path } from './routes';

const screens: Array<[Path, string, string?]> = [
  ['/', '首页'], ['/', '发送前确认', 'confirm'],
  ['/session/order', '开发'], ['/session/tokio', '等待审批'], ['/session/export', '网页预览'],
  ['/session/pay', '执行器中断'], ['/session/flag', '崩溃后接手'],
  ...sections.manage.map(([path, name]): [Path, string, string] => [path, name + ' · 空', 'empty']),
  ...Object.values(sections).flat().map(([path, name]): [Path, string] => [path, name]),
  ['/setup', '首次启动'], ['/setup', '沙箱不可用', 'sandbox'],
  ['/session/order', '不可信文本', 'unsafe'], ['/session/order', '长对话', 'long'], ['/session/order', '五千行改动', 'large'],
  ['/session/order', '本机模型离线', 'model'], ['/session/order', '时间用完', 'timeout'],
  ['/session/order', '沙箱未启动', 'isolation'], ['/session/order', '终端持有', 'terminal'],
  ['/monitor/delivery', '合并冲突', 'conflict'], ['/session/export', '预览失败', 'preview'],
  ['/settings/data', '更新包签名', 'signature'], ['/', '磁盘空间不足', 'disk'],
  ['/', '加载缓慢', 'slow'], ['/', '加载失败', 'failed'], ['/', '没有数据', 'empty'],
];

export default function States({ errorsOnly = false }: { errorsOnly?: boolean }) {
  if (errorsOnly) return <main className="error-sheet scroll"><ErrorGallery/></main>;
  return <main className="page scroll">
    <h1 className="h1">界面状态</h1>
    <div className="actions">{screens.map(([path, title, scene]) =>
      <a className="btn" key={title} href={href(path, scene ? { scene } : {})}>{title}</a>)}</div>
    <a href="#/dev/states?scene=errors">查看所有出错卡片</a>
    <h2 className="h2">独立窗口</h2>
    <div className="actions">
      <a className="btn" href="approval.html">审批窗</a>
      <a className="btn" href="tray.html">托盘小窗</a>
      <a className="btn" href="splash.html">开机动画</a>
    </div>
    <ErrorGallery/>
  </main>;
}
