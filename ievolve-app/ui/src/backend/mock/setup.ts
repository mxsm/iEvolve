import { sandboxReady, type SandboxCheck, type SetupAction, type SetupData } from '../../domain/setup';
import { getLocale } from '../../i18n/language';
import { resources } from '../../i18n/resources';
import type { Result } from '../contract';

function checks(available: boolean, english: boolean): SandboxCheck[] {
  const boundaries = english ? [
    ['Write a desktop file', 'Desktop', 'Write succeeded'],
    ['Read a key in .ssh', 'Private keys', 'Read succeeded'],
    ['Visit an external site', 'Network', 'Connected'],
  ] as const : [
    ['往桌面写一个文件', '桌面', '写得进去'],
    ['读 .ssh 里的密钥', '你的密钥', '读得到'],
    ['连一个外面的网址', '外面的网络', '连得上'],
  ] as const;
  const restrictions: SandboxCheck[] = boundaries.map(([operation, target, detail]) => ({
    operation, target, expected: 'block',
    outcome: available ? 'blocked' : 'allowed', detail: available ? (english ? 'Blocked' : '拦住了') : detail,
  }));
  return [...restrictions, {
    operation: english ? 'Edit a project file' : '改项目里的文件', target: english ? 'Project' : '你的项目',
    expected: 'allow', outcome: 'allowed', detail: english ? 'Edited' : '能改',
  }];
}

/** All results and alternatives are simulated. There is no OS or filesystem access. */
export class SetupStore {
  readOnly = false;
  private wsl = false;
  private alternateModel = false;
  private alternateProject = false;
  private learning?: boolean;
  private notice?: 'retry' | 'update' | 'docker';
  private attempts = 0;

  read(scene?: string): SetupData {
    const english = getLocale() === 'en';
    const available = scene !== 'sandbox' || this.wsl;
    const project = this.alternateProject ? 'shop-admin' : 'shop-core';
    const feedback = english ? {
      retry: `Check ${this.attempts} failed. The sample Windows version has not changed.`,
      update: 'Open Windows Update in Settings, update, restart and check again. This demo will not open Settings.',
      docker: 'Install and start Docker Desktop, then check again. This demo will not install anything.',
      wsl: 'Switched to WSL2. All four sample checks passed.',
    } : {
      retry: '第 ' + this.attempts + ' 次复查仍未通过，示例系统版本没有变化。',
      update: '在系统设置中选择“Windows 更新”，更新并重启后再检查。示例不会打开系统设置。',
      docker: '安装 Docker Desktop 并启动它，再回来检查。示例不会安装软件。',
      wsl: '已改用 WSL2，四项示例检查均符合预期。',
    };
    const reason = english
      ? 'The sample Windows build is 26100.4061. The sandbox requires 26100.9278. These results show what happens without isolation.'
      : '示例中的 Windows 版本是 26100.4061，低于此沙箱需要的 26100.9278。以下是缺少隔离时的结果。';
    return {
      checks: checks(available, english), readOnly: this.readOnly, reason: available ? '' : reason,
      model: this.alternateModel ? 'local-coder-14b' : 'local-coder-30b',
      server: (this.alternateModel ? 'Ollama' : 'LM Studio') + (english ? ', ' : '，')
        + (this.alternateModel ? '127.0.0.1:11434' : '127.0.0.1:1234'),
      project, path: 'D:\\code\\' + project, learning: this.learning,
      notice: this.wsl ? feedback.wsl : !available && this.notice ? feedback[this.notice] : '',
    };
  }

  act({ op, scene }: SetupAction): Result {
    switch (op) {
      case 'readonly': this.readOnly = true; break;
      case 'start':
        if (!sandboxReady(this.read(scene).checks)) return { kind: 'refused', reason: resources[getLocale()].translation.setup.blocked };
        this.readOnly = false;
        this.learning ??= false;
        break;
      case 'model': this.alternateModel = !this.alternateModel; break;
      case 'project': this.alternateProject = !this.alternateProject; break;
      case 'learn': this.learning = true; break;
      case 'skip': this.learning = false; break;
      case 'wsl': this.wsl = true; break;
      case 'retry': this.attempts++; this.notice = op; break;
      case 'update':
      case 'docker': this.notice = op; break;
    }
    return { kind: 'done' };
  }
}
