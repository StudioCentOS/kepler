import {
  cloneElement,
  isValidElement,
  useEffect,
  useRef,
  useState,
  type ReactElement,
  type ReactNode,
} from 'react';
import { ArrowLeft, ArrowUp, Loader2, Maximize2, MessageSquarePlus, Minimize2, PanelRightClose } from 'lucide-react';
import type { AgentRun, Project } from '../../../../shared/commandCenter';
import type { AgentRow } from '../agentStatus';
import { api, streamBrainTurn } from '../apiClient';
import type { AdaptiveRightContext } from '../workspaceLayout';
import { lazyPage } from '../lazyPage';
import { TeamSwarmSection } from './TeamSwarmSection';
import { useTeamSwarm } from '../useTeamSwarm';

/** The panel shows the swarm; Review and the side question open over it with a way back. */
const SwarmHome = lazyPage(() => import('./swarm/SwarmHome').then((m) => m.SwarmHome));

/** How long the panel takes to slide away: what it shows leaves with it, not before. */
const SLIDE_MS = 300;

export type RightPanelView = 'home' | 'review' | 'side_question';

export interface KeplerRightSidebarProps {
  open: boolean;
  width: number;
  browserOpen: boolean;
  context: AdaptiveRightContext;
  projects: Project[];
  /** Every agent worth a row, for all projects: the same rows the project dots are drawn from. */
  agentRows: AgentRow[];
  runs: AgentRun[];
  selectedVerticalId: string;
  fullscreen?: boolean;
  requestedPanelView?: RightPanelView;
  panelViewRevision?: number;
  sideQuestionTrigger?: { text: string; rev: number } | null;
  inspectorContent: ReactNode;
  browserContent: ReactNode;
  onToggleFullscreen?: () => void;
  onClose: () => void;
  onCloseBrowser?: () => void;
  /** A terminal session opens on the Agents screen. */
  onOpenAgents: () => void;
  onOpenBoard: () => void;
}

interface SideQuestionMessage {
  id: string;
  role: 'user' | 'assistant';
  content: string;
}

export function KeplerRightSidebar({
  open,
  width,
  browserOpen,
  context,
  projects,
  agentRows,
  runs,
  selectedVerticalId,
  fullscreen: controlledFullscreen,
  requestedPanelView,
  panelViewRevision,
  sideQuestionTrigger,
  inspectorContent,
  browserContent,
  onToggleFullscreen,
  onClose,
  onCloseBrowser,
  onOpenAgents,
  onOpenBoard,
}: KeplerRightSidebarProps): ReactElement {
  const [localFullscreen, setLocalFullscreen] = useState(false);
  const isFullscreen = controlledFullscreen ?? localFullscreen;
  const toggleFullscreen = () => {
    if (onToggleFullscreen) onToggleFullscreen();
    else setLocalFullscreen((v) => !v);
  };

  const [panelView, setPanelView] = useState<RightPanelView>('home');
  // A closed panel draws nothing: its faces and its hive cost more than the rest of the first screen.
  const [sliding, setSliding] = useState(false);
  useEffect(() => {
    if (!open) return;
    return () => setSliding(true);
  }, [open]);
  useEffect(() => {
    if (!sliding) return;
    const timer = setTimeout(() => setSliding(false), SLIDE_MS);
    return () => clearTimeout(timer);
  }, [sliding]);

  const fullscreenBtnRef = useRef<HTMLButtonElement | null>(null);
  const lastViewRevRef = useRef<number | undefined>(panelViewRevision);
  const wasOpenRef = useRef(open);

  useEffect(() => {
    if (panelViewRevision !== undefined && panelViewRevision !== lastViewRevRef.current) {
      lastViewRevRef.current = panelViewRevision;
      if (requestedPanelView) {
        setPanelView(requestedPanelView);
      }
    }
  }, [panelViewRevision, requestedPanelView]);

  useEffect(() => {
    if (!open && wasOpenRef.current) {
      setLocalFullscreen(false);
    } else if (open && !wasOpenRef.current && !browserOpen) {
      if (requestedPanelView && panelViewRevision !== lastViewRevRef.current) {
        setPanelView(requestedPanelView);
      } else {
        setPanelView('home');
      }
    }
    wasOpenRef.current = open;
  }, [open, browserOpen, requestedPanelView, panelViewRevision]);


  useEffect(() => {
    if (!isFullscreen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        if (onToggleFullscreen) onToggleFullscreen();
        else setLocalFullscreen(false);
        requestAnimationFrame(() => fullscreenBtnRef.current?.focus());
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [isFullscreen, onToggleFullscreen]);

  const currentProjectId = context.currentProject?.id;
  const currentRepoId = context.primaryRepo?.id;

  // Ephemeral Side Question state (real Kepler Central Brain query without polluting main conversation)
  const [sideQInput, setSideQInput] = useState('');
  const [sideQMessages, setSideQMessages] = useState<SideQuestionMessage[]>([]);
  const [sideQStreaming, setSideQStreaming] = useState(false);
  const [sideQLiveDelta, setSideQLiveDelta] = useState('');
  const [sideQSessionId, setSideQSessionId] = useState<string | null>(null);
  const sideQAbortRef = useRef<AbortController | null>(null);

  useEffect(() => {
    return () => {
      sideQAbortRef.current?.abort();
    };
  }, []);

  const lastSideQRevRef = useRef<number>(0);
  useEffect(() => {
    if (!sideQuestionTrigger || sideQuestionTrigger.rev === lastSideQRevRef.current) return;
    lastSideQRevRef.current = sideQuestionTrigger.rev;
    if (sideQuestionTrigger.text.trim()) {
      void askSideQuestion(sideQuestionTrigger.text);
    } else {
      setPanelView('side_question');
    }
  }, [sideQuestionTrigger]);

  async function askSideQuestion(questionText: string): Promise<void> {
    const trimmed = questionText.trim();
    if (!trimmed || sideQStreaming) return;
    setSideQInput('');
    setPanelView('side_question');
    setSideQMessages((prev) => [...prev, { id: `sq-u-${Date.now()}`, role: 'user', content: trimmed }]);
    setSideQStreaming(true);
    setSideQLiveDelta('');

    try {
      let sid = sideQSessionId;
      if (!sid) {
        const created = await api.createBrainSession({
          title: `Side Question · ${trimmed.slice(0, 42)}`,
          projectId: currentProjectId,
        });
        sid = created.session.id;
        setSideQSessionId(sid);
      }

      sideQAbortRef.current?.abort();
      const ctrl = new AbortController();
      sideQAbortRef.current = ctrl;

      await streamBrainTurn(
        {
          sessionId: sid,
          prompt: trimmed,
          projectId: currentProjectId,
          repositoryId: currentRepoId,
          verticalId: selectedVerticalId || undefined,
          mode: 'plan',
          includeBestPractices: true,
        },
        {
          onDelta: (delta) => setSideQLiveDelta((prev) => prev + delta),
          onDone: (turn) => {
            setSideQLiveDelta('');
            setSideQMessages((prev) => [
              ...prev,
              { id: turn.id || `sq-a-${Date.now()}`, role: 'assistant', content: turn.content },
            ]);
            setSideQStreaming(false);
          },
          onError: (errMsg) => {
            setSideQLiveDelta('');
            setSideQMessages((prev) => [
              ...prev,
              { id: `sq-e-${Date.now()}`, role: 'assistant', content: `Error: ${errMsg}` },
            ]);
            setSideQStreaming(false);
          },
        },
        ctrl.signal,
      );
      setSideQStreaming(false);
    } catch (err) {
      setSideQLiveDelta('');
      setSideQMessages((prev) => [
        ...prev,
        {
          id: `sq-e-${Date.now()}`,
          role: 'assistant',
          content: err instanceof Error ? err.message : 'Side question failed.',
        },
      ]);
      setSideQStreaming(false);
    }
  }

  // Hooks first: the browser branch below returns early, and a hook after it would be skipped.
  // TeamSwarm is asked only while its section can be seen: panel open, on its home, browser not covering it.
  const teamSwarm = useTeamSwarm(open && panelView === 'home' && !browserOpen);

  if (browserOpen && open) {
    const enhancedBrowser = isValidElement(browserContent)
      ? cloneElement(
          browserContent as ReactElement<{
            isFullscreen?: boolean;
            onToggleFullscreen?: () => void;
            onBackToLauncher?: () => void;
          }>,
          {
            isFullscreen,
            onToggleFullscreen: toggleFullscreen,
            onBackToLauncher: () => {
              if (onCloseBrowser) onCloseBrowser();
              setPanelView('home');
            },
          },
        )
      : browserContent;

    return (
      <aside
        className={`kp-right kp-ag-right open kp-ag-right-browser${isFullscreen ? ' is-fullscreen' : ''}`}
        style={{ width: isFullscreen ? '100%' : width }}
        aria-label="Kepler Embedded Browser"
      >
        {enhancedBrowser}
      </aside>
    );
  }

  const subviewTitle = panelView === 'review' ? 'Review' : panelView === 'side_question' ? 'Side Question' : '';

  return (
    <aside
      className={`kp-right kp-ag-right ${open ? 'open' : 'collapsed'}${isFullscreen ? ' is-fullscreen' : ''}`}
      style={{ width: open ? (isFullscreen ? '100%' : width) : 0 }}
      aria-hidden={!open}
      aria-label="Kepler Right Panel"
    >
      {/* Top Micro-Chrome: Hidden clutter on Home, crisp < Back on Subviews */}
      <div className={`kp-ag-right-top ${panelView === 'home' ? 'is-home' : ''}`}>
        {panelView !== 'home' ? (
          <div className="kp-ag-right-top-left">
            <button
              type="button"
              className="kp-ag-right-back"
              onClick={() => setPanelView('home')}
              aria-label={`${subviewTitle}, back to the panel launcher`}
            >
              <ArrowLeft size={14} aria-hidden="true" />
              <span>{subviewTitle}</span>
            </button>
          </div>
        ) : (
          <span />
        )}

        <div className="kp-ag-right-top-actions">
          <button
            ref={fullscreenBtnRef}
            type="button"
            className="ag-icon-btn"
            onClick={toggleFullscreen}
            aria-label={isFullscreen ? 'Exit fullscreen panel' : 'Maximize panel'}
            aria-pressed={isFullscreen}
            title={isFullscreen ? 'Exit fullscreen (Esc)' : 'Maximize panel'}
          >
            {isFullscreen ? <Minimize2 size={14} aria-hidden="true" /> : <Maximize2 size={14} aria-hidden="true" />}
          </button>
          <button
            type="button"
            className="ag-icon-btn"
            onClick={() => {
              setLocalFullscreen(false);
              onClose();
            }}
            aria-label="Close right panel"
            title="Close panel (Cmd+.)"
          >
            <PanelRightClose size={14} aria-hidden="true" />
          </button>
        </div>
      </div>

      {/* HOME: who is working, for every project */}
      {panelView === 'home' && (open || sliding) && (
        <SwarmHome rows={agentRows} runs={runs} projects={projects} onOpenAgents={onOpenAgents} onOpenBoard={onOpenBoard}>
          {teamSwarm && <TeamSwarmSection view={teamSwarm} />}
        </SwarmHome>
      )}

      {/* REVIEW & ARTIFACTS INSPECTOR */}
      {panelView === 'review' && (
        <div className="kp-right-inspector-host">{inspectorContent}</div>
      )}

      {/* SIDE QUESTION */}
      {panelView === 'side_question' && (
        <div className="kp-ag-subview">
          <div className="kp-ag-sideq-head">
            <span className="kp-ag-sideq-hint">
              Ask quick workspace questions without interrupting the main thread.
            </span>
            {sideQMessages.length > 0 && (
              <button
                type="button"
                className="kp-ag-see-all"
                onClick={() => {
                  sideQAbortRef.current?.abort();
                  setSideQMessages([]);
                  setSideQLiveDelta('');
                  setSideQSessionId(null);
                  setSideQStreaming(false);
                }}
              >
                Clear
              </button>
            )}
          </div>

          <div className="kp-ag-sideq-scroll">
            {sideQMessages.length === 0 && !sideQStreaming ? (
              <div className="kp-ag-subview-empty">
                <MessageSquarePlus size={18} style={{ color: 'var(--cc-text-3)' }} />
                <span>Ask about any file, symbol, git status, or error in this project.</span>
              </div>
            ) : (
              <>
                {sideQMessages.map((msg) => (
                  <div key={msg.id} className={`kp-ag-sideq-msg ${msg.role}`}>
                    <div className="kp-ag-sideq-role">{msg.role === 'user' ? 'You' : 'Kepler'}</div>
                    <div className="kp-ag-sideq-body">{msg.content}</div>
                  </div>
                ))}
                {sideQStreaming && (
                  <div className="kp-ag-sideq-msg assistant">
                    <div className="kp-ag-sideq-role">
                      <Loader2 size={12} className="kp-spin" />
                      <span>Thinking…</span>
                    </div>
                    {sideQLiveDelta && <div className="kp-ag-sideq-body">{sideQLiveDelta}</div>}
                  </div>
                )}
              </>
            )}
          </div>

          <form
            className="kp-ag-sideq-form"
            onSubmit={(e) => {
              e.preventDefault();
              void askSideQuestion(sideQInput);
            }}
          >
            <input
              type="text"
              className="cc-input"
              placeholder="Ask a side question…"
              value={sideQInput}
              onChange={(e) => setSideQInput(e.target.value)}
              autoFocus
            />
            <button
              type="submit"
              className="kp-ag-send-round"
              disabled={sideQStreaming || !sideQInput.trim()}
              aria-label="Send side question"
            >
              <ArrowUp size={15} />
            </button>
          </form>
        </div>
      )}
    </aside>
  );
}
