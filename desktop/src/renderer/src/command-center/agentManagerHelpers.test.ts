import { test } from 'vitest';
import assert from 'node:assert/strict';
import {
  buildPlanArtifactSections,
  detectComposerTrigger,
  filterMentions,
  filterSlashWorkflows,
  formatRelativeTime,
  groupMissionsByWorkspace,
  withStreamConversations,
  groupPlanStepsByLane,
  projectChatTarget,
  starterPromptsForVertical,
  toneForStatus,
} from './agentManagerHelpers';
import type {
  Project,
  Approval,
  ClosedLoopWorkflow,
  EngineeringVertical,
  HerdrCliProfile,
  OrchestrationPlan,
  OrchestrationStep,
  PortfolioSignal,
  Repository,
} from '../../../shared/commandCenter';

test('toneForStatus maps healthy, warning, and failure states accurately', () => {
  assert.equal(toneForStatus('connected'), 'ok');
  assert.equal(toneForStatus('ready'), 'ok');
  assert.equal(toneForStatus('awaiting_authorization'), 'warn');
  assert.equal(toneForStatus('not_installed'), 'danger');
  assert.equal(toneForStatus('planning'), 'info');
});

test('formatRelativeTime formats seconds, minutes, hours, and days cleanly', () => {
  const now = Date.parse('2026-12-02T12:00:00.000Z');
  assert.equal(formatRelativeTime('2026-12-02T11:59:30.000Z', now), 'now');
  assert.equal(formatRelativeTime('2026-12-02T11:45:00.000Z', now), '15m ago');
  assert.equal(formatRelativeTime('2026-12-02T09:00:00.000Z', now), '3h ago');
  assert.equal(formatRelativeTime('2026-11-30T12:00:00.000Z', now), '2d ago');
});

test('detectComposerTrigger detects / slash workflows and @ mentions accurately', () => {
  assert.deepEqual(detectComposerTrigger('/sec'), { kind: '/', query: 'sec', startIndex: 0 });
  assert.equal(detectComposerTrigger('/sec with space'), null);
  assert.deepEqual(detectComposerTrigger('look at this /rev'), { kind: '/', query: 'rev', startIndex: 13 });
  assert.deepEqual(detectComposerTrigger('/one /two /th'), { kind: '/', query: 'th', startIndex: 10 });
  assert.equal(detectComposerTrigger('open src/main'), null);
  assert.equal(detectComposerTrigger('read /home/me'), null);
  assert.deepEqual(detectComposerTrigger('Route to @claud'), { kind: '@', query: 'claud', startIndex: 9 });
  assert.deepEqual(detectComposerTrigger('@v04'), { kind: '@', query: 'v04', startIndex: 0 });
  assert.equal(detectComposerTrigger('normal text without triggers'), null);
});

test('filterSlashWorkflows and filterMentions narrow matches cleanly', () => {
  const slashMatches = filterSlashWorkflows('security-audit');
  assert.equal(slashMatches.length, 1);
  assert.equal(slashMatches[0].command, '/security-audit');

  const broadSecMatches = filterSlashWorkflows('security');
  assert.ok(broadSecMatches.some((w) => w.command === '/security-audit'));

  const verticals = [{ id: 'v04-security', code: 'V04', name: 'Security Engineering' }] as EngineeringVertical[];
  const clis = [{ id: 'claude-code', name: 'Claude Code', supportsSessionResume: true }] as HerdrCliProfile[];
  const repos = [{ id: 'r1', fullName: 'autcir/core', provider: 'github' }] as Repository[];

  const claudeMatches = filterMentions('claude', verticals, clis, repos);
  assert.equal(claudeMatches.length, 1);
  assert.equal(claudeMatches[0].kind, 'cli');
  assert.equal(claudeMatches[0].id, 'claude-code');
});

test('groupPlanStepsByLane and buildPlanArtifactSections organize DAG lanes and CLI routing', () => {
  const steps = [
    { id: 's1', order: 1, lane: 0, verticalId: 'v04-security', title: 'Audit RBAC', status: 'ready', dependsOnStepIds: [], riskLevel: 'medium' },
    { id: 's2', order: 2, lane: 1, verticalId: 'v02-backend', title: 'API rotation', status: 'pending', dependsOnStepIds: ['s1'], riskLevel: 'medium' },
    { id: 's3', order: 3, lane: 1, verticalId: 'v03-frontend', title: 'Session guard', status: 'pending', dependsOnStepIds: ['s1'], riskLevel: 'low' },
  ] as unknown as OrchestrationStep[];

  const lanes = groupPlanStepsByLane(steps);
  assert.equal(lanes.length, 2);
  assert.equal(lanes[0].lane, 0);
  assert.equal(lanes[1].steps.length, 2);

  const plan = { id: 'pln-1', objective: 'JWT Rotation', stage: 'planning', steps } as OrchestrationPlan;
  const cliMap = new Map<string, HerdrCliProfile>([
    ['opencode', { id: 'opencode', name: 'OpenCode' } as HerdrCliProfile],
    ['claude-code', { id: 'claude-code', name: 'Claude Code' } as HerdrCliProfile],
  ]);
  const sections = buildPlanArtifactSections(plan, null, { 'v04-security': 'opencode' }, cliMap);
  assert.equal(sections.length, 3);
  assert.match(sections[1].lines[0], /OpenCode/);
});

test('starterPromptsForVertical returns security-specific prompts for V04 Security', () => {
  const secVertical = {
    id: 'v04-security',
    code: 'V04',
    name: 'Security',
  } as EngineeringVertical;
  const prompts = starterPromptsForVertical(secVertical);
  assert.equal(prompts.length, 3);
  assert.match(prompts[0].label, /Security/i);
});

test('groupMissionsByWorkspace assigns workflows and plans into matching repositories and fallback workspace', () => {
  const repos = [
    { id: 'repo-1', projectId: 'prj-1', fullName: 'autcir/platform', provider: 'github' },
  ] as Repository[];
  const workflows = [
    {
      id: 'wf-1',
      title: 'Fix auth middleware',
      repositoryId: 'repo-1',
      repositoryFullName: 'autcir/platform',
      currentStage: 'awaiting_authorization',
      stageHistory: [{ stage: 'signal_detected' }],
      createdAt: '2026-12-02T10:00:00.000Z',
      updatedAt: '2026-12-02T10:05:00.000Z',
    },
  ] as ClosedLoopWorkflow[];
  const plans = [
    {
      id: 'pln-1',
      objective: 'Add OTLP metrics',
      stage: 'planning',
      steps: [{ id: 's1' }, { id: 's2' }],
      createdAt: '2026-12-02T11:00:00.000Z',
      updatedAt: '2026-12-02T11:00:00.000Z',
    },
  ] as OrchestrationPlan[];

  const groups = groupMissionsByWorkspace(repos, workflows, plans);
  assert.equal(groups.length, 2);
  assert.equal(groups[0].name, 'autcir/platform');
  assert.equal(groups[1].name, 'Kepler Workspace');
});

test('a project with an attached folder is one group, and its folder items land in it', () => {
  const projects = [{ id: 'p1', name: 'salernos' }] as never;
  const repos = [
    { id: 'r1', fullName: 'local/salernos', projectId: 'p1', provider: 'local' },
    { id: 'r2', fullName: 'local/loose', projectId: 'gone', provider: 'local' },
  ] as never;
  const workflows = [
    { id: 'w1', title: 'fix', repositoryId: 'r1', repositoryFullName: 'local/salernos', currentStage: 'plan', stageHistory: [], createdAt: '2026-12-14T00:00:00Z' },
  ] as never;

  const groups = groupMissionsByWorkspace(repos, workflows, [], '', projects);

  assert.deepEqual(groups.map((g) => g.name), ['salernos', 'local/loose']);
  assert.equal(groups[0]!.repositoryId, 'r1');
  assert.deepEqual(groups[0]!.missions.map((m) => m.id), ['w1']);
  // The folder name still finds its project in the filter.
  assert.deepEqual(
    groupMissionsByWorkspace(repos, [], [], 'local/salernos', projects).map((g) => g.name),
    ['salernos'],
  );
});

test('pressing a project opens its latest chat, never a plan, and nothing when it has no chat', () => {
  const mission = (id: string, kind: 'chat' | 'plan' | 'workflow', timestamp: string) => ({
    id,
    kind,
    title: id,
    status: 'done',
    subtitle: '',
    timestamp,
  });
  const group = (missions: ReturnType<typeof mission>[]) => ({ id: 'g', name: 'Atlas', projectId: 'p', missions });
  assert.deepEqual(
    projectChatTarget(
      group([
        mission('old', 'chat', '2026-12-20T10:00:00Z'),
        mission('plan-new', 'plan', '2026-12-21T10:00:00Z'),
        mission('new', 'chat', '2026-12-21T09:00:00Z'),
      ]),
    ),
    { kind: 'chat', id: 'new' },
  );
  assert.equal(projectChatTarget(group([mission('plan', 'plan', '2026-12-21T10:00:00Z')])), null);
  assert.equal(projectChatTarget(group([])), null);
  assert.deepEqual(projectChatTarget(group([mission('only', 'chat', 'not a date')])), { kind: 'chat', id: 'only' });
});

test('workflow subtitle says "1 step" for one entry and "2 steps" for two', () => {
  const repos = [] as Repository[];
  const plans = [] as OrchestrationPlan[];
  const wfOne = {
    id: 'wf-1',
    title: 'Single step',
    repositoryFullName: 'a/b',
    currentStage: 'done',
    stageHistory: [{}],
    createdAt: '2026-12-02T10:00:00.000Z',
  } as unknown as ClosedLoopWorkflow;
  const wfTwo = {
    id: 'wf-2',
    title: 'Two steps',
    repositoryFullName: 'a/b',
    currentStage: 'done',
    stageHistory: [{}, {}],
    createdAt: '2026-12-02T10:00:00.000Z',
  } as unknown as ClosedLoopWorkflow;

  assert.equal(groupMissionsByWorkspace(repos, [wfOne], plans)[0].missions[0].subtitle, '1 step');
  assert.equal(groupMissionsByWorkspace(repos, [wfTwo], plans)[0].missions[0].subtitle, '2 steps');
});

test('a conversation begun outside the page is listed under its project, once', () => {
  const projects = [{ id: 'p1', name: 'Shop' }] as Project[];
  const own = [{ id: 'a', title: 'Mine', projectId: 'p1', status: 'active' as const, messages: [], createdAt: '2026-01-01T00:00:00Z', updatedAt: '2026-01-01T00:00:00Z' }];
  const at = '2026-01-02T00:00:00Z';
  const all = withStreamConversations(own, [
    { sessionId: 'a', lastTurnAt: at, preview: 'the same one', projectId: 'p1' },
    { sessionId: 'stream-1a2b', lastTurnAt: at, preview: 'fix the discount', projectId: 'p1' },
  ]);
  const [shop] = groupMissionsByWorkspace([], [], [], '', projects, all);
  assert.deepEqual(shop.missions.map((m) => [m.id, m.title]), [['stream-1a2b', 'fix the discount'], ['a', 'Mine']]);
});
