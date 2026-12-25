import type { ModelProfile, SettingsAction, SettingsData } from '../../domain/settings';
import type { Result } from '../contract';

const results: ModelProfile['results'] = [
  { name: '改一行配置' }, { name: '修一个编译错误' },
  { name: '补一个单元测试' }, { name: '给函数加一个参数' },
  { name: '按报错找到原因' }, { name: '改一处，同步改文档' },
  { name: '跨 3 个文件改名' }, { name: '拆开一个长函数', failure: '拆完有测试没过' },
  { name: '一次改 8 个文件', failure: '漏了 2 处' }, { name: '连着做 30 步', failure: '第 22 步开始重复' },
];

export class SettingsStore {
  private state: SettingsData = {
    project: 'shop-core', version: '0.1.0', current: 'local-coder-30b',
    preferences: {
      showHints: true, keepDrafts: false, checkTests: true, checkFormatting: true,
      reviewMemory: true, evaluatePacks: true, notifyApproval: true, notifyCompletion: false, notifyUpdates: false,
    },
    models: [
      {
        name: 'local-coder-30b', service: 'LM Studio', address: '127.0.0.1:1234',
        context: 32768, tools: '原生支持', images: '不行，贴图时会提醒你', edits: '按片段替换', reasoning: '中',
        results, accuracy: 96, speed: 38, tested: '12 月 23 日测的',
        advice: '改一两个文件的活可以交给它。要改很多文件的，先拆小，或者交给别的执行器。',
      },
      {
        name: 'local-coder-14b', service: 'Ollama', address: '127.0.0.1:11434',
        context: 16384, tools: '原生支持', images: '不支持', edits: '按片段替换', reasoning: '低',
        results: results.map((r, i) => i === 5 ? { ...r, failure: '文档漏改了' } : i === 6 ? { ...r, failure: '有 1 处仍用旧名' } : r),
        accuracy: 84, speed: 64, tested: '12 月 21 日测的',
        advice: '适合单个文件里的小改动。涉及多个文件时，建议选用其他模型。',
      },
    ],
  };

  read(): SettingsData {
    return this.state;
  }

  act(action: SettingsAction): Result {
    if (action.op === 'preference') {
      if (!Object.hasOwn(this.state.preferences, action.key)) return { kind: 'stale' };
      this.state.preferences[action.key] = action.value;
      return { kind: 'done' };
    }
    const profile = this.state.models.find(model => model.name === action.model);
    if (!profile) return { kind: 'stale' };
    if (action.op === 'select') this.state.current = profile.name;
    if (action.op === 'retest') profile.tested = '刚刚重测（示例）';
    if (action.op === 'address') {
      const address = action.address.trim();
      const match = /^127\.0\.0\.1:([1-9]\d{0,4})$/.exec(address);
      if (!match || Number(match[1]) > 65535) {
        return { kind: 'refused', reason: '请输入 127.0.0.1 和 1 到 65535 之间的端口号，例如 127.0.0.1:1234。' };
      }
      // Address editing is a display-only simulation, with no connectivity check.
      profile.address = address;
    }
    return { kind: 'done' };
  }
}
