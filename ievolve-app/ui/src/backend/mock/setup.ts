import { type SetupAction, type SetupData } from '../../domain/setup';
import { getLocale } from '../../i18n/language';
import type { Result } from '../contract';
export class SetupStore {
  readOnly = false;
  private alternateModel = false;
  private alternateProject = false;
  private learning?: boolean;
  read(_scene?: string): SetupData {
    const english = getLocale() === 'en';
    const project = this.alternateProject ? 'shop-admin' : 'shop-core';
    return {
      readOnly: this.readOnly,
      model: this.alternateModel ? 'local-coder-14b' : 'local-coder-30b',
      server: (this.alternateModel ? 'Ollama' : 'LM Studio') + (english ? ', ' : '，')
        + (this.alternateModel ? '127.0.0.1:11434' : '127.0.0.1:1234'),
      project, path: 'D:\\code\\' + project, learning: this.learning,
    };
  }

  act({ op }: SetupAction): Result {
    switch (op) {
      case 'readonly': this.readOnly = true; break;
      case 'start':
        this.readOnly = false;
        this.learning ??= false;
        break;
      case 'model': this.alternateModel = !this.alternateModel; break;
      case 'project': this.alternateProject = !this.alternateProject; break;
      case 'learn': this.learning = true; break;
      case 'skip': this.learning = false; break;
    }
    return { kind: 'done' };
  }
}
