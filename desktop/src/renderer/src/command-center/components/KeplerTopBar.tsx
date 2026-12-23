import type { ReactElement, ReactNode } from 'react';
import {
  ArrowLeft,
  ArrowRight,
  FileText,
  Globe2,
  PanelLeftOpen,
  PanelRightClose,
  PanelRightOpen,
  Search,
  Terminal,
} from 'lucide-react';
import { ConversationMenu, type OpenConversation } from './ConversationMenu';

export interface KeplerTopBarProps {
  /** Project, team and agent switcher. */
  context?: ReactNode;
  leftOpen: boolean;
  rightOpen: boolean;
  terminalOpen: boolean;
  browserOpen: boolean;
  centerMode: string;
  title?: string;
  subtitle?: string;
  activePtyCount: number;
  canGoBack?: boolean;
  canGoForward?: boolean;
  onGoBack?: () => void;
  onGoForward?: () => void;
  /** The conversation on screen, once it exists. */
  conversation?: OpenConversation;
  onOpenReview?: () => void;
  onExpandLeft: () => void;
  onToggleRight: () => void;
  onToggleTerminal: () => void;
  /** Agents waiting for the owner. Above zero it shows as a button that lists them. */
  onToggleBrowser: () => void;
  onOpenPalette: () => void;
}

export function KeplerTopBar({
  context,
  leftOpen,
  rightOpen,
  terminalOpen,
  browserOpen,
  centerMode,
  title,
  subtitle,
  activePtyCount,
  canGoBack = false,
  canGoForward = false,
  onGoBack,
  onGoForward,
  conversation,
  onOpenReview,
  onExpandLeft,
  onToggleRight,
  onToggleTerminal,
  onToggleBrowser,
  onOpenPalette,
}: KeplerTopBarProps): ReactElement {
  const showBreadcrumbTitle = centerMode === 'agent_thread';

  return (
    <header className="kp-topbar kp-ag-topbar">
      <div className="kp-topbar-left">
        {!leftOpen && (
          <div className="kp-ag-topbar-nav">
            <button
              type="button"
              className="ag-icon-btn kp-topbar-btn"
              onClick={onExpandLeft}
              aria-label="Expand left sidebar"
              title="Show sidebar (Ctrl+B)"
            >
              <PanelLeftOpen size={15} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="ag-icon-btn kp-topbar-btn"
              onClick={onGoBack}
              disabled={!canGoBack}
              aria-label="Back"
              title="Back"
            >
              <ArrowLeft size={14} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="ag-icon-btn kp-topbar-btn"
              onClick={onGoForward}
              disabled={!canGoForward}
              aria-label="Forward"
              title="Forward"
            >
              <ArrowRight size={14} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="ag-icon-btn kp-topbar-btn"
              onClick={onOpenPalette}
              aria-label="Search commands, projects, and conversations"
              title="Search / Command Palette (Ctrl+K)"
            >
              <Search size={14} aria-hidden="true" />
            </button>
          </div>
        )}

        {context}

        {showBreadcrumbTitle && (
          <div className="kp-ag-topbar-title-wrap">
            {/* The repository and branch are one hover away: beside the title they crowded the bar. */}
            <ConversationMenu
              title={title || 'New conversation'}
              hint={subtitle ? `${title || 'New conversation'} · ${subtitle}` : undefined}
              conversation={conversation}
            />

            {onOpenReview && (
              <button
                type="button"
                className="ag-icon-btn kp-topbar-btn"
                onClick={onOpenReview}
                aria-label="Open Review and Changes"
                title="Review Changes & Artifacts"
              >
                <FileText size={14} aria-hidden="true" />
              </button>
            )}
          </div>
        )}
      </div>

      <div className="kp-topbar-right">
        {leftOpen && (
          <button
            type="button"
            className="kp-topbar-search"
            onClick={onOpenPalette}
            aria-label="Search commands, projects, and conversations"
            title="Search / Command Palette (Ctrl+K)"
          >
            <Search size={14} aria-hidden="true" />
            <span className="kp-topbar-label-hide-sm kp-topbar-keys" data-keys={/Mac/.test(navigator.platform) ? '⌘K' : 'Ctrl K'} aria-hidden="true" />
          </button>
        )}

        <button
          type="button"
          className={`ag-icon-btn kp-topbar-btn ${terminalOpen ? 'active' : ''}`}
          onClick={onToggleTerminal}
          aria-label="Toggle agent terminal"
          aria-pressed={terminalOpen}
          title={activePtyCount > 0 ? `Terminal (${activePtyCount} active) (Ctrl+J)` : 'Terminal (Ctrl+J)'}
        >
          <Terminal size={15} aria-hidden="true" />
          {activePtyCount > 0 && <span className="kp-ag-icon-dot" aria-hidden="true" />}
        </button>

        <button
          type="button"
          className={`ag-icon-btn kp-topbar-btn ${browserOpen ? 'active' : ''}`}
          onClick={onToggleBrowser}
          aria-label="Toggle preview browser"
          aria-pressed={browserOpen}
          title="Open /browser Preview"
        >
          <Globe2 size={15} aria-hidden="true" />
        </button>

        <button
          type="button"
          className={`ag-icon-btn kp-topbar-btn ${rightOpen && !browserOpen ? 'active' : ''}`}
          onClick={onToggleRight}
          aria-label={rightOpen ? 'Close side panel' : 'Open side panel'}
          aria-pressed={rightOpen && !browserOpen}
          title="Side Panel (Ctrl+.)"
        >
          {rightOpen ? <PanelRightClose size={15} aria-hidden="true" /> : <PanelRightOpen size={15} aria-hidden="true" />}
        </button>
      </div>
    </header>
  );
}
