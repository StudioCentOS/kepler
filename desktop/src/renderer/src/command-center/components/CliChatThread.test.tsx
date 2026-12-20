import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { HerdrSession } from '../../../../shared/commandCenter';
import { CliChatThread, cliChatIsLive } from './CliChatThread';

vi.mock('./HerdrXtermSurface', () => ({ HerdrXtermSurface: () => <div data-testid="screen" /> }));

function session(state: HerdrSession['state']): HerdrSession {
  return {
    id: 's1',
    paneId: 'p1',
    cliId: 'claude-code',
    cliName: 'Claude Code',
    title: 'fix it',
    workingDirectory: '/w',
    branchName: 'kepler/fix-it',
    state,
    executionMode: 'live_herdr_cli',
    terminalBuffer: [],
    createdBy: 'u1',
    createdAt: '2026-12-20T20:00:00Z',
    updatedAt: '2026-12-20T20:00:00Z',
  } as HerdrSession;
}

const noop = (): void => undefined;
function render(state: HerdrSession['state'], prompts: string[] = ['fix the bug']): string {
  return renderToStaticMarkup(
    <CliChatThread
      session={session(state)}
      prompts={prompts}
      canManage
      onSendKey={noop}
      onSendPrompt={noop}
      onStop={noop}
      onOpenTerminal={noop}
      onNewChat={noop}
      onSession={noop}
    />,
  );
}

describe('a conversation with the selected CLI', () => {
  it('shows what the owner said, the CLI name, its state and its screen', () => {
    const out = render('running');
    expect(out).toContain('fix the bug');
    expect(out).toContain('Claude Code');
    expect(out).toContain('Working');
    expect(out).toContain('data-testid="screen"');
    expect(out).toContain('Stop');
  });

  it('turns a question of the CLI into buttons, and only then', () => {
    const asking = render('awaiting_input');
    expect(asking).toContain('Claude Code is waiting for an answer');
    for (const label of ['Yes', 'No', 'Enter', 'Esc']) expect(asking).toContain(`>${label}</button>`.replace('>', ''));
    expect(render('running')).not.toContain('is waiting for an answer');
  });

  it('keeps a CLI that finished its turn in the conversation', () => {
    const out = render('completed');
    expect(out).toContain('Finished its turn');
    expect(out).toContain('Stop');
    expect(out).not.toContain('New chat');
  });

  it('offers a new chat, not a stop, once the CLI is gone', () => {
    const out = render('stopped');
    expect(out).toContain('New chat');
    expect(out).not.toContain('>Stop<');
  });

  it('keeps talking to a live session and starts a new one only after it ends', () => {
    expect(['starting', 'running', 'idle', 'awaiting_input', 'completed'].every((s) => cliChatIsLive(s as HerdrSession['state']))).toBe(true);
    expect(['failed', 'stopped', 'disconnected', 'runtime_unavailable'].some((s) => cliChatIsLive(s as HerdrSession['state']))).toBe(false);
  });
});
