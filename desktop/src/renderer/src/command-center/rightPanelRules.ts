// Which body the right panel shows. The Workflows tab fills a dock that only exists once Workflows has been opened.
export function showsWorkflowProperties(args: { workflowsOpened: boolean; centerMode: string; panelView: string }): boolean {
  return (
    args.workflowsOpened &&
    (args.centerMode === 'workflows' || args.centerMode === 'automations') &&
    args.panelView === 'review'
  );
}
