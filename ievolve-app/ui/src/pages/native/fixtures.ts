import type { ModelDetails, NativeConnections, NativeProvider, ProviderStatus } from '../../domain/generated';

// Shared by runtime adapter tests. The production pages only read host views.
export function cloudProfile(name: string, destination: NativeProvider = 'openai'): ModelDetails {
  return {
    name, destination, defaultEffort:destination === 'openai' ? 'medium' : 'high',
    efforts: destination === 'openai' ? ['none','low','medium','high','xhigh','max'] : ['none','low','high','max'],
    images:true, tools:true, context:'1000000', results:null,
  };
}

export function status(provider: NativeProvider, granted = true, hasKey = true): ProviderStatus {
  return { provider, granted, hasKey, configured:granted && hasKey, importedAt:null,
    defaultModel:provider === 'openai' ? 'gpt-6.1-terra' : 'deepseek-flash', host:'api.' + provider + '.com',
    next:!granted ? 'grant' : !hasKey ? 'import' : null, reason:null,
    operations:[granted ? 'revoke' : 'grant', ...(hasKey ? ['remove' as const] : []),
      ...(granted ? hasKey ? ['test','replace'] as const : ['import'] as const : [])],
  };
}

export function connections(project: string, profiles?: ModelDetails[], providers = [status('openai'),status('deepseek')]): NativeConnections {
  return {project, revision:'connections', providers, profiles:profiles ?? providers.map(p => cloudProfile(p.defaultModel,p.provider))};
}
