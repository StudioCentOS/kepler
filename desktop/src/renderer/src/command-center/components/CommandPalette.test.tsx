import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { CommandPalette } from './CommandPalette';

const props = {
  open: true,
  navItems: [],
  projects: [],
  repositories: [],
  conversations: [],
  activeThemeId: 'dark' as never,
  onClose: vi.fn(),
  onSelectView: vi.fn(),
  onSelectProject: vi.fn(),
  onSelectRepository: vi.fn(),
  onSelectConversation: vi.fn(),
  onSelectTheme: vi.fn(),
  onQuickAction: vi.fn(),
};

it('lists the Task board, so Ctrl+K finds it', () => {
  const html = renderToStaticMarkup(<CommandPalette {...props} />);
  expect(html).toContain('Task board');
});

it('lists every project, archived or without a run, because they are the only ones the owner has', () => {
  const project = { id: 'p1', name: 'OpenVidia', status: 'archived', description: '' } as never;
  const html = renderToStaticMarkup(<CommandPalette {...props} projects={[project]} />);
  expect(html).toContain('OpenVidia');
});
