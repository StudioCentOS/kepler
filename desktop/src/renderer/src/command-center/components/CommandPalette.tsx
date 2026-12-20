import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactElement } from 'react';
import {
  Bot,
  FolderGit2,
  FolderKanban,
  Globe2,
  MessageSquare,
  Palette,
  PanelRightOpen,
  Plus,
  Puzzle,
  Search,
  Sparkles,
  Terminal,
  Workflow,
  X,
} from 'lucide-react';
import type { BrainSession, Project, Repository } from '../../../../shared/commandCenter';
import { AUTCIR_THEMES, type AutCirThemeId } from '../themes';

export type PaletteQuickAction =
  | 'new_conversation'
  | 'spawn_squad'
  | 'open_browser'
  | 'open_task_board'
  | 'toggle_terminal'
  | 'toggle_right'
  | 'add_workspace'
  | 'open_marketplace'
  | 'open_repo_study'
  | 'open_playground'
  | 'open_herdr_fleet';

export interface PaletteNavOption {
  id: string;
  label: string;
  group: string;
  icon: typeof Terminal;
}

export interface CommandPaletteProps {
  open: boolean;
  navItems: PaletteNavOption[];
  projects: Project[];
  repositories: Repository[];
  conversations: BrainSession[];
  activeThemeId: AutCirThemeId;
  onClose: () => void;
  onSelectView: (viewId: string) => void;
  onSelectProject: (projectId: string) => void;
  onSelectRepository: (repo: Repository) => void;
  onSelectConversation: (session: BrainSession) => void;
  onSelectTheme: (themeId: AutCirThemeId) => void;
  onQuickAction: (action: PaletteQuickAction) => void;
}

interface PaletteEntry {
  id: string;
  section: string;
  title: string;
  meta: string;
  keywords: string;
  icon: ReactElement;
  run: () => void;
}

export function CommandPalette({
  open,
  navItems,
  projects,
  repositories,
  conversations,
  activeThemeId,
  onClose,
  onSelectView,
  onSelectProject,
  onSelectRepository,
  onSelectConversation,
  onSelectTheme,
  onQuickAction,
}: CommandPaletteProps): ReactElement | null {
  const [query, setQuery] = useState('');
  const [selectedIndex, setSelectedIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    setQuery('');
    setSelectedIndex(0);
    const prev = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    window.requestAnimationFrame(() => inputRef.current?.focus());
    return () => {
      prev?.focus();
    };
  }, [open]);

  const allEntries = useMemo<PaletteEntry[]>(() => {
    const quickActions: PaletteEntry[] = [
      {
        id: 'act-new-conv',
        section: 'Quick Actions',
        title: 'New conversation',
        meta: 'Shift+N',
        keywords: 'new conversation chat mission start',
        icon: <Plus size={15} aria-hidden="true" />,
        run: () => onQuickAction('new_conversation'),
      },
      {
        id: 'act-spawn-squad',
        section: 'Quick Actions',
        title: 'Spawn 3-Agent Squad',
        meta: 'Action',
        keywords: 'spawn squad parallel agents herdr',
        icon: <Bot size={15} aria-hidden="true" />,
        run: () => onQuickAction('spawn_squad'),
      },
      {
        id: 'act-open-browser',
        section: 'Quick Actions',
        title: 'Open Browser',
        meta: 'Preview',
        keywords: 'open browser preview qa inspect',
        icon: <Globe2 size={15} aria-hidden="true" />,
        run: () => onQuickAction('open_browser'),
      },
      {
        id: 'act-toggle-terminal',
        section: 'Quick Actions',
        title: 'Toggle Terminal',
        meta: 'Cmd+J',
        keywords: 'toggle terminal shell herdr console',
        icon: <Terminal size={15} aria-hidden="true" />,
        run: () => onQuickAction('toggle_terminal'),
      },
      {
        id: 'act-toggle-right',
        section: 'Quick Actions',
        title: 'Toggle Review Panel',
        meta: 'Cmd+.',
        keywords: 'toggle review artifact panel right inspector',
        icon: <PanelRightOpen size={15} aria-hidden="true" />,
        run: () => onQuickAction('toggle_right'),
      },
      {
        id: 'act-task-board',
        section: 'Quick Actions',
        title: 'Task board',
        meta: 'Kanban',
        keywords: 'task board kanban cards tasks goals tree live whiteboard',
        icon: <Workflow size={15} aria-hidden="true" />,
        run: () => onQuickAction('open_task_board'),
      },
      {
        id: 'act-add-workspace',
        section: 'Quick Actions',
        title: 'Add workspace',
        meta: 'Onboarding',
        keywords: 'add workspace clone attach repository folder',
        icon: <FolderGit2 size={15} aria-hidden="true" />,
        run: () => onQuickAction('add_workspace'),
      },
      {
        id: 'act-marketplace',
        section: 'Quick Actions',
        title: 'Plugins & Customizations',
        meta: 'Plugins',
        keywords: 'plugins customizations marketplace integrations store',
        icon: <Puzzle size={15} aria-hidden="true" />,
        run: () => onQuickAction('open_marketplace'),
      },
      {
        id: 'act-repo-study',
        section: 'Quick Actions',
        title: 'Skills & Rules',
        meta: 'Customizations',
        keywords: 'skills rules repo study lessons memory knowledge',
        icon: <Sparkles size={15} aria-hidden="true" />,
        run: () => onQuickAction('open_repo_study'),
      },
      {
        id: 'act-playground',
        section: 'Quick Actions',
        title: 'Custom Agents & Herdr CLIs',
        meta: 'Customizations',
        keywords: 'custom agents playground parallel grid herdr clis fleet',
        icon: <Bot size={15} aria-hidden="true" />,
        run: () => onQuickAction('open_playground'),
      },
      {
        id: 'act-herdr-fleet',
        section: 'Quick Actions',
        title: 'Automations & Mandates',
        meta: 'Automations',
        keywords: 'automations workflows mandates approvals daemon',
        icon: <Workflow size={15} aria-hidden="true" />,
        run: () => onQuickAction('open_herdr_fleet'),
      },
    ];

    const views: PaletteEntry[] = navItems.map((item) => {
      const Icon = item.icon;
      return {
        id: `view-${item.id}`,
        section: 'Views',
        title: item.label,
        meta: item.group,
        keywords: `${item.label} ${item.group} ${item.id}`.toLowerCase(),
        icon: <Icon size={15} aria-hidden="true" />,
        run: () => onSelectView(item.id),
      };
    });

    const projectEntries: PaletteEntry[] = projects.map((project) => ({
      id: `proj-${project.id}`,
      section: 'Projects',
      title: project.name,
      meta: project.status,
      keywords: `project ${project.name} ${project.description ?? ''}`.toLowerCase(),
      icon: <FolderKanban size={15} aria-hidden="true" />,
      run: () => onSelectProject(project.id),
    }));

    const repoEntries: PaletteEntry[] = repositories.map((repo) => ({
      id: `repo-${repo.id}`,
      section: 'Workspaces',
      title: repo.fullName || repo.name,
      meta: repo.defaultBranch || 'workspace',
      keywords: `workspace repository repo ${repo.fullName} ${repo.name} ${repo.localPath ?? ''}`.toLowerCase(),
      icon: <FolderGit2 size={15} aria-hidden="true" />,
      run: () => onSelectRepository(repo),
    }));

    const convEntries: PaletteEntry[] = conversations.slice(0, 24).map((session) => ({
      id: `conv-${session.id}`,
      section: 'Conversations',
      title: session.title || 'Untitled conversation',
      meta: session.status,
      keywords: `conversation chat session ${session.title} ${session.status}`.toLowerCase(),
      icon: <MessageSquare size={15} aria-hidden="true" />,
      run: () => onSelectConversation(session),
    }));

    const themeEntries: PaletteEntry[] = AUTCIR_THEMES.map((theme) => ({
      id: `theme-${theme.id}`,
      section: 'Themes',
      title: `Theme: ${theme.name}`,
      meta: theme.id === activeThemeId ? 'Active' : theme.family,
      keywords: `theme color ${theme.name} ${theme.family} ${theme.mode}`.toLowerCase(),
      icon: <Palette size={15} aria-hidden="true" />,
      run: () => onSelectTheme(theme.id),
    }));

    return [...quickActions, ...views, ...projectEntries, ...repoEntries, ...convEntries, ...themeEntries];
  }, [
    navItems,
    projects,
    repositories,
    conversations,
    activeThemeId,
    onQuickAction,
    onSelectView,
    onSelectProject,
    onSelectRepository,
    onSelectConversation,
    onSelectTheme,
  ]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return allEntries;
    const tokens = q.split(/\s+/).filter(Boolean);
    return allEntries.filter((entry) => {
      const hay = `${entry.title} ${entry.meta} ${entry.section} ${entry.keywords}`.toLowerCase();
      return tokens.every((t) => hay.includes(t));
    });
  }, [allEntries, query]);

  useEffect(() => {
    setSelectedIndex((idx) => (filtered.length === 0 ? 0 : Math.min(idx, filtered.length - 1)));
  }, [filtered.length]);

  if (!open) return null;

  const activeEntry = filtered[selectedIndex];

  const grouped: Array<{ section: string; items: Array<{ entry: PaletteEntry; flatIndex: number }> }> = [];
  const sectionIndex = new Map<string, number>();
  filtered.forEach((entry, flatIndex) => {
    const existing = sectionIndex.get(entry.section);
    if (existing === undefined) {
      sectionIndex.set(entry.section, grouped.length);
      grouped.push({ section: entry.section, items: [{ entry, flatIndex }] });
    } else {
      grouped[existing].items.push({ entry, flatIndex });
    }
  });

  function executeEntry(entry: PaletteEntry): void {
    entry.run();
    onClose();
  }

  function handleKeyDown(e: KeyboardEvent<HTMLDivElement>): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      onClose();
      return;
    }
    if (filtered.length === 0) return;
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setSelectedIndex((prev) => (prev + 1) % filtered.length);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setSelectedIndex((prev) => (prev - 1 + filtered.length) % filtered.length);
    } else if (e.key === 'Home') {
      e.preventDefault();
      setSelectedIndex(0);
    } else if (e.key === 'End') {
      e.preventDefault();
      setSelectedIndex(filtered.length - 1);
    } else if (e.key === 'Enter' && activeEntry) {
      e.preventDefault();
      executeEntry(activeEntry);
    }
  }

  return (
    <div className="kp-palette-backdrop" onClick={onClose} role="presentation">
      <div
        className="kp-palette"
        role="dialog"
        aria-modal="true"
        aria-label="Command Palette"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={handleKeyDown}
      >
        <div className="kp-palette-input-row">
          <Search size={16} aria-hidden="true" style={{ color: 'var(--cc-text-3)', flexShrink: 0 }} />
          <input
            ref={inputRef}
            type="text"
            className="kp-palette-input"
            role="combobox"
            aria-expanded={true}
            aria-controls="kp-palette-listbox"
            aria-activedescendant={activeEntry ? `kp-pal-${activeEntry.id}` : undefined}
            aria-label="Search views, projects, conversations, workspaces, themes, or actions"
            placeholder="Jump to view, project, conversation, workspace, theme, or action..."
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelectedIndex(0);
            }}
          />
          <button
            type="button"
            className="kp-sheet-close"
            onClick={onClose}
            aria-label="Close command palette"
          >
            <X size={15} aria-hidden="true" />
          </button>
        </div>

        <div
          ref={listRef}
          id="kp-palette-listbox"
          className="kp-palette-list"
          role="listbox"
          aria-label="Command results"
        >
          {filtered.length === 0 ? (
            <div className="kp-empty-state" style={{ margin: '8px 4px', padding: '24px 16px' }}>
              <p className="kp-empty-state-title">No matching commands</p>
              <p className="kp-empty-state-desc">Try searching for a view name, a project, a theme, or an action.</p>
            </div>
          ) : (
            grouped.map((group) => (
              <div key={group.section}>
                <div className="kp-palette-section-title">{group.section}</div>
                {group.items.map(({ entry, flatIndex }) => {
                  const selected = flatIndex === selectedIndex;
                  return (
                    <button
                      key={entry.id}
                      id={`kp-pal-${entry.id}`}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      className={`kp-palette-item ${selected ? 'selected' : ''}`}
                      onMouseEnter={() => setSelectedIndex(flatIndex)}
                      onClick={() => executeEntry(entry)}
                    >
                      <span className="kp-palette-item-main">
                        {entry.icon}
                        <span className="kp-palette-item-title">{entry.title}</span>
                      </span>
                      <span className="kp-palette-item-meta">{entry.meta}</span>
                    </button>
                  );
                })}
              </div>
            ))
          )}
        </div>

        <div className="kp-palette-footer">
          <span>Arrows to move, Enter to select</span>
          <span className="cc-mono">ESC to close</span>
        </div>
      </div>
    </div>
  );
}
