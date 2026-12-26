import { useCallback, useEffect, useMemo, useRef, useState, type ReactElement, type ReactNode } from 'react';
import { useAsk } from './InstallConfirm';
import { rewindRemoval, undoRemoval } from '../installSummary';
import { AttachmentChip } from './AttachmentChip';
import {
  AlertTriangle,
  Bot,
  Brain,
  Check,
  CheckCircle2,
  ChevronDown,
  CircleHelp,
  ChevronRight,
  Copy,
  Cpu,
  FileCode2,
  FileDiff,
  FileText,
  GitBranch,
  History,
  Layers,
  Lightbulb,
  Loader2,
  MessageSquare,
  MessageSquarePlus,
  Network,
  Paperclip,
  Play,
  RefreshCw,
  RotateCcw,
  Send,
  ShieldCheck,
  Sparkles,
  Terminal,
  Wrench,
  X,
  XCircle,
} from 'lucide-react';
import type { Project, Agent, EngineeringVertical, ModelRoute } from '../../../../shared/commandCenter';
import {
  BUILTIN_DYNAMIC_MODELS,
  type SwarmBoardMessage,
  type SwarmSubagentProgress,
} from '../../../../shared/storeCatalog';
import {
  api,
  type StreamBrainDispatch,
  type ClientBrainArtifact,
  type ClientBrainCheckpoint,
  type ClientBrainDiffHunk,
  type ClientBrainToolTrace,
  type ClientRichBrainTurn,
} from '../apiClient';
import { TurnWhyPanel } from './TurnWhyPanel';
import { ErrorStateCard, StepStateBadge, ViewSkeleton } from './UiStates';
import { changedWords, folderChanges, type FolderChanges } from '../folderChanges';
import { planAttempts } from '../planAttempts';
import { PlanDecisionCard } from './PlanDecisionCard';
import { PlanCompare } from './PlanCompare';
import { ServerActionCard } from './ServerActionCard';
import { ResultActions } from './ResultActions';
import { withoutOrderBlocks } from '../planOrders';
import { ThinkingOrb } from 'thinking-orbs';
import { useCommandCenterMode } from '../../affectui';
import { splitChoices } from '../choices';
import { isFreshTurn, splitActions } from '../appActions';
import { AppActionCard } from './AppActionCard';
import './choices.css';

export interface AntigravityThreadViewProps {
  loading?: boolean;
  turns: ClientRichBrainTurn[];
  checkpoints?: ClientBrainCheckpoint[];
  sessionId?: string;
  streaming: boolean;
  /** How many wait before this answer for a free agent; absent or negative when it is at work. */
  inLine?: number;
  liveThinking: string;
  liveTools: ClientBrainToolTrace[];
  liveDelta: string;
  liveArtifacts: ClientBrainArtifact[];
  liveSwarmSubagents?: SwarmSubagentProgress[];
  liveSwarmMessages?: SwarmBoardMessage[];
  liveDispatch?: StreamBrainDispatch | null;
  streamError: string | null;
  projectId?: string;
  agents?: Agent[];
  verticals?: EngineeringVertical[];
  modelRoutes?: ModelRoute[];
  projects?: Project[];
  onAppChanged?: (projectId: string) => void;
  onRepromptTurn?: (
    promptText: string,
    opts: { modelId?: string; routeId?: string; agentId?: string; verticalId?: string },
  ) => void;
  onDispatchStepToHerdr?: (stepTitle: string, verticalCode?: string, cliId?: string) => void;
  onSteerWithComment?: (steerPrompt: string) => void;
  onRewindCheckpoint?: (checkpointId: string, truncateThread: boolean, onlyIfUnchanged?: boolean) => Promise<RewindOutcome>;
  onCheckpointCreated?: () => void;
  onOpenFile?: (filePath: string, line?: number) => void;
  onOpenReview?: () => void;
  onDismissError?: () => void;
  onToast: (msg: string) => void;
}

const CODE_KEYWORDS = new Set([
  'import', 'export', 'from', 'default', 'const', 'let', 'var', 'function', 'async', 'await',
  'return', 'if', 'else', 'for', 'while', 'switch', 'case', 'break', 'continue', 'try', 'catch',
  'finally', 'throw', 'new', 'class', 'interface', 'type', 'extends', 'implements', 'public',
  'private', 'readonly', 'true', 'false', 'null', 'undefined', 'void', 'typeof', 'keyof',
  'def', 'elif', 'pass', 'with', 'as', 'in', 'not', 'and', 'or', 'None', 'True', 'False',
  'select', 'from', 'where', 'insert', 'into', 'update', 'delete', 'create', 'table', 'order', 'by',
  'join', 'left', 'right', 'inner', 'on', 'group', 'having', 'limit', 'primary', 'key', 'not', 'null',
  'SELECT', 'FROM', 'WHERE', 'INSERT', 'INTO', 'UPDATE', 'DELETE', 'CREATE', 'TABLE', 'ORDER', 'BY',
  'JOIN', 'LEFT', 'RIGHT', 'INNER', 'ON', 'GROUP', 'HAVING', 'LIMIT', 'PRIMARY', 'KEY', 'INDEX',
  'fn', 'pub', 'struct', 'impl', 'match', 'mut', 'package', 'func', 'go', 'defer',
  'echo', 'fi', 'then', 'done', 'export', 'local', 'set',
]);

/**
 * Pure-React language-aware syntax highlighter (zero raw HTML injection) for clean code blocks.
 */
function highlightCodeLine(line: string, lineKey: string, lang?: string): ReactNode[] {
  const normalizedLang = (lang ?? '').toLowerCase();
  if (normalizedLang === 'diff' || normalizedLang === 'patch') {
    if (line.startsWith('+') && !line.startsWith('+++')) {
      return [<span key={`${lineKey}-add`} className="kp-tok-add">{line}</span>];
    }
    if (line.startsWith('-') && !line.startsWith('---')) {
      return [<span key={`${lineKey}-del`} className="kp-tok-del">{line}</span>];
    }
    if (line.startsWith('@@')) {
      return [<span key={`${lineKey}-hunk`} className="kp-tok-kw">{line}</span>];
    }
  }

  const tokens: ReactNode[] = [];
  const regex = /(\/\/.*$|--.*$|#.*$|"(?:\\.|[^"\\])*"(?:\s*:)?|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|\b\d+(?:\.\d+)?\b|\b[A-Za-z_][A-Za-z0-9_]*\b)/gm;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let tokIdx = 0;

  while ((match = regex.exec(line)) !== null) {
    if (match.index > lastIndex) {
      tokens.push(line.slice(lastIndex, match.index));
    }
    const raw = match[0];
    let cls = '';
    if (raw.startsWith('//') || raw.startsWith('--') || (raw.startsWith('#') && !raw.startsWith('#!'))) {
      cls = 'kp-tok-com';
    } else if ((normalizedLang === 'json' || normalizedLang === 'jsonc') && raw.startsWith('"') && raw.endsWith(':')) {
      cls = 'kp-tok-kw';
    } else if (raw.startsWith('"') || raw.startsWith("'") || raw.startsWith('`')) {
      cls = 'kp-tok-str';
    } else if (/^\d/.test(raw)) {
      cls = 'kp-tok-num';
    } else if (CODE_KEYWORDS.has(raw) || (normalizedLang === 'sql' && CODE_KEYWORDS.has(raw.toLowerCase()))) {
      cls = 'kp-tok-kw';
    } else if (/^[A-Z][A-Za-z0-9_]*$/.test(raw)) {
      cls = 'kp-tok-type';
    }

    if (cls) {
      tokens.push(
        <span key={`${lineKey}-${tokIdx++}`} className={cls}>
          {raw}
        </span>,
      );
    } else {
      tokens.push(raw);
    }
    lastIndex = match.index + raw.length;
  }

  if (lastIndex < line.length) {
    tokens.push(line.slice(lastIndex));
  }
  return tokens.length > 0 ? tokens : [' '];
}

/** How deep a list line sits: every two spaces (or a tab) of indent is one level, as far as three. */
export function listDepth(line: string): number {
  const indent = /^[ \t]*/.exec(line)?.[0].replace(/\t/g, '  ').length ?? 0;
  return Math.min(3, Math.floor(indent / 2));
}

/**
 * Safe inline markdown formatter (bold, italic, strikethrough, inline code, safe https links, workspace file refs).
 */
export function renderInlineMarkdown(
  text: string,
  onOpenFile?: (filePath: string, line?: number) => void,
): ReactNode[] {
  const parts: ReactNode[] = [];
  const pattern =
    /(`[^`]+`|\*\*(?:[^*\n]|\*[^*\n]+\*)+\*\*|~~[^~]+~~|\*[^*\n]+\*|\[[^\]]+\]\(https?:\/\/[^)\s]+\)|(?<![/\w.-])(?:[A-Za-z0-9_.-]+\/)*[A-Za-z0-9_.-]+\.(?:ts|tsx|js|jsx|mjs|cjs|py|go|rs|css|html|json|md|yml|yaml|sql)(?::\d+)?)/g;
  let last = 0;
  let match: RegExpExecArray | null;
  let idx = 0;

  while ((match = pattern.exec(text)) !== null) {
    if (match.index > last) parts.push(text.slice(last, match.index));
    const token = match[0];
    if (token.startsWith('`') && token.endsWith('`')) {
      const inner = token.slice(1, -1);
      const refMatch = onOpenFile
        ? /^((?:[A-Za-z0-9_.-]+\/)*[A-Za-z0-9_.-]+\.(?:ts|tsx|js|jsx|mjs|cjs|py|go|rs|css|html|json|md|yml|yaml|sql))(?::(\d+))?$/.exec(
            inner,
          )
        : null;
      if (refMatch && onOpenFile) {
        const lineNum = refMatch[2] ? Number(refMatch[2]) : undefined;
        parts.push(
          <button
            key={`fbtn-${idx++}`}
            type="button"
            className="kp-ag-md-filelink"
            title={`Open ${refMatch[1]}${lineNum ? ` at line ${lineNum}` : ''} in Editor`}
            onClick={() => onOpenFile(refMatch[1], lineNum)}
          >
            <FileCode2 size={11} aria-hidden="true" />
            <span>{inner}</span>
          </button>,
        );
      } else {
        parts.push(
          <code key={`ic-${idx++}`} className="kp-ag-inline-code cc-mono">
            {inner}
          </code>,
        );
      }
    } else if (token.startsWith('**') && token.endsWith('**')) {
      parts.push(<strong key={`b-${idx++}`}>{renderInlineMarkdown(token.slice(2, -2), onOpenFile)}</strong>);
    } else if (token.startsWith('~~') && token.endsWith('~~')) {
      parts.push(<del key={`s-${idx++}`}>{renderInlineMarkdown(token.slice(2, -2), onOpenFile)}</del>);
    } else if (token.startsWith('*') && token.endsWith('*')) {
      parts.push(<em key={`i-${idx++}`}>{renderInlineMarkdown(token.slice(1, -1), onOpenFile)}</em>);
    } else if (token.startsWith('[')) {
      const linkMatch = /^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)$/.exec(token);
      if (linkMatch) {
        parts.push(
          <a
            key={`a-${idx++}`}
            href={linkMatch[2]}
            target="_blank"
            rel="noopener noreferrer"
            className="kp-ag-md-link"
          >
            {linkMatch[1]}
          </a>,
        );
      } else {
        parts.push(token);
      }
    } else {
      const colonIdx = token.lastIndexOf(':');
      const filePath = colonIdx > 0 ? token.slice(0, colonIdx) : token;
      const lineNum = colonIdx > 0 ? Number(token.slice(colonIdx + 1)) : undefined;
      if (onOpenFile) {
        parts.push(
          <button
            key={`ref-${idx++}`}
            type="button"
            className="kp-ag-md-filelink"
            title={`Open ${filePath}${lineNum ? ` at line ${lineNum}` : ''} in Editor`}
            onClick={() => onOpenFile(filePath, lineNum)}
          >
            <FileCode2 size={11} aria-hidden="true" />
            <span>{token}</span>
          </button>,
        );
      } else {
        parts.push(
          <code key={`icf-${idx++}`} className="kp-ag-inline-code cc-mono">
            {token}
          </code>,
        );
      }
    }
    last = match.index + token.length;
  }
  if (last < text.length) parts.push(text.slice(last));
  return parts;
}

/**
 * Safe structured Markdown renderer using pure React nodes (zero raw HTML injection).
 * Supports language-aware code blocks, tables, blockquotes, hr, inline formatting, file links, headings, and lists.
 */
export function SafeMarkdownBlocks({
  text,
  onOpenFile,
}: {
  text: string;
  onOpenFile?: (filePath: string, line?: number) => void;
}): ReactElement {
  const [copiedIdx, setCopiedIdx] = useState<number | null>(null);
  const segments = text.split(/(```[\s\S]*?```)/g);

  return (
    <div className="kp-ag-md">
      {segments.map((seg, idx) => {
        if (seg.startsWith('```') && seg.endsWith('```')) {
          const inner = seg.slice(3, -3);
          const firstNl = inner.indexOf('\n');
          const lang = firstNl > 0 ? inner.slice(0, firstNl).trim() : '';
          const code = firstNl > 0 ? inner.slice(firstNl + 1) : inner;
          const codeLines = code.replace(/\n$/, '').split('\n');
          return (
            <div key={`code-${idx}`} className="kp-ag-codeblock">
              <div className="kp-ag-codeblock-head">
                <span className="cc-mono">{lang || 'code'}</span>
                <button
                  type="button"
                  className="kp-ag-copy-btn"
                  onClick={() => {
                    void navigator.clipboard?.writeText(code);
                    setCopiedIdx(idx);
                    setTimeout(() => setCopiedIdx(null), 1500);
                  }}
                >
                  {copiedIdx === idx ? <Check size={11} /> : <Copy size={11} />}
                  <span>{copiedIdx === idx ? 'Copied' : 'Copy'}</span>
                </button>
              </div>
              <pre className="cc-mono kp-ag-code-pre">
                {codeLines.map((cl, li) => (
                  <div key={`cl-${idx}-${li}`} className="kp-ag-code-line">
                    <span className="kp-ag-code-ln">{li + 1}</span>
                    <span className="kp-ag-code-src">{highlightCodeLine(cl, `${idx}-${li}`, lang)}</span>
                  </div>
                ))}
              </pre>
            </div>
          );
        }

        const lines = seg.split('\n');
        const nodes: ReactNode[] = [];
        let i = 0;
        while (i < lines.length) {
          const trimmed = lines[i].trim();
          if (!trimmed) {
            i += 1;
            continue;
          }

          if (/^(?:---|\*\*\*|___)$/.test(trimmed)) {
            nodes.push(<hr key={`hr-${i}`} className="kp-ag-md-hr" />);
            i += 1;
            continue;
          }

          if (trimmed.startsWith('> ')) {
            const quoteLines: string[] = [];
            while (i < lines.length && lines[i].trim().startsWith('> ')) {
              quoteLines.push(lines[i].trim().slice(2));
              i += 1;
            }
            nodes.push(
              <blockquote key={`q-${i}`} className="kp-ag-md-quote">
                {renderInlineMarkdown(quoteLines.join(' '), onOpenFile)}
              </blockquote>,
            );
            continue;
          }

          // Markdown table detection
          if (trimmed.startsWith('|') && trimmed.endsWith('|') && i + 1 < lines.length && /^\|[\s:|-]+\|$/.test(lines[i + 1].trim())) {
            const headers = trimmed
              .slice(1, -1)
              .split('|')
              .map((c) => c.trim());
            const rows: string[][] = [];
            i += 2;
            while (i < lines.length && lines[i].trim().startsWith('|') && lines[i].trim().endsWith('|')) {
              rows.push(
                lines[i]
                  .trim()
                  .slice(1, -1)
                  .split('|')
                  .map((c) => c.trim()),
              );
              i += 1;
            }
            nodes.push(
              <div key={`tbl-${idx}-${i}`} className="kp-ag-md-table-wrap">
                <table className="kp-ag-md-table">
                  <thead>
                    <tr>
                      {headers.map((h, hi) => (
                        <th key={hi}>{renderInlineMarkdown(h, onOpenFile)}</th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((r, ri) => (
                      <tr key={ri}>
                        {r.map((cell, ci) => (
                          <td key={ci}>{renderInlineMarkdown(cell, onOpenFile)}</td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>,
            );
            continue;
          }

          if (trimmed.startsWith('### ')) {
            nodes.push(<h4 key={i} className="kp-ag-md-h4">{renderInlineMarkdown(trimmed.slice(4), onOpenFile)}</h4>);
          } else if (trimmed.startsWith('## ')) {
            nodes.push(<h3 key={i} className="kp-ag-md-h3">{renderInlineMarkdown(trimmed.slice(3), onOpenFile)}</h3>);
          } else if (trimmed.startsWith('# ')) {
            nodes.push(<h2 key={i} className="kp-ag-md-h2">{renderInlineMarkdown(trimmed.slice(2), onOpenFile)}</h2>);
          } else if (trimmed.startsWith('- ') || trimmed.startsWith('* ')) {
            nodes.push(
              <div key={i} className="kp-ag-md-li" data-depth={listDepth(lines[i])}>
                <span className="kp-ag-md-bullet" aria-hidden="true">•</span>
                <span>{renderInlineMarkdown(trimmed.slice(2), onOpenFile)}</span>
              </div>,
            );
          } else if (/^\d+\.\s+/.test(trimmed)) {
            const numMatch = /^(\d+\.)\s+(.*)$/.exec(trimmed);
            nodes.push(
              <div key={i} className="kp-ag-md-li" data-depth={listDepth(lines[i])}>
                <span className="kp-ag-md-bullet cc-mono">{numMatch?.[1]}</span>
                <span>{renderInlineMarkdown(numMatch?.[2] ?? trimmed, onOpenFile)}</span>
              </div>,
            );
          } else {
            nodes.push(<p key={i} className="kp-ag-md-p">{renderInlineMarkdown(lines[i], onOpenFile)}</p>);
          }
          i += 1;
        }

        return (
          <div key={`txt-${idx}`} className="kp-ag-md-text">
            {nodes}
          </div>
        );
      })}
    </div>
  );
}

function ThinkingAndToolsAccordion({
  thinking,
  tools,
  running,
}: {
  thinking?: string;
  tools: ClientBrainToolTrace[];
  running?: boolean;
}): ReactElement | null {
  const [expanded, setExpanded] = useState(Boolean(running));
  const mode = useCommandCenterMode();
  if (!thinking && tools.length === 0) return null;

  const totalMs = tools.reduce((acc, t) => acc + (t.durationMs ?? 0), 0);

  return (
    <div className="kp-ag-thought-card">
      <button
        type="button"
        className="kp-ag-thought-head"
        onClick={() => setExpanded((v) => !v)}
      >
        <div className="kp-ag-thought-left">
          {running && <ThinkingOrb state="working" size={20} theme={mode} aria-hidden="true" />}
          <span>
            {running
              ? 'Working…'
              : totalMs >= 1000
                ? `Worked for ${Math.max(1, Math.round(totalMs / 1000))}s${tools.length > 0 ? ` · ${tools.length} step${tools.length === 1 ? '' : 's'}` : ''}`
                : tools.length > 0
                  ? `Thought · ${tools.length} tool call${tools.length === 1 ? '' : 's'}`
                  : 'Thought'}
          </span>
          {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        </div>
      </button>

      {expanded && (
        <div className="kp-ag-thought-body">
          {thinking && <p className="kp-ag-thought-note">{thinking}</p>}
          {tools.length > 0 && (
            <div className="kp-ag-tool-timeline">
              {tools.map((tool) => (
                <div key={tool.id} className="kp-ag-tool-step">
                  <Wrench size={12} style={{ color: 'var(--cc-accent)', flexShrink: 0 }} aria-hidden="true" />
                  <span className="kp-ag-tool-step-label">{tool.label}</span>
                  <span className="kp-ag-truncate kp-ag-tool-step-sum">{tool.summary}</span>
                  {tool.durationMs !== undefined && (
                    <span className="cc-mono kp-ag-thought-ms">{tool.durationMs}ms</span>
                  )}
                  <CheckCircle2
                    size={11}
                    style={{ color: tool.status === 'error' ? 'var(--cc-danger)' : 'var(--cc-ok)', flexShrink: 0 }}
                  />
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

const FINISHED_TASK = /^(done|failed)$/;

export interface LaunchedTask {
  taskId: string;
  title: string;
  status: string;
  summary?: string;
  /** The run these tasks belong to, so the card can follow what happens after the launch. */
  runId?: string;
  /** Set when the plan was run by several models to compare: which one worked on this task. */
  model?: string;
}

/** Where the work is, or why it failed: the two things the owner needs from a finished task. */
/** The branch a worker left, read from the summary the control plane writes. */
export function taskBranch(task: LaunchedTask): string | undefined {
  const summary = task.summary ?? '';
  // A report changes no file: its branch holds nothing to see, merge or discard.
  if (summary.includes('; files=[];')) return undefined;
  return /branch=Some\("([^"]+)"\)/.exec(summary)?.[1];
}

/** What a report order answered: the control plane appends it to the summary after this mark. */
const REPORT_MARK = '; report: ';

/** Done, and the control plane wrote in the summary why its check proves nothing. */
export function taskUnproven(task: LaunchedTask): boolean {
  return task.status === 'done' && (task.summary ?? '').includes('; not proven: ');
}

export function taskOutcome(task: LaunchedTask): string {
  const summary = task.summary ?? '';
  // The worker succeeded and the reviewer refused: its reasons are why the task failed.
  const refused = summary.split('; review notes: ')[1];
  if (task.status === 'failed') return (refused ?? summary).split('; not proven: ')[0]!.split('; exit_code=')[0]!.replace(/^failed: /, '');
  // A finished branch is shown by the card with the buttons for it, not repeated here; a report
  // has no branch, so its answer is the result.
  const at = summary.indexOf(REPORT_MARK);
  return task.status === 'done' && at >= 0 ? summary.slice(at + REPORT_MARK.length) : '';
}

/** A message of the owner. A long one, such as pasted code, shows its start and opens on request. */
export function UserText({ text }: { text: string }): ReactElement {
  const [open, setOpen] = useState(false);
  const long = text.length > 900 || text.split('\n').length > 10;
  return (
    <>
      <p className="kp-ag-user-text" data-cut={(long && !open) || undefined}>{text}</p>
      {long && (
        <button type="button" className="kp-ag-user-more" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? 'Show less' : 'Show all'}
        </button>
      )}
    </>
  );
}

/** Where the tasks a plan launched are remembered. */
function planKey(turnId: string | undefined, artifactId: string): string {
  return `kp-plan:${turnId ?? ''}:${artifactId}`;
}

function readLaunched(key: string): LaunchedTask[] {
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(key) ?? '[]');
    return Array.isArray(parsed) ? (parsed as LaunchedTask[]) : [];
  } catch {
    return [];
  }
}

/** The tasks a plan card launched, kept across reloads so the same plan is not launched twice. */
export function useLaunchedTasks(key: string, started: LaunchedTask[]): [LaunchedTask[], (next: LaunchedTask[]) => void] {
  const [saved, setTasks] = useState<LaunchedTask[]>(() => readLaunched(key));
  // Work the engine started by itself counts as launched, also before anything was saved here.
  const tasks = saved.length ? saved : started;
  const save = useCallback(
    (next: LaunchedTask[]) => {
      setTasks(next);
      try {
        window.localStorage.setItem(key, JSON.stringify(next));
      } catch {
        // Storage can be full or blocked: the card still works until the next reload.
      }
    },
    [key],
  );

  const pending = tasks.filter((t) => !FINISHED_TASK.test(t.status)).map((t) => t.taskId).join(',');
  // A failed order may have been reviewed again from another window, so it is read once when the card opens.
  const unread = useRef(tasks.filter((t) => t.status !== 'done').map((t) => t.taskId).join(','));
  useEffect(() => {
    const first = pending || unread.current;
    unread.current = '';
    if (!first) return;
    const read = (): void => {
      api
        .planTasks(first.split(','))
        .then((r) => {
          const known = readLaunched(key);
          save(
            (known.length ? known : started).map((t) => {
              const now = r.tasks.find((u) => u.taskId === t.taskId);
              return now ? { ...t, status: now.status, summary: now.summary } : t;
            }),
          );
        })
        .catch(() => undefined);
    };
    // At once: a card opened hours later said Working until the first turn of the clock.
    read();
    if (!pending) return;
    const timer = setInterval(read, 4000);
    return () => clearInterval(timer);
    // `started` is rebuilt on every render from the same plan; `pending` already tracks it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pending, key, save]);

  return [tasks, save];
}

/** An answer cut by a restart or by its program was an empty line under a name. The last one is told by the bar above the message box. */
export function AnswerCut({ turn, told }: { turn: Pick<ClientRichBrainTurn, 'state' | 'error'>; told: boolean }): ReactElement | null {
  if (turn.state !== 'failed' || told) return null;
  return <p className="kp-turn-cut">This answer did not finish. {turn.error}</p>;
}

/** One column per model that ran the same plan, each with what to do with its branch. */
export function CompareResults({ tasks, projectId }: { tasks: LaunchedTask[]; projectId?: string }): ReactElement {
  const models = [...new Set(tasks.map((task) => task.model).filter((model): model is string => Boolean(model)))];
  const label = (status: string): string => (status === 'done' ? 'Done' : status === 'unproven' ? 'Done, not proven' : status === 'failed' ? 'Failed' : 'Working');
  return (
    <section className="kp-compare" aria-label="The same plan, run by different models">
      <p className="kp-compare-hint">Same plan, {models.length} models. Look at both, merge the one you prefer, discard the other.</p>
      <div className="kp-compare-grid">
        {models.map((model) => {
          const mine = tasks.filter((task) => task.model === model);
          const status = mine.some((task) => task.status === 'failed') ? 'failed' : !mine.every((task) => task.status === 'done') ? 'running' : mine.some(taskUnproven) ? 'unproven' : 'done';
          return (
            <article className="kp-compare-col" key={model}>
              <header className="kp-compare-head">
                <b title={model}>{model}</b>
                <span className="kp-decision-status" data-status={status}>{label(status)}</span>
              </header>
              {mine.map((task) => {
                const branch = taskBranch(task);
                return (
                  <div className="kp-compare-task" key={task.taskId}>
                    <p>{task.title}</p>
                    {taskOutcome(task) && <p className="kp-decision-outcome">{taskOutcome(task)}</p>}
                    {task.status === 'done' && branch && <ResultActions projectId={projectId} branch={branch} />}
                  </div>
                );
              })}
            </article>
          );
        })}
      </div>
    </section>
  );
}

/** The approval of a plan: nothing runs until this button is pressed, and the outcome stays on the card. */
export function PlanLaunch({
  projectId,
  goal,
  orders,
  turnId,
  autoLaunch,
  onLaunched,
  onToast,
}: {
  projectId?: string;
  /** The answer the plan came from, so that it reads as started from then on. */
  turnId?: string;
  goal: string;
  orders: string[];
  /** Press the button once by itself: the owner already asked for the work in chat. */
  autoLaunch: boolean;
  onLaunched: (tasks: LaunchedTask[]) => void;
  onToast: (message: string) => void;
}): ReactElement {
  const [busy, setBusy] = useState(false);
  // A refused launch stays on the card: a toast disappears and left the plan looking untouched.
  const [refused, setRefused] = useState<string | null>(null);

  async function launch(): Promise<void> {
    if (!projectId) {
      onToast('Choose a project before launching workers.');
      return;
    }
    setBusy(true);
    setRefused(null);
    try {
      const res = await api.launchPlan({ projectId, goal, orders, turnId, save: true });
      onLaunched(res.tasks.map((t) => ({ taskId: t.taskId, title: t.title, status: 'running', runId: res.runId })));
    } catch (err) {
      const message = err instanceof Error ? err.message : 'Failed to launch workers';
      setRefused(message);
      onToast(message);
    } finally {
      setBusy(false);
    }
  }

  const started = useRef(false);
  useEffect(() => {
    if (!autoLaunch || started.current || !projectId) return;
    started.current = true;
    void launch();
    // One try per card: a failure is shown and the button stays for a manual retry.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoLaunch, projectId]);

  return (
    <>
      {refused && (
        <p className="kp-decision-refused" role="alert">
          The workers did not start: {refused}
        </p>
      )}
      <button type="button" className="kp-ag-mini-btn accent kp-ag-launch kp-touch-btn" disabled={busy} onClick={() => void launch()}>
        <Play size={12} aria-hidden="true" />
        <span>{busy ? 'Launching…' : 'Launch workers'}</span>
      </button>
    </>
  );
}

/** How a rewind ended. `changed`: nothing was touched, because a file is no longer as the edit left it. */
export type RewindOutcome = 'done' | 'changed' | 'failed';

export function ArtifactCard({
  artifact,
  verticals,
  projectId,
  sessionId,
  turnId,
  onDispatchStepToHerdr,
  onSteerWithComment,
  onRewindCheckpoint,
  onCheckpointCreated,
  onOpenFile,
  onToast,
  autoLaunch = false,
  attempt,
  checkpoints = [],
}: {
  /** The copies kept before the edits of this conversation. */
  checkpoints?: ClientBrainCheckpoint[];
  artifact: ClientBrainArtifact;
  verticals: EngineeringVertical[];
  projectId?: string;
  sessionId?: string;
  turnId?: string;
  /** The owner asked in chat to do the work now: the plan starts without a click. */
  autoLaunch?: boolean;
  /** Which run of the same files this plan is, in this conversation. */
  attempt?: { number: number; of: number };
  onDispatchStepToHerdr?: (stepTitle: string, verticalCode?: string, cliId?: string) => void;
  onSteerWithComment?: (steerPrompt: string) => void;
  onRewindCheckpoint?: (checkpointId: string, truncateThread: boolean, onlyIfUnchanged?: boolean) => Promise<RewindOutcome>;
  onCheckpointCreated?: () => void;
  onOpenFile?: (filePath: string, line?: number) => void;
  onToast: (msg: string) => void;
}): ReactElement {
  const { ask, question } = useAsk();
  const [stepComments, setStepComments] = useState<Record<string, string>>({});
  const [commentingStepId, setCommentingStepId] = useState<string | null>(null);
  const [commentDraft, setCommentDraft] = useState('');
  const [hunkStates, setHunkStates] = useState<Record<string, 'pending' | 'accepted' | 'rejected'>>({});
  const [hunkCheckpoints, setHunkCheckpoints] = useState<Record<string, string>>({});
  const [applyingHunkId, setApplyingHunkId] = useState<string | null>(null);
  const [rewindingId, setRewindingId] = useState<string | null>(null);
  const [learningHunk, setLearningHunk] = useState<{ id: string; filePath: string; ruleDraft: string } | null>(null);
  const [savingRule, setSavingRule] = useState(false);
  const [diffLineCommentTarget, setDiffLineCommentTarget] = useState<{
    hunkId: string;
    filePath: string;
    side: 'before' | 'after';
    lineNum: number;
    lineText: string;
  } | null>(null);
  const [launched, setLaunched] = useLaunchedTasks(
    planKey(turnId, artifact.id),
    // How they stand is not known yet: said as Working, an order that failed yesterday looked alive.
    (artifact.tasks ?? []).map((task) => ({ ...task, status: '' })),
  );
  const [diffLineDraft, setDiffLineDraft] = useState('');
  const runId = artifact.runId ?? launched.find((task) => task.runId)?.runId;

  /** Puts the file back as it was before one edit. When it changed after that edit, the owner is asked first. */
  async function undoHunk(hunk: ClientBrainDiffHunk, checkpointId: string, onlyIfUnchanged: boolean): Promise<void> {
    if (!onRewindCheckpoint) return;
    setRewindingId(checkpointId);
    try {
      const outcome = await onRewindCheckpoint(checkpointId, false, onlyIfUnchanged);
      if (outcome === 'changed') {
        const kept = checkpoints.find((cp) => cp.id === checkpointId)?.files.find((file) => file.filePath === hunk.filePath);
        ask(undoRemoval({ ...kept, filePath: hunk.filePath }), () => void undoHunk(hunk, checkpointId, false));
      }
      if (outcome !== 'done') return;
      // The whole file went back, so the edits accepted on it after this one are gone too.
      const when = (id?: string): string => checkpoints.find((cp) => cp.id === id)?.createdAt ?? '';
      const copyOf = (other: ClientBrainDiffHunk): string | undefined => hunkCheckpoints[other.id] ?? other.checkpointId;
      const undone = (artifact.diffs ?? []).filter(
        (other) =>
          other.id === hunk.id ||
          (other.filePath === hunk.filePath && (hunkStates[other.id] ?? other.status) === 'accepted' && when(copyOf(other)) > when(checkpointId)),
      );
      setHunkStates((prev) => ({ ...prev, ...Object.fromEntries(undone.map((other) => [other.id, 'pending' as const])) }));
      if (sessionId && turnId) {
        for (const other of undone) {
          void api
            .updateDiffHunkStatus({ sessionId, turnId, artifactId: artifact.id, hunkId: other.id, status: 'pending' })
            .catch(() => undefined);
        }
      }
    } finally {
      setRewindingId(null);
    }
  }

  async function handleAcceptHunk(hunk: ClientBrainDiffHunk): Promise<void> {
    setApplyingHunkId(hunk.id);
    try {
      const res = await api.applyDiffHunk({
        filePath: hunk.filePath,
        before: hunk.before,
        after: hunk.after,
        projectId,
        sessionId,
        turnId,
        artifactId: artifact.id,
        hunkId: hunk.id,
      });
      setHunkStates((prev) => ({ ...prev, [hunk.id]: 'accepted' }));
      if (res.checkpointId) {
        setHunkCheckpoints((prev) => ({ ...prev, [hunk.id]: res.checkpointId! }));
      }
      onCheckpointCreated?.();
      onToast(`Applied diff to ${hunk.filePath}${res.checkpointId ? ' (checkpoint saved)' : ''}`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to apply diff hunk');
    } finally {
      setApplyingHunkId(null);
    }
  }

  async function handleSaveBrainRule(): Promise<void> {
    if (!learningHunk || !learningHunk.ruleDraft.trim()) return;
    setSavingRule(true);
    try {
      await api.createMemoryEntry({
        title: `Preference (${learningHunk.filePath})`,
        content: learningHunk.ruleDraft.trim(),
        type: 'coding_convention',
        scope: projectId ? 'project' : 'organization',
        projectId,
        tags: ['auto-learned', 'diff-feedback'],
      });
      setLearningHunk(null);
      onToast('Saved preference to Central Brain memory.');
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to save rule to Brain');
    } finally {
      setSavingRule(false);
    }
  }

  if (artifact.kind === 'action') return <ServerActionCard artifact={artifact} turnId={turnId} onToast={onToast} />;

  if (artifact.kind === 'plan' && artifact.orders?.length) {
    const comparing = launched.some((task) => task.model);
    return (
      <>
        {comparing && <CompareResults tasks={launched} projectId={projectId} />}
        {!comparing && <PlanDecisionCard
          orders={artifact.orders}
          verticals={verticals}
          progress={launched.map((t) => ({ taskId: t.taskId, status: t.status, outcome: taskOutcome(t), branch: taskBranch(t), unproven: taskUnproven(t) }))}
          runId={runId}
          attempt={attempt}
          projectId={projectId}
          onReviewAgain={(taskId) => setLaunched(launched.map((task) => (task.taskId === taskId ? { ...task, status: 'running', summary: undefined } : task)))}
          onAskChange={onSteerWithComment && ((note) => onSteerWithComment(`Update plan "${artifact.title}": ${note}`))}
          action={
            <>
              <PlanLaunch
                projectId={projectId}
                turnId={/^art-([0-9a-f-]{36})$/.exec(artifact.id)?.[1]}
                goal={artifact.steps?.[0]?.title ?? artifact.title}
                orders={artifact.orders}
                autoLaunch={autoLaunch && launched.length === 0 && !runId}
                onLaunched={setLaunched}
                onToast={onToast}
              />
              <PlanCompare
                projectId={projectId}
                goal={artifact.steps?.[0]?.title ?? artifact.title}
                orders={artifact.orders}
                onLaunched={setLaunched}
                onToast={onToast}
              />
            </>
          }
        />}
      </>
    );
  }

  return (
    <div className="kp-ag-artifact-card">
      {question}
      <div className="kp-ag-artifact-head">
        <div className="kp-ag-artifact-title-row">
          {artifact.kind === 'diff' ? (
            <FileDiff size={14} style={{ color: 'var(--cc-accent)' }} aria-hidden="true" />
          ) : artifact.kind === 'walkthrough' ? (
            <ShieldCheck size={14} style={{ color: 'var(--cc-ok)' }} aria-hidden="true" />
          ) : (
            <Layers size={14} style={{ color: 'var(--cc-accent)' }} aria-hidden="true" />
          )}
          <strong>{artifact.title}</strong>
          <span className="cc-mono kp-ag-sec-pill">{artifact.kind.toUpperCase()}</span>
        </div>
        {artifact.summary && <p className="kp-ag-artifact-sub">{artifact.summary}</p>}
      </div>

      {artifact.steps && artifact.steps.length > 0 && (
        <div className="kp-ag-artifact-steps">
          {artifact.steps.map((step, i) => (
            <div key={step.id} className="kp-ag-artifact-step">
              <div className="kp-ag-artifact-step-row">
                <span className="cc-mono kp-ag-step-num">{i + 1}</span>
                <span className="kp-ag-artifact-step-title">{step.title}</span>
                {/* Badge and actions wrap as one block: apart, on a narrow window they landed on the title
                    or outside the card. */}
                <div className="kp-ag-step-actions">
                  <StepStateBadge status={step.status || 'ready'} />
                  {step.verticalCode && <span className="cc-mono kp-ag-sec-pill">{step.verticalCode}</span>}
                  {step.cliId && <span className="cc-mono kp-ag-sec-pill">{step.cliId}</span>}
                  <button
                    type="button"
                    className="kp-ag-mini-btn kp-touch-btn"
                    title="Comment to steer agent on this step"
                    aria-label="Comment to steer agent on this step"
                    onClick={() => {
                      setCommentingStepId(commentingStepId === step.id ? null : step.id);
                      setCommentDraft(stepComments[step.id] ?? '');
                    }}
                  >
                    <MessageSquarePlus size={13} aria-hidden="true" />
                  </button>
                  {onDispatchStepToHerdr && step.status !== 'rejected' && (
                    <button
                      type="button"
                      className="kp-ag-mini-btn accent kp-touch-btn"
                      title="Dispatch this step to Herdr CLI"
                      aria-label="Dispatch this step to Herdr CLI"
                      onClick={() => onDispatchStepToHerdr(step.title, step.verticalCode, step.cliId)}
                    >
                      <Play size={12} aria-hidden="true" />
                    </button>
                  )}
                </div>
              </div>
              {stepComments[step.id] && (
                <div className="kp-ag-step-comment">Feedback sent: {stepComments[step.id]}</div>
              )}
              {commentingStepId === step.id && (
                <form
                  className="kp-ag-step-comment-form"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const note = commentDraft.trim();
                    if (!note) return;
                    setStepComments((prev) => ({ ...prev, [step.id]: note }));
                    setCommentingStepId(null);
                    onSteerWithComment?.(
                      `Update plan "${artifact.title}" step ${i + 1} ("${step.title}"): ${note}`,
                    );
                  }}
                >
                  <input
                    className="cc-input"
                    placeholder="Comment to steer the agent on this step…"
                    value={commentDraft}
                    onChange={(e) => setCommentDraft(e.target.value)}
                    autoFocus
                  />
                  <button type="submit" className="kp-ag-install-btn">
                    <Send size={10} />
                    <span>Steer</span>
                  </button>
                </form>
              )}
            </div>
          ))}
        </div>
      )}

      {artifact.diffs && artifact.diffs.length > 0 && (
        <div className="kp-ag-diff-list">
          {artifact.diffs.map((hunk) => {
            const state = hunkStates[hunk.id] ?? hunk.status;
            const cpId = hunkCheckpoints[hunk.id] ?? hunk.checkpointId;
            const beforeLines = (hunk.before || '(new block)').split('\n');
            const afterLines = (hunk.after || '').split('\n');
            return (
              <div key={hunk.id} className="kp-ag-diff-hunk">
                <div className="kp-ag-diff-head">
                  <div className="kp-ag-row-left">
                    <FileCode2 size={13} style={{ color: 'var(--cc-accent)' }} aria-hidden="true" />
                    {onOpenFile ? (
                      <button
                        type="button"
                        className="kp-ag-md-filelink"
                        onClick={() => onOpenFile(hunk.filePath)}
                      >
                        {hunk.filePath}
                      </button>
                    ) : (
                      <span className="cc-mono" style={{ fontSize: 'var(--cc-fs-xs)' }}>{hunk.filePath}</span>
                    )}
                    <span className="kp-ag-tile-sub">· {hunk.summary}</span>
                  </div>
                  <div className="kp-ag-tile-actions">
                    {state === 'pending' ? (
                      <>
                        <button
                          type="button"
                          className="kp-ag-policy-toggle on"
                          disabled={applyingHunkId === hunk.id}
                          onClick={() => void handleAcceptHunk(hunk)}
                        >
                          {applyingHunkId === hunk.id ? 'Applying…' : 'Accept'}
                        </button>
                        <button
                          type="button"
                          className="kp-ag-policy-toggle off"
                          onClick={() => {
                            setHunkStates((prev) => ({ ...prev, [hunk.id]: 'rejected' }));
                            if (sessionId && turnId) {
                              void api
                                .updateDiffHunkStatus({
                                  sessionId,
                                  turnId,
                                  artifactId: artifact.id,
                                  hunkId: hunk.id,
                                  status: 'rejected',
                                })
                                .catch(() => undefined);
                            }
                            setLearningHunk({
                              id: hunk.id,
                              filePath: hunk.filePath,
                              ruleDraft: `Avoid "${hunk.summary}" in ${hunk.filePath} — prefer existing pattern.`,
                            });
                          }}
                        >
                          Reject
                        </button>
                      </>
                    ) : (
                      <>
                        <span className={`kp-ag-policy-toggle ${state === 'accepted' ? 'on' : 'off'}`}>
                          {state === 'accepted' ? 'Applied' : 'Rejected'}
                        </span>
                        {state === 'accepted' && cpId && onRewindCheckpoint && (
                          <button
                            type="button"
                            className="kp-ag-mini-btn"
                            title="Undo this edit from Time-Travel Checkpoint"
                            disabled={rewindingId === cpId}
                            onClick={() => void undoHunk(hunk, cpId, true)}
                          >
                            <RotateCcw size={10} />
                          </button>
                        )}
                      </>
                    )}
                  </div>
                </div>
                <div className="kp-ag-diff-grid">
                  <div className="kp-ag-diff-pane del cc-mono" role="group" aria-label={`Removed lines in ${hunk.filePath}`}>
                    {beforeLines.map((lnText, idx) => {
                      const active =
                        diffLineCommentTarget?.hunkId === hunk.id &&
                        diffLineCommentTarget.side === 'before' &&
                        diffLineCommentTarget.lineNum === idx + 1;
                      return (
                        <button
                          key={`b-${idx}`}
                          type="button"
                          className={`kp-ag-diff-line ${active ? 'active' : ''}`}
                          title="Click line to comment and steer agent"
                          onClick={() => {
                            setDiffLineCommentTarget({
                              hunkId: hunk.id,
                              filePath: hunk.filePath,
                              side: 'before',
                              lineNum: idx + 1,
                              lineText: lnText,
                            });
                            setDiffLineDraft('');
                          }}
                        >
                          <span className="kp-ag-diff-ln">-{idx + 1}</span>
                          <span>{lnText || ' '}</span>
                        </button>
                      );
                    })}
                  </div>
                  <div className="kp-ag-diff-pane add cc-mono" role="group" aria-label={`Added lines in ${hunk.filePath}`}>
                    {afterLines.map((lnText, idx) => {
                      const active =
                        diffLineCommentTarget?.hunkId === hunk.id &&
                        diffLineCommentTarget.side === 'after' &&
                        diffLineCommentTarget.lineNum === idx + 1;
                      return (
                        <button
                          key={`a-${idx}`}
                          type="button"
                          className={`kp-ag-diff-line ${active ? 'active' : ''}`}
                          title="Click line to comment and steer agent"
                          onClick={() => {
                            setDiffLineCommentTarget({
                              hunkId: hunk.id,
                              filePath: hunk.filePath,
                              side: 'after',
                              lineNum: idx + 1,
                              lineText: lnText,
                            });
                            setDiffLineDraft('');
                          }}
                        >
                          <span className="kp-ag-diff-ln">+{idx + 1}</span>
                          <span>{lnText || ' '}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Inline Line Comment to Steer Agent on Diff */}
                {diffLineCommentTarget?.hunkId === hunk.id && (
                  <form
                    className="kp-ag-diff-comment-box"
                    onSubmit={(e) => {
                      e.preventDefault();
                      const note = diffLineDraft.trim();
                      if (!note) return;
                      const ref = `${hunk.filePath}:L${diffLineCommentTarget.lineNum}`;
                      onSteerWithComment?.(
                        `Revise proposed diff in ${ref} (line "${diffLineCommentTarget.lineText.trim().slice(0, 80)}"): ${note}`,
                      );
                      setDiffLineCommentTarget(null);
                      setDiffLineDraft('');
                    }}
                  >
                    <MessageSquarePlus size={12} style={{ color: 'var(--cc-accent)', flexShrink: 0 }} />
                    <input
                      className="cc-input"
                      style={{ fontSize: 'var(--cc-fs-xs)', flex: 1 }}
                      placeholder={`Comment on ${hunk.filePath}:${diffLineCommentTarget.lineNum} to steer the agent…`}
                      value={diffLineDraft}
                      onChange={(e) => setDiffLineDraft(e.target.value)}
                      autoFocus
                    />
                    <button type="submit" className="kp-ag-install-btn" disabled={!diffLineDraft.trim()}>
                      <Send size={10} />
                      <span>Steer</span>
                    </button>
                    <button
                      type="button"
                      className="kp-ag-head-icon"
                      aria-label="Cancel line comment"
                      onClick={() => setDiffLineCommentTarget(null)}
                    >
                      <X size={12} />
                    </button>
                  </form>
                )}

                {/* Central Brain Auto-Learning prompt after rejecting a diff */}
                {learningHunk?.id === hunk.id && (
                  <div className="kp-ag-learn-bar">
                    <Brain size={12} style={{ color: 'var(--cc-accent)', flexShrink: 0 }} />
                    <input
                      className="cc-input"
                      style={{ fontSize: 'var(--cc-fs-xs)', flex: 1 }}
                      value={learningHunk.ruleDraft}
                      onChange={(e) => setLearningHunk({ ...learningHunk, ruleDraft: e.target.value })}
                      aria-label="Preference rule for Central Brain"
                    />
                    <button
                      type="button"
                      className="kp-ag-install-btn"
                      disabled={savingRule}
                      onClick={() => void handleSaveBrainRule()}
                    >
                      {savingRule ? 'Saving…' : 'Save to Brain'}
                    </button>
                    <button
                      type="button"
                      className="kp-ag-head-icon"
                      aria-label="Dismiss Brain learning prompt"
                      onClick={() => setLearningHunk(null)}
                    >
                      <X size={12} />
                    </button>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

function AssistantTurnActions({
  turn,
  previousUserPrompt,
  projectId,
  agents = [],
  verticals = [],
  modelRoutes = [],
  onRepromptTurn,
  onToast,
}: {
  turn: ClientRichBrainTurn;
  previousUserPrompt: string;
  projectId?: string;
  agents?: Agent[];
  verticals?: EngineeringVertical[];
  modelRoutes?: ModelRoute[];
  onRepromptTurn?: (
    promptText: string,
    opts: { modelId?: string; routeId?: string; agentId?: string; verticalId?: string },
  ) => void;
  onToast: (msg: string) => void;
}): ReactElement {
  const [repromptOpen, setRepromptOpen] = useState(false);
  const [lessonOpen, setLessonOpen] = useState(false);
  const [whyOpen, setWhyOpen] = useState(false);
  const [lessonType, setLessonType] = useState<'best_practice' | 'lesson_learned'>('best_practice');
  const [lessonTitle, setLessonTitle] = useState('');
  const [lessonBody, setLessonBody] = useState('');
  const [savingLesson, setSavingLesson] = useState(false);
  const [copied, setCopied] = useState(false);

  const openLessonDrawer = () => {
    const firstSentence = turn.content
      .replace(/```[\s\S]*?```/g, '')
      .replace(/[#*_`]/g, '')
      .trim()
      .split(/\n+/)[0]
      ?.slice(0, 96) || 'Captured engineering takeaway';
    setLessonTitle(firstSentence);
    setLessonBody(turn.content.replace(/```[\s\S]*?```/g, '').trim().slice(0, 800));
    setLessonOpen((v) => !v);
    setRepromptOpen(false);
    setWhyOpen(false);
  };

  const handleSaveLesson = async () => {
    if (lessonTitle.trim().length < 3 || lessonBody.trim().length < 5) return;
    setSavingLesson(true);
    try {
      await api.createMemoryEntry({
        title: lessonTitle.trim(),
        content: lessonBody.trim(),
        type: lessonType,
        scope: projectId ? 'project' : 'organization',
        projectId,
        source: `agent_turn:${turn.model || 'brain'}`,
      });
      setLessonOpen(false);
      onToast(`Saved ${lessonType === 'lesson_learned' ? 'Lesson Learned' : 'Best Practice'} to Central Brain`);
    } catch (err) {
      onToast(err instanceof Error ? err.message : 'Failed to save to Central Brain');
    } finally {
      setSavingLesson(false);
    }
  };

  return (
    <div className="kp-ag-turn-actions">
      <div className="kp-ag-turn-action-row">
        {onRepromptTurn && previousUserPrompt && (
          <button
            type="button"
            className={`kp-ag-subtle-btn ${repromptOpen ? 'active' : ''}`}
            aria-label="Ask again with another model"
            aria-expanded={repromptOpen}
            onClick={() => {
              setRepromptOpen((v) => !v);
              setLessonOpen(false);
              setWhyOpen(false);
            }}
          >
            <RefreshCw size={14} aria-hidden="true" />
          </button>
        )}
        <button
          type="button"
          className={`kp-ag-subtle-btn ${lessonOpen ? 'active' : ''}`}
          aria-label="Save as a lesson"
          aria-expanded={lessonOpen}
          onClick={openLessonDrawer}
        >
          <Lightbulb size={14} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="kp-ag-subtle-btn"
          aria-label={copied ? 'Copied' : 'Copy the answer'}
          onClick={() => {
            void navigator.clipboard?.writeText(turn.content);
            setCopied(true);
            setTimeout(() => setCopied(false), 1400);
          }}
        >
          {copied ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
        </button>
        {turn.context && (
          <button
            type="button"
            className={`kp-ag-subtle-btn ${whyOpen ? 'active' : ''}`}
            aria-label="Why this answer"
            aria-expanded={whyOpen}
            onClick={() => {
              setWhyOpen((v) => !v);
              setRepromptOpen(false);
              setLessonOpen(false);
            }}
          >
            <CircleHelp size={14} aria-hidden="true" />
          </button>
        )}
      </div>

      {whyOpen && turn.context && <TurnWhyPanel context={turn.context} model={turn.model} />}

      {repromptOpen && onRepromptTurn && previousUserPrompt && (
        <div className="kp-ag-reprompt-panel" role="region" aria-label="Reprompt with another model or specialist">
          <div className="kp-ag-reprompt-group">
            <span className="kp-ag-reprompt-label">Models</span>
            <div className="kp-ag-reprompt-list">
              {BUILTIN_DYNAMIC_MODELS.map((m) => (
                <button
                  key={m.id}
                  type="button"
                  className="kp-ag-cli-chip"
                  onClick={() => {
                    setRepromptOpen(false);
                    onRepromptTurn(previousUserPrompt, { modelId: m.id });
                  }}
                >
                  <Cpu size={11} style={{ color: 'var(--cc-accent)' }} />
                  <span>{m.label}</span>
                </button>
              ))}
              {modelRoutes
                .filter((r) => r.enabled)
                .slice(0, 4)
                .map((route) => (
                  <button
                    key={route.id}
                    type="button"
                    className="kp-ag-cli-chip"
                    onClick={() => {
                      setRepromptOpen(false);
                      onRepromptTurn(previousUserPrompt, { modelId: route.modelId, routeId: route.id });
                    }}
                  >
                    <Cpu size={11} />
                    <span>{route.name}</span>
                  </button>
                ))}
            </div>
          </div>

          {agents.length > 0 && (
            <div className="kp-ag-reprompt-group">
              <span className="kp-ag-reprompt-label">Custom Agents</span>
              <div className="kp-ag-reprompt-list">
                {agents.slice(0, 5).map((ag) => (
                  <button
                    key={ag.id}
                    type="button"
                    className="kp-ag-cli-chip"
                    onClick={() => {
                      setRepromptOpen(false);
                      onRepromptTurn(previousUserPrompt, {
                        agentId: ag.id,
                        verticalId: ag.assignedVerticalIds[0],
                        modelId: ag.model && ag.model !== 'unspecified' ? ag.model : undefined,
                      });
                    }}
                  >
                    <Bot size={11} style={{ color: 'var(--cc-accent)' }} />
                    <span>{ag.name}</span>
                  </button>
                ))}
              </div>
            </div>
          )}

          {verticals.length > 0 && (
            <div className="kp-ag-reprompt-group">
              <span className="kp-ag-reprompt-label">Verticals</span>
              <div className="kp-ag-reprompt-list">
                {verticals.slice(0, 6).map((v) => (
                  <button
                    key={v.id}
                    type="button"
                    className="kp-ag-cli-chip"
                    onClick={() => {
                      setRepromptOpen(false);
                      onRepromptTurn(previousUserPrompt, { verticalId: v.id });
                    }}
                  >
                    <Layers size={11} />
                    <span>{v.code} · {v.name}</span>
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>
      )}

      {lessonOpen && (
        <div className="kp-ag-reprompt-panel" role="region" aria-label="Save lesson or best practice to Brain">
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
            <input
              className="cc-input"
              style={{ flex: 1, minWidth: 200, fontSize: 'var(--cc-fs-xs)' }}
              value={lessonTitle}
              onChange={(e) => setLessonTitle(e.target.value)}
              placeholder="Best practice or lesson title"
            />
            <select
              aria-label="Brain memory category"
              className="ag-inline-select"
              value={lessonType}
              onChange={(e) => setLessonType(e.target.value as 'best_practice' | 'lesson_learned')}
            >
              <option value="best_practice">Best Practice</option>
              <option value="lesson_learned">Lesson Learned</option>
            </select>
          </div>
          <textarea
            className="cc-textarea"
            rows={2}
            style={{ fontSize: 'var(--cc-fs-xs)' }}
            value={lessonBody}
            onChange={(e) => setLessonBody(e.target.value)}
          />
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
            <button type="button" className="cc-btn cc-btn-sm" onClick={() => setLessonOpen(false)}>
              Cancel
            </button>
            <button
              type="button"
              className="cc-btn cc-btn-primary cc-btn-sm"
              disabled={savingLesson || lessonTitle.trim().length < 3}
              onClick={() => void handleSaveLesson()}
            >
              <Brain size={11} />
              {savingLesson ? 'Saving…' : 'Save to Central Brain'}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function SwarmCoordinatorPanel({
  subagents,
  messages,
  running,
}: {
  subagents: SwarmSubagentProgress[];
  messages: SwarmBoardMessage[];
  running: boolean;
}): ReactElement | null {
  const [boardExpanded, setBoardExpanded] = useState(true);
  if (subagents.length === 0 && messages.length === 0) return null;

  const doneCount = subagents.filter((s) => s.status === 'completed').length;
  const failedCount = subagents.filter((s) => s.status === 'failed').length;

  return (
    <section className="kp-ag-swarm-panel" aria-label="Swarm Coordinator and Shared Message Board">
      <div className="kp-ag-swarm-head">
        <div className="kp-ag-swarm-title">
          {running ? (
            <Loader2 size={13} className="kp-spin" style={{ color: 'var(--cc-accent)' }} />
          ) : (
            <Network size={13} style={{ color: 'var(--cc-accent)' }} />
          )}
          <strong>Swarm Coordinator</strong>
          <span className="cc-mono kp-ag-sec-pill cc-num">
            {doneCount}/{subagents.length} completed
            {failedCount > 0 ? ` · ${failedCount} failed` : ''}
          </span>
        </div>
        <button
          type="button"
          className="kp-ag-subtle-btn"
          onClick={() => setBoardExpanded((v) => !v)}
        >
          <MessageSquare size={11} aria-hidden="true" />
          <span>Shared Board ({messages.length})</span>
          {boardExpanded ? <ChevronDown size={11} /> : <ChevronRight size={11} />}
        </button>
      </div>

      {subagents.length > 0 && (
        <div className="kp-ag-swarm-grid">
          {subagents.map((sub) => {
            const verdictClass =
              sub.verdict === 'PASS'
                ? 'is-pass'
                : sub.verdict === 'WARN'
                  ? 'is-warn'
                  : sub.verdict === 'NEEDS_REVIEW'
                    ? 'is-review'
                    : '';
            return (
              <div key={sub.id} className={`kp-ag-swarm-card is-${sub.status}`}>
                <div className="kp-ag-swarm-card-top">
                  <span className="kp-ag-swarm-card-ico" aria-hidden="true">
                    {sub.status === 'running' ? (
                      <Loader2 size={12} className="kp-spin" style={{ color: 'var(--cc-accent)' }} />
                    ) : sub.status === 'completed' ? (
                      <CheckCircle2 size={12} style={{ color: 'var(--cc-ok)' }} />
                    ) : sub.status === 'failed' ? (
                      <XCircle size={12} style={{ color: 'var(--cc-danger)' }} />
                    ) : (
                      <Bot size={12} style={{ color: 'var(--cc-text-3)' }} />
                    )}
                  </span>
                  <strong className="kp-ag-truncate">{sub.title}</strong>
                  <span className="cc-mono kp-ag-sec-pill">{sub.verticalCode}</span>
                  {sub.verdict && (
                    <span className={`cc-mono kp-ag-swarm-verdict ${verdictClass}`}>{sub.verdict}</span>
                  )}
                </div>
                <p className="kp-ag-swarm-card-summary">{sub.summary || sub.role}</p>
              </div>
            );
          })}
        </div>
      )}

      {boardExpanded && messages.length > 0 && (
        <div className="kp-ag-swarm-board" role="log" aria-label="Shared inter-agent message board">
          {messages.map((msg) => (
            <div key={msg.id} className={`kp-ag-swarm-msg is-${msg.kind}`}>
              <div className="kp-ag-swarm-msg-head">
                <span className="kp-ag-swarm-msg-from">{msg.author}</span>
                {msg.verticalCode && (
                  <span className="cc-mono kp-ag-sec-pill">{msg.verticalCode}</span>
                )}
                <span className={`cc-mono kp-ag-swarm-msg-kind is-${msg.kind}`}>
                  {msg.kind === 'verdict' && <AlertTriangle size={10} aria-hidden="true" />}
                  {msg.kind}
                </span>
                <span className="cc-mono cc-num kp-ag-swarm-msg-time">
                  {new Date(msg.timestamp).toLocaleTimeString([], {
                    hour: '2-digit',
                    minute: '2-digit',
                    second: '2-digit',
                  })}
                </span>
              </div>
              <div className="kp-ag-swarm-msg-body">{msg.text}</div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

export function AntigravityThreadView({
  loading = false,
  turns,
  checkpoints = [],
  sessionId,
  streaming,
  inLine = -1,
  liveThinking,
  liveTools,
  liveDelta,
  liveArtifacts,
  liveSwarmSubagents = [],
  liveSwarmMessages = [],
  liveDispatch = null,
  streamError,
  projectId,
  agents = [],
  verticals = [],
  modelRoutes = [],
  projects = [],
  onAppChanged,
  onRepromptTurn,
  onDispatchStepToHerdr,
  onSteerWithComment,
  onRewindCheckpoint,
  onCheckpointCreated,
  onOpenFile,
  onOpenReview,
  onDismissError,
  onToast,
}: AntigravityThreadViewProps): ReactElement {
  const [webDrawerOpen, setWebDrawerOpen] = useState(false);
  const [gitDiffText, setGitDiffText] = useState<string>('');
  const [gitBranch, setGitBranch] = useState<string>('');
  const [gitStat, setGitStat] = useState<FolderChanges | null>(null);
  const [shellOutput, setShellOutput] = useState<string>('');
  const [runningCmd, setRunningCmd] = useState<string | null>(null);
  const [rewindingCpId, setRewindingCpId] = useState<string | null>(null);
  const { ask, question } = useAsk();
  const rewind = async (checkpointId: string, truncateThread: boolean): Promise<void> => {
    setRewindingCpId(checkpointId);
    try {
      await onRewindCheckpoint?.(checkpointId, truncateThread);
    } finally {
      setRewindingCpId(null);
    }
  };

  useEffect(() => {
    let active = true;
    void api
      .getWorkspaceGitDiff(projectId)
      .then((res) => {
        if (!active || !res.attached) {
          if (active) setGitStat(null);
          return;
        }
        setGitStat(folderChanges(res.status ?? '', res.diff ?? ''));
      })
      .catch(() => {
        if (active) setGitStat(null);
      });
    return () => {
      active = false;
    };
  }, [projectId, turns.length, checkpoints.length]);

  const artifactDiffStat = useMemo(() => {
    const fileSet = new Set<string>();
    let added = 0;
    let removed = 0;
    for (const turn of turns) {
      for (const art of turn.artifacts) {
        if (art.diffs) {
          for (const d of art.diffs) {
            fileSet.add(d.filePath);
            added += d.after ? d.after.split('\n').length : 0;
            removed += d.before ? d.before.split('\n').length : 0;
          }
        }
      }
    }
    if (fileSet.size === 0 || added + removed === 0) return null;
    return { files: fileSet.size, added, removed, fresh: 0 };
  }, [turns]);

  const effectiveDiffStat = gitStat ?? artifactDiffStat;

  async function loadGitDiff(): Promise<void> {
    try {
      const res = await api.getWorkspaceGitDiff(projectId);
      setGitBranch(res.branch);
      setGitDiffText(
        res.attached
          ? [res.status ? `Status:\n${res.status}` : 'Working tree clean.', res.diff].filter(Boolean).join('\n\n')
          : 'No local checkout attached yet. Attach a local workspace to inspect live git diffs.',
      );
    } catch (err) {
      setGitDiffText(err instanceof Error ? err.message : 'Unable to load git diff');
    }
  }

  async function runWebCommand(cmd: string): Promise<void> {
    setRunningCmd(cmd);
    try {
      const res = await api.execWebShell(cmd, projectId);
      setShellOutput(
        `$ ${res.command} (${res.cwd} · ${res.durationMs}ms)\n${res.stdout}${res.stderr ? `\n${res.stderr}` : ''}`,
      );
    } catch (err) {
      setShellOutput(err instanceof Error ? err.message : 'Command failed');
    } finally {
      setRunningCmd(null);
    }
  }

  const attempts = planAttempts(
    turns.flatMap((turn) =>
      turn.artifacts
        .filter((art) => art.kind === 'plan' && art.orders?.length)
        .map((art) => {
          const key = planKey(turn.id, art.id);
          return { key, orders: art.orders ?? [], states: readLaunched(key).map((task) => task.status) };
        }),
    ),
  );

  if (loading && turns.length === 0 && !streaming) {
    return <ViewSkeleton shape="thread" label="Loading conversation" />;
  }

  return (
    <div className="kp-ag-thread-stream">
      {turns.map((turn) => {
        const turnCheckpoint = checkpoints.find((cp) => cp.turnId === turn.id);
        return (
          <article
            key={turn.id}
            className={`kp-ag-turn ${turn.role === 'user' ? 'user' : 'assistant'}`}
          >
            {turn.role === 'user' ? (
              <div className="kp-ag-user-msg">
                <UserText text={turn.content} />
                {turn.attachments && turn.attachments.length > 0 && (
                  <div className="kp-ag-attach-row">
                    {turn.attachments.map((att, i) => (
                      <AttachmentChip key={`${att.name}-${i}`} attachment={att} large />
                    ))}
                  </div>
                )}
              </div>
            ) : (
              <div className="kp-ag-assistant-msg">
                <div className="kp-ag-assistant-head">
                  <Bot size={13} style={{ color: 'var(--cc-accent)' }} />
                  {/* A control plane turn is the Orchestrator: its thread lives in Postgres, not in the interface server. */}
                  <span>{turn.state || turn.metrics?.provider === 'control-plane' ? 'Orchestrator' : 'Kepler Central Brain'}</span>
                  {turn.model && <span className="cc-mono kp-ag-sec-pill" title={turn.model}>{turn.model.split('/').pop()}</span>}
                  {turn.metrics?.durationMs && (
                    <span className="cc-mono kp-ag-thought-ms">
                      {(turn.metrics.durationMs / 1000).toFixed(1)}s
                      {turn.metrics.outputTokens ? ` · ${turn.metrics.outputTokens} tok` : ''}
                    </span>
                  )}
                  {turnCheckpoint && onRewindCheckpoint && (
                    <button
                      type="button"
                      className="kp-ag-rewind-btn"
                      disabled={rewindingCpId === turnCheckpoint.id}
                      title={`Time-Travel Rewind: restore ${turnCheckpoint.files.map((f) => f.filePath).join(', ')}`}
                      onClick={() => ask(rewindRemoval(turnCheckpoint.files, true), () => void rewind(turnCheckpoint.id, true))}
                    >
                      <RotateCcw size={10} />
                      <span>{rewindingCpId === turnCheckpoint.id ? 'Rewinding…' : 'Rewind'}</span>
                    </button>
                  )}
                </div>

                <ThinkingAndToolsAccordion thinking={turn.thinking} tools={turn.toolCalls} />
                <SafeMarkdownBlocks
                  text={splitActions(turn.artifacts.some((art) => art.orders?.length) ? withoutOrderBlocks(splitChoices(turn.content).body) : splitChoices(turn.content).body).body}
                  onOpenFile={onOpenFile}
                />
                <AnswerCut turn={turn} told={Boolean(streamError) && turn.id === turns[turns.length - 1]?.id} />
                {splitActions(turn.content).actions.some((action) => action.do !== 'launch') && (
                  <AppActionCard
                    turnId={turn.id}
                    actions={splitActions(turn.content).actions.filter((action) => action.do !== 'launch')}
                    skipped={splitActions(turn.content).skipped}
                    autoRun={!turn.appChanges && isFreshTurn(turn.createdAt)}
                    made={turn.appChanges === 'done'}
                    projects={projects}
                    verticals={verticals}
                    onDone={(touched) => onAppChanged?.(touched)}
                  />
                )}
                {onRepromptTurn && splitChoices(turn.content).choices.length > 0 && (
                  <div className="kp-ag-choices" role="group" aria-label="Choose an answer">
                    {splitChoices(turn.content).choices.map((choice) => (
                      <button key={choice} type="button" disabled={streaming || turn.id !== turns[turns.length - 1]?.id} onClick={() => onRepromptTurn(choice, {})}>
                        {choice}
                      </button>
                    ))}
                  </div>
                )}

                {turn.artifacts.map((art) => (
                  <ArtifactCard
                    key={art.id}
                    verticals={verticals}
                    artifact={art}
                    projectId={projectId}
                    sessionId={sessionId}
                    turnId={turn.id}
                    attempt={attempts.get(planKey(turn.id, art.id))}
                    autoLaunch={isFreshTurn(turn.createdAt) && splitActions(turn.content).actions.some((action) => action.do === 'launch')}
                    onDispatchStepToHerdr={onDispatchStepToHerdr}
                    onSteerWithComment={onSteerWithComment}
                    onRewindCheckpoint={onRewindCheckpoint}
                    checkpoints={checkpoints}
                    onCheckpointCreated={onCheckpointCreated}
                    onOpenFile={onOpenFile}
                    onToast={onToast}
                  />
                ))}

                {/* Mammouth.ai-style Reprompt with another Model/Agent + Save as Lesson Learned */}
                {!streaming && (
                  <AssistantTurnActions
                    turn={turn}
                    previousUserPrompt={
                      turns
                        .slice(0, turns.findIndex((t) => t.id === turn.id))
                        .reverse()
                        .find((t) => t.role === 'user')?.content || ''
                    }
                    projectId={projectId}
                    agents={agents}
                    verticals={verticals}
                    modelRoutes={modelRoutes}
                    onRepromptTurn={onRepromptTurn}
                    onToast={onToast}
                  />
                )}
              </div>
            )}
          </article>
        );
      })}

      {/* Completed Swarm Summary Board (remains visible after /swarm finishes until next turn) */}
      {!streaming && (liveSwarmSubagents.length > 0 || liveSwarmMessages.length > 0) && (
        <SwarmCoordinatorPanel
          subagents={liveSwarmSubagents}
          messages={liveSwarmMessages}
          running={false}
        />
      )}

      {/* Active Live Streaming Turn */}
      {streaming && (
        <article className="kp-ag-turn assistant live">
          <div className="kp-ag-assistant-msg">
            <div className="kp-ag-assistant-head">
              <Loader2 size={13} className="kp-spin" style={{ color: 'var(--cc-accent)' }} />
              <span>Orchestrator</span>
              <span className="cc-mono kp-ag-badge live">{inLine >= 0 ? 'In line' : 'Streaming'}</span>
            </div>
            {inLine >= 0 && (
              <p role="status">All the agents of this machine are at work. This answer starts by itself{inLine > 0 ? `, after ${inLine} before it` : ' when one ends'}.</p>
            )}

            {(liveSwarmSubagents.length > 0 || liveSwarmMessages.length > 0) && (
              <SwarmCoordinatorPanel
                subagents={liveSwarmSubagents}
                messages={liveSwarmMessages}
                running
              />
            )}

            {liveDispatch && liveDispatch.tasks.length > 0 && (
              <div className="kp-ag-dispatch">
                <div className="kp-ag-dispatch-head">
                  <Layers size={13} style={{ color: 'var(--cc-accent)' }} />
                  <span>Workers launched</span>
                  <span className="cc-mono kp-ag-badge">
                    {liveDispatch.tasks.length} task{liveDispatch.tasks.length === 1 ? '' : 's'}
                  </span>
                </div>
                <ul className="kp-ag-dispatch-list">
                  {liveDispatch.tasks.map((task) => (
                    <li key={task.taskId || task.title}>
                      <span className="kp-ag-dispatch-agent">{task.agent || 'worker'}</span>
                      <span className="kp-ag-dispatch-title">{task.title}</span>
                    </li>
                  ))}
                </ul>
              </div>
            )}

            {inLine < 0 && <ThinkingAndToolsAccordion thinking={liveThinking} tools={liveTools} running />}
            {liveDelta && <SafeMarkdownBlocks text={liveDelta} onOpenFile={onOpenFile} />}
            {liveArtifacts.map((art) => (
              <ArtifactCard
                key={art.id}
                verticals={verticals}
                artifact={art}
                projectId={projectId}
                sessionId={sessionId}
                onDispatchStepToHerdr={onDispatchStepToHerdr}
                onSteerWithComment={onSteerWithComment}
                onRewindCheckpoint={onRewindCheckpoint}
                checkpoints={checkpoints}
                onCheckpointCreated={onCheckpointCreated}
                onOpenFile={onOpenFile}
                onToast={onToast}
              />
            ))}
          </div>
        </article>
      )}

      {/* Upstream Error Notice (Never Silent) */}
      {streamError && (
        <ErrorStateCard
          message={streamError}
          onRetry={onDismissError}
          retryLabel="Dismiss"
        />
      )}

      {/* Time-Travel Checkpoints Strip (when edits were applied in this thread) */}
      {checkpoints.length > 0 && onRewindCheckpoint && (
        <div className="kp-ag-checkpoints-strip">
          <span className="kp-ag-cp-label">
            <History size={12} />
            <span>Checkpoints ({checkpoints.length})</span>
          </span>
          <div className="kp-ag-cp-list">
            {checkpoints.slice(0, 3).map((cp) => (
              <button
                key={cp.id}
                type="button"
                className="kp-ag-rewind-btn"
                disabled={rewindingCpId === cp.id}
                title={`Restore pre-edit snapshot: ${cp.files.map((f) => f.filePath).join(', ')}`}
                onClick={() => ask(rewindRemoval(cp.files, false), () => void rewind(cp.id, false))}
              >
                <RotateCcw size={10} />
                <span className="kp-ag-truncate" style={{ maxWidth: 160 }}>{cp.label}</span>
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Antigravity Signature "X files changed +A -D > [Review]" Summary Bar */}
      {effectiveDiffStat && (
        <div className="kp-ag-files-changed-bar" role="region" aria-label="Workspace file changes">
          <button
            type="button"
            className="kp-ag-files-changed-left"
            onClick={() => {
              const next = !webDrawerOpen;
              setWebDrawerOpen(next);
              if (next) void loadGitDiff();
            }}
          >
            <span className="kp-ag-files-count">
              {changedWords(effectiveDiffStat)}
            </span>
            {effectiveDiffStat.files > 0 && (
              <>
                <span className="kp-ag-diff-plus cc-mono">+{effectiveDiffStat.added}</span>
                <span className="kp-ag-diff-minus cc-mono">-{effectiveDiffStat.removed}</span>
              </>
            )}
            <ChevronRight size={13} className="kp-ag-files-chev" aria-hidden="true" />
          </button>

          {onOpenReview && (
            <button
              type="button"
              className="kp-ag-review-pill-btn"
              onClick={onOpenReview}
            >
              <FileText size={13} aria-hidden="true" />
              <span>Review</span>
            </button>
          )}
        </div>
      )}

      {/* Web-Electron Parity Utility Strip (Live Git Diff + Safe Web Shell) */}
      <div className="kp-ag-parity-strip">
        <button
          type="button"
          className="kp-ag-subtle-btn"
          onClick={() => {
            const next = !webDrawerOpen;
            setWebDrawerOpen(next);
            if (next) void loadGitDiff();
          }}
        >
          <GitBranch size={12} />
          <span>{webDrawerOpen ? 'Hide changes and checks' : 'Changes and checks'}</span>
        </button>

        {webDrawerOpen && (
          <div className="kp-ag-parity-drawer">
            <div className="kp-ag-parity-cmds">
              {(['git status', 'git diff --stat', 'git log', 'npm run lint', 'node -v'] as const).map((cmd) => (
                <button
                  key={cmd}
                  type="button"
                  className="kp-ag-cli-chip cc-mono"
                  disabled={runningCmd !== null}
                  onClick={() => void runWebCommand(cmd)}
                >
                  <Terminal size={11} style={{ color: 'var(--cc-accent)' }} />
                  <span>{runningCmd === cmd ? `${cmd}…` : cmd}</span>
                </button>
              ))}
            </div>
            {shellOutput && <pre className="kp-ag-parity-pre cc-mono">{shellOutput}</pre>}
            {gitDiffText && (
              <pre className="kp-ag-parity-pre cc-mono">
                {gitBranch ? `# Branch: ${gitBranch}\n` : ''}
                {gitDiffText}
              </pre>
            )}
          </div>
        )}
      </div>
      {question}
    </div>
  );
}
