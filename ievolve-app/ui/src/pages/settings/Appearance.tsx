import { usePreferences } from '../../app/preferences';
import { setTheme, useTheme } from '../../app/theme';
import { Segmented, Switch } from '../../components/ui';
import './appearance.css';

export function Appearance() {
  const { size, calm, startup, update } = usePreferences();
  const theme = useTheme();
  return <section className="appearance" aria-label="外观">
    <h2 className="h2">外观</h2>
    <div><span className="grow">主题</span>
      <Segmented label="主题" options={[[ 'system', '跟随系统' ], ['dark', '深色'], ['light', '浅色']]}
        value={theme} onChange={setTheme}/>
    </div>
    <div><span className="grow">字号</span>
      <Segmented label="字号" options={[['small', '小'], ['normal', '标准'], ['large', '大']]}
        value={size} onChange={value => update({ size: value })}/>
    </div>
    <div><span className="grow">减少动画<p className="small mute">系统已要求减少动画时，始终遵循系统设置。</p></span>
      <Switch on={calm} label="减少动画" onChange={value => update({ calm: value })}/>
    </div>
    <div><span className="grow">开机动画<p className="small mute">下次打开应用时生效，播放时按任意键可跳过。</p></span>
      <Switch on={startup} label="开机动画" onChange={value => update({ startup: value })}/>
    </div>
  </section>;
}
