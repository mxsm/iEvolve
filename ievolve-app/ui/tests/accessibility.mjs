import axe from 'axe-core';

/** Analyze the whole document in Edge with axe's default rules and no exclusions. */
export async function accessibility(page, label) {
  if (!await page.evaluate(() => Boolean(window.axe))) {
    await page.addScriptTag({ content: axe.source });
  }
  const report = await page.evaluate(async () => {
    const result = await window.axe.run(document);
    return {
      passed: result.passes.length,
      incomplete: result.incomplete.map(rule => rule.id),
      violations: result.violations.map(({ id, impact, help, helpUrl, nodes }) => ({
        id, impact, help, helpUrl,
        nodes: nodes.map(({ target, failureSummary }) => ({ target, failureSummary })),
      })),
    };
  });
  const blocking = report.violations.filter(rule => ['critical', 'serious'].includes(rule.impact));
  if (blocking.length) {
    const details = blocking.map(rule => [
      `[${rule.impact}] ${rule.id}: ${rule.help} (${rule.helpUrl})`,
      ...rule.nodes.map(node => `  ${node.target.join(' > ')}\n  ${node.failureSummary}`),
    ].join('\n'));
    throw new Error(`Accessibility check failed for ${label}\n${details.join('\n')}`);
  }
  return report;
}
