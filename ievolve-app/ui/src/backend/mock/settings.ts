import type { ModelProfile, SettingsAction, SettingsData } from '../../domain/settings';
import { getLocale } from '../../i18n/language';
import { resources } from '../../i18n/resources';
import type { Result } from '../contract';

function evaluate(small: boolean): ModelProfile['results'] {
  const english = getLocale() === 'en';
  const results: ModelProfile['results'] = english ? [
    { name: 'Edit one setting' }, { name: 'Fix a compile error' },
    { name: 'Add a unit test' }, { name: 'Add a parameter' },
    { name: 'Diagnose an error' }, { name: 'Update code and docs' },
    { name: 'Rename across 3 files' }, { name: 'Split a long function', failure: 'Some tests failed' },
    { name: 'Edit 8 files at once', failure: 'Missed 2 changes' }, { name: 'Complete 30 steps', failure: 'Repeated step 22' },
  ] : [
    { name: '改一行配置' }, { name: '修一个编译错误' },
    { name: '补一个单元测试' }, { name: '给函数加一个参数' },
    { name: '按报错找到原因' }, { name: '改一处，同步改文档' },
    { name: '跨 3 个文件改名' }, { name: '拆开一个长函数', failure: '拆完有测试没过' },
    { name: '一次改 8 个文件', failure: '漏了 2 处' }, { name: '连着做 30 步', failure: '第 22 步开始重复' },
  ];
  if (small) {
    results[5]!.failure = english ? 'Skipped the docs' : '文档漏改了';
    results[6]!.failure = english ? 'Missed one reference' : '有 1 处仍用旧名';
  }
  return results;
}

export class SettingsStore {
  private preferences: SettingsData['preferences'] = {
    showHints: true, keepDrafts: false, checkTests: true, checkFormatting: true,
    reviewMemory: true, evaluatePacks: true, notifyApproval: true, notifyCompletion: false, notifyUpdates: false,
  };
  private current = 'local-coder-30b';
  private models = [
    { name: 'local-coder-30b', service: 'LM Studio', address: '127.0.0.1:1234', context: 32768, accuracy: 96, speed: 38 },
    { name: 'local-coder-14b', service: 'Ollama', address: '127.0.0.1:11434', context: 16384, accuracy: 84, speed: 64 },
  ];
  private retested = new Set<string>();

  read(): SettingsData {
    const english = getLocale() === 'en';
    const models = this.models.map(model => {
      const small = model.name === 'local-coder-14b';
      const details = small ? {
        images: english ? 'Unsupported' : '不支持', reasoning: english ? 'Low' : '低',
        tested: english ? 'Tested Dec 21' : '12 月 21 日测的',
        advice: english ? 'Best for small edits to one file. Choose another model for changes across files.'
          : '适合单个文件里的小改动。涉及多个文件时，建议选用其他模型。',
      } : {
        images: english ? 'A warning appears if you paste an image' : '不行，贴图时会提醒你', reasoning: english ? 'Medium' : '中',
        tested: english ? 'Tested Dec 23' : '12 月 23 日测的',
        advice: english ? 'Works well for edits to one or two files. Split larger tasks or choose another executor.'
          : '改一两个文件的活可以交给它。要改很多文件的，先拆小，或者交给别的执行器。',
      };
      if (this.retested.has(model.name)) details.tested = english ? 'Retested just now (demo)' : '刚刚重测（示例）';
      return {
        ...model, ...details, results: evaluate(small),
        tools: english ? 'Native support' : '原生支持', edits: english ? 'Replace snippets' : '按片段替换',
      };
    });
    return { project: 'shop-core', version: '0.1.0', current: this.current, preferences: this.preferences, models };
  }

  act(action: SettingsAction): Result {
    if (action.op === 'preference') {
      if (!Object.hasOwn(this.preferences, action.key)) return { kind: 'stale' };
      this.preferences[action.key] = action.value;
      return { kind: 'done' };
    }
    const profile = this.models.find(model => model.name === action.model);
    if (!profile) return { kind: 'stale' };
    if (action.op === 'select') this.current = profile.name;
    if (action.op === 'retest') this.retested.add(profile.name);
    if (action.op === 'address') {
      const address = action.address.trim();
      const match = /^127\.0\.0\.1:([1-9]\d{0,4})$/.exec(address);
      if (!match || Number(match[1]) > 65535) {
        return { kind: 'refused', reason: resources[getLocale()].translation.settings.addressInvalid };
      }
      // Address editing is a display-only simulation, with no connectivity check.
      profile.address = address;
    }
    return { kind: 'done' };
  }
}
