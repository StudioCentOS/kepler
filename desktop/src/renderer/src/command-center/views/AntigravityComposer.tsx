// The chat composer: where the work runs on top, what is typed in the middle, and below it the
// pills that decide who answers and how much it may do by itself. Every choice here reaches the engine.
import { enterSends } from '../enterSends';
import { asMessage, searchLibrary } from '../librarySearch';
import type { LibraryEntry } from '../../../../shared/library';
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type ReactElement,
} from 'react';
import {
  Activity,
  ArrowUp,
  BookOpen,
  Bot,
  ChevronDown,
  Folder,
  FileText,
  FolderPlus,
  GitBranch,
  Globe,
  LayoutGrid,
  MessageSquare,
  Mic,
  MicOff,
  Monitor,
  Paperclip,
  Plus,
  Server,
  Shield,
  Slash,
  Sparkles,
  Split,
  Square,
  Terminal,
  Workflow,
  X,
  Zap,
  Volume2,
  VolumeX,
} from 'lucide-react';
import { api, type ClientBrainAttachment } from '../apiClient';
import type {
  Agent,
  ChatOptions,
  EngineeringVertical,
  HerdrCliProfile,
  HerdrMachine,
  Project,
  Repository,
} from '../../../../shared/commandCenter';
import { AttachmentChip } from '../components/AttachmentChip';
import { fitFiles } from '../attachmentFiles';
import { ComposerMenu, MenuItem } from '../components/composer/ComposerMenu';
import { activeModel, CliMenu, effortLabel } from '../components/composer/ModelMenu';

const ModelMenu = lazy(() => import('../components/composer/ModelMenuPanel').then((module) => ({ default: module.ModelMenu })));
import { answeringModelId, chatModelLabel, decodeChatModel, isOfferedChatModel, unresolvedModelLabel } from '../composerCliChoices';
import { initialVoiceState, stepVoice, stripWakePrefix, type VoiceEvent, type VoicePhase } from '../../../../shared/voiceSession';
import { decodeSegmentToMono16k, encodeWavPcm16, rmsLevel } from '../../../../shared/voiceAudio';
import { FolderPicker } from '../components/FolderPicker';
import {
  detectComposerTrigger,
  DOCUMENTATION_WORKFLOW,
  filterMentions,
  filterSlashWorkflows,
  type MentionItem,
  type SlashWorkflowItem,
} from '../agentManagerHelpers';
import '../components/composer/composer.css';

/** `planning` asks the Orchestrator; `fast` hands the prompt to one agent CLI in its own worktree. */
export type ComposerMode = 'planning' | 'fast';
/** `review` waits for a click before orders start; `turbo` starts the valid ones at once. */
export type ComposerAutonomy = 'review' | 'turbo';

type MenuKind = 'add' | 'machine' | 'project' | 'where' | 'model' | 'autonomy';

const ICON_SM = 12;
const ICON_MD = 14;
const ICON_LG = 16;

interface Props {
  compact: boolean;
  busy: boolean;
  streaming?: boolean;
  canManage: boolean;
  composerMode: ComposerMode;
  onChangeMode: (mode: ComposerMode) => void;
  autonomy: ComposerAutonomy;
  onChangeAutonomy: (autonomy: ComposerAutonomy) => void;
  selectedModelId: string;
  onChangeModelId: (modelId: string) => void;
  effort: string;
  onChangeEffort: (effort: string) => void;
  selectedAgentId: string;
  onChangeAgentId: (agentId: string) => void;
  dockCliId: string;
  onChangeCliId: (cliId: string) => void;
  cliModel: string;
  onChangeCliModel: (model: string) => void;
  machines: HerdrMachine[];
  machineId: string;
  onChangeMachineId: (machineId: string) => void;
  projects: Project[];
  projectId: string;
  onSelectProject: (projectId: string) => void;
  onOpenFolder?: (path: string) => void;
  selectedVerticalId: string;
  onChangeVerticalId: (verticalId: string) => void;
  dockPrompt: string;
  onChangePrompt: (prompt: string) => void;
  herdrCatalog: HerdrCliProfile[];
  verticals: EngineeringVertical[];
  repositories: Repository[];
  agents?: Agent[];
  attachments?: ClientBrainAttachment[];
  onChangeAttachments?: (next: ClientBrainAttachment[]) => void;
  onSelectRepoId: (repoId: string) => void;
  onSubmit: (overridePrompt?: string) => Promise<void>;
  onStopStream?: () => void;
  /** Answers read aloud. Nothing while this machine has no voice. */
  readAloud?: { on: boolean; speaking: boolean; onToggle: () => void; onHush: () => void };
  onSpawnSquad: () => Promise<void>;
  onProbeCapabilities: () => Promise<void>;
  onOpenMandateForm: () => void;
  onOpenAgentStudio?: (mode: 'agent' | 'vertical') => void;
  onOpenModelSettings?: () => void;
  onOpenRepoStudy?: () => void;
  onOpenBrowser?: (url?: string) => void;
  onToast: (message: string) => void;
}

export function AntigravityComposer({
  compact,
  busy,
  streaming = false,
  canManage,
  composerMode,
  onChangeMode,
  autonomy,
  onChangeAutonomy,
  selectedModelId,
  onChangeModelId,
  effort,
  onChangeEffort,
  selectedAgentId,
  onChangeAgentId,
  dockCliId,
  onChangeCliId,
  cliModel,
  onChangeCliModel,
  machines,
  machineId,
  onChangeMachineId,
  projects,
  projectId,
  onSelectProject,
  onOpenFolder,
  selectedVerticalId,
  onChangeVerticalId,
  dockPrompt,
  onChangePrompt,
  herdrCatalog,
  verticals,
  repositories,
  agents = [],
  attachments = [],
  onChangeAttachments,
  onSelectRepoId,
  onSubmit,
  onStopStream,
  readAloud,
  onSpawnSquad,
  onProbeCapabilities,
  onToast,
  onOpenMandateForm,
  onOpenAgentStudio,
  onOpenModelSettings,
  onOpenRepoStudy,
  onOpenBrowser,
}: Props): ReactElement {
  const [menu, setMenu] = useState<{ kind: MenuKind; anchor: HTMLElement } | null>(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  const [browsing, setBrowsing] = useState(false);
  const [options, setOptions] = useState<ChatOptions | null>(null);
  const single = composerMode === 'fast';

  // Read on arrival, and again when the menu opens so the usage figures are the latest.
  const modelMenuOpen = menu?.kind === 'model';
  useEffect(() => {
    let live = true;
    api
      .chatOptions()
      .then((next) => live && setOptions(next))
      .catch(() => live && setOptions((current) => current ?? { models: [], default_model: null, efforts: [], clis: [], agents: [], usage: [] }));
    return () => {
      live = false;
    };
  }, [modelMenuOpen]);

  // A saved model the engine no longer offers would make every message fail.
  useEffect(() => {
    if (options && selectedModelId !== 'auto' && !isOfferedChatModel(selectedModelId, options)) onChangeModelId('auto');
  }, [options, selectedModelId, onChangeModelId]);

  const toggle = (kind: MenuKind, anchor: HTMLElement): void => {
    setBrowsing(false);
    setMenu((current) => (current?.kind === kind ? null : { kind, anchor }));
  };
  const pill = (kind: MenuKind) => ({
    type: 'button' as const,
    'aria-haspopup': 'menu' as const,
    'aria-expanded': menu?.kind === kind,
    onClick: (event: { currentTarget: HTMLElement }) => toggle(kind, event.currentTarget),
  });

  const [highlightIdx, setHighlightIdx] = useState(0);
  const [dismissedTrigger, setDismissedTrigger] = useState<string | null>(null);
  const [dragging, setDragging] = useState(false);
  const [attachNote, setAttachNote] = useState('');
  const [listening, setListening] = useState(false);
  const [voicePhase, setVoicePhase] = useState<VoicePhase>('idle');
  const [standbyOn, setStandbyOn] = useState(false);
  const cardRef = useRef<HTMLFormElement | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  // The composer grows with what is typed, up to a cap, instead of scrolling inside a fixed three-row box.
  useLayoutEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
  }, [dockPrompt, compact]);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const recognitionRef = useRef<{ stop: () => void } | null>(null);
  const voiceRef = useRef(initialVoiceState());
  const voiceSeqRef = useRef(0);
  const applyVoice = (event: VoiceEvent) => {
    const step = stepVoice(voiceRef.current, event, Date.now(), () => `voice-${Date.now()}-${(voiceSeqRef.current += 1)}`);
    voiceRef.current = step.state;
    setVoicePhase(step.state.phase);
    return step.actions;
  };
  const wasStreamingRef = useRef(streaming);
  useEffect(() => {
    const was = wasStreamingRef.current;
    wasStreamingRef.current = streaming;
    if (streaming && !was) applyVoice({ type: 'replyStarted' });
    else if (!streaming && was) applyVoice({ type: 'replyDone' });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [streaming]);
  const promptRef = useRef(dockPrompt);
  promptRef.current = dockPrompt;

  type SpeechRecognitionCtor = new () => {
    lang: string;
    continuous: boolean;
    interimResults: boolean;
    onresult: ((ev: { resultIndex?: number; results: ArrayLike<{ 0?: { transcript?: string }; isFinal?: boolean }> }) => void) | null;
    onerror: (() => void) | null;
    onend: (() => void) | null;
    start: () => void;
    stop: () => void;
  };
  const speechCtor = useMemo(() => {
    if (typeof window === 'undefined') return undefined;
    const w = window as unknown as {
      SpeechRecognition?: SpeechRecognitionCtor;
      webkitSpeechRecognition?: SpeechRecognitionCtor;
    };
    return w.SpeechRecognition ?? w.webkitSpeechRecognition;
  }, []);
  const voiceAvailable = Boolean(speechCtor || window.kepler?.transcribeVoiceSegment);

  const mediaRef = useRef<{ stream: MediaStream; recorder: MediaRecorder } | null>(null);
  const mediaTimerRef = useRef<number | null>(null);
  const segmentTimerRef = useRef<number | null>(null);
  const mediaOkRef = useRef(false);

  const speakingRef = useRef(false);
  speakingRef.current = readAloud?.speaking ?? false;

  const handleFinalText = (text: string) => {
    // The microphone hears the answer too: that is not something the person said.
    if (speakingRef.current) return;
    for (const action of applyVoice({ type: 'final', text })) {
      if (action.kind === 'bargeIn') onStopStream?.();
      if (action.kind === 'submit') {
        const base = promptRef.current.trim();
        onChangePrompt(base ? `${base} ${action.text}` : action.text);
      }
    }
  };

  const feedSegmentText = (raw: string) => {
    const text = raw.trim();
    if (!text) return;
    if (!standbyRef.current && voiceRef.current.phase === 'idle') return;
    if (voiceRef.current.phase === 'idle') {
      const actions = applyVoice({ type: 'partial', text });
      if (!actions.some((a) => a.kind === 'listen')) return;
      setListening(true);
      const stripped = stripWakePrefix(text);
      if (stripped) handleFinalText(stripped);
      return;
    }
    handleFinalText(text);
  };

  const stopMedia = () => {
    if (mediaTimerRef.current) {
      window.clearInterval(mediaTimerRef.current);
      mediaTimerRef.current = null;
    }
    if (segmentTimerRef.current) {
      window.clearInterval(segmentTimerRef.current);
      segmentTimerRef.current = null;
    }
    const session = mediaRef.current;
    mediaRef.current = null;
    if (!session) return;
    try {
      session.recorder.stop();
    } catch {
      // Already stopped.
    }
    session.stream.getTracks().forEach((track) => track.stop());
  };

  // Local path: record 4-second segments, drop the silent ones, and let voxtype in
  // the main process transcribe the rest. Falls back to the web speech path below
  // when the desktop bridge (or voxtype itself) is unavailable.
  const startMediaRecognition = async (): Promise<boolean> => {
    if (mediaRef.current || !navigator.mediaDevices?.getUserMedia) return false;
    const transcribe = window.kepler?.transcribeVoiceSegment;
    if (!transcribe) return false;
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    } catch {
      return false;
    }
    const recorder = new MediaRecorder(stream);
    mediaRef.current = { stream, recorder };
    let chunks: Blob[] = [];
    recorder.ondataavailable = (event) => {
      if (event.data.size) chunks.push(event.data);
    };
    recorder.onstop = async () => {
      const stillActive = mediaRef.current?.recorder === recorder;
      const blob = new Blob(chunks, { type: recorder.mimeType || 'audio/webm' });
      chunks = [];
      if (!stillActive) return;
      try {
        recorder.start();
      } catch {
        return;
      }
      try {
        const samples = await decodeSegmentToMono16k(blob);
        if (rmsLevel(samples) < 0.008) return;
        const wav = encodeWavPcm16(samples);
        const bytes = new Uint8Array(wav);
        let binary = '';
        for (let i = 0; i < bytes.length; i += 0x8000) {
          binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
        }
        const text = await transcribe(btoa(binary));
        mediaOkRef.current = true;
        feedSegmentText(text);
      } catch {
        if (!mediaOkRef.current) {
          stopMedia();
          startWebkitRecognition();
        }
      }
    };
    mediaTimerRef.current = window.setInterval(() => applyVoice({ type: 'tick' }), 1000);
    // Close one segment every four seconds: ondataavailable alone never ends a
    // segment, so the recorder is stopped and restarted to hand the blob over.
    segmentTimerRef.current = window.setInterval(() => {
      const session = mediaRef.current;
      if (session?.recorder === recorder && recorder.state === 'recording') {
        try {
          recorder.stop();
        } catch {
          // Already stopping.
        }
      }
    }, 4000);
    try {
      recorder.start();
    } catch {
      stopMedia();
      return false;
    }
    return true;
  };

  // Standby: after one tap on the mic the recognizer keeps running so "hey kepler" wakes dictation
  // locally; a second tap silences it entirely. It never starts on its own: opening the app must
  // not ask for the microphone, and Firefox answers a recognizer start with a 785 MB model download.
  const standbyRef = useRef(false);
  const setStandby = (on: boolean) => {
    standbyRef.current = on;
    setStandbyOn(on);
  };
  const startWebkitRecognition = () => {
    if (!speechCtor || recognitionRef.current) return;
    const rec = new speechCtor();
    rec.lang = typeof navigator !== 'undefined' && navigator.language ? navigator.language : 'en-US';
    rec.continuous = true;
    rec.interimResults = true;
    rec.onresult = (ev) => {
      let partial = '';
      for (let i = ev.resultIndex ?? 0; i < ev.results.length; i += 1) {
        const res = ev.results[i];
        const text = res?.[0]?.transcript?.trim() ?? '';
        if (!text) continue;
        if (res?.isFinal) {
          handleFinalText(text);
        } else {
          partial += text;
        }
      }
      if (partial) {
        const actions = applyVoice({ type: 'partial', text: partial });
        if (actions.some((a) => a.kind === 'bargeIn')) onStopStream?.();
        if (actions.some((a) => a.kind === 'listen')) setListening(true);
      }
    };
    rec.onerror = () => {
      setStandby(false);
      applyVoice({ type: 'toggleOff' });
      setListening(false);
      recognitionRef.current = null;
    };
    rec.onend = () => {
      applyVoice({ type: 'tick' });
      if (standbyRef.current) {
        try {
          rec.start();
          return;
        } catch {
          // Fall through to idle below.
        }
      }
      setListening(false);
      recognitionRef.current = null;
    };
    recognitionRef.current = rec;
    try {
      rec.start();
    } catch {
      recognitionRef.current = null;
    }
  };

  const startRecognition = () => {
    if (window.kepler?.transcribeVoiceSegment) {
      void startMediaRecognition().then((ok) => {
        if (!ok) startWebkitRecognition();
      });
      return;
    }
    startWebkitRecognition();
  };

  useEffect(() => {
    return () => {
      setStandby(false);
      stopMedia();
      try {
        recognitionRef.current?.stop();
      } catch {
        // Ignore cleanup stop errors
      }
      recognitionRef.current = null;
    };
    // Only the cleanup runs on unmount; the recognizer starts from the mic button and lives in the ref.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const toggleVoiceDictation = () => {
    if (listening) {
      // One tap silences the microphone entirely, standby included, until the next tap.
      setStandby(false);
      applyVoice({ type: 'toggleOff' });
      stopMedia();
      try {
        recognitionRef.current?.stop();
      } catch {
        // Ignore stop errors
      }
      recognitionRef.current = null;
      setListening(false);
      return;
    }
    if (!voiceAvailable) return;
    readAloud?.onHush();
    setStandby(true);
    applyVoice({ type: 'toggleOn' });
    startRecognition();
    setListening(true);
  };

  const readFilesToAttachments = (fileList: FileList | File[]) => {
    if (!onChangeAttachments) return;
    const { accepted, refused } = fitFiles(Array.from(fileList), attachments.length);
    setAttachNote(refused.join(' '));
    if (accepted.length === 0) return;
    // Every file is read before the list changes once: two files dropped together both stay.
    void Promise.all(
      accepted.map(
        (file) =>
          new Promise<ClientBrainAttachment | null>((resolve) => {
            const reader = new FileReader();
            reader.onload = () => {
              const result = typeof reader.result === 'string' ? reader.result : '';
              const base64 = result.includes(',') ? result.split(',')[1] : result;
              resolve(base64 ? { name: file.name || 'pasted-image.png', mimeType: file.type || 'text/plain', dataBase64: base64, sizeBytes: file.size } : null);
            };
            reader.onerror = () => resolve(null);
            reader.readAsDataURL(file);
          }),
      ),
    ).then((read) => {
      const next = read.filter((item): item is ClientBrainAttachment => item !== null);
      if (next.length > 0) onChangeAttachments([...attachments, ...next]);
    });
  };

  const handleDrop = (e: DragEvent<HTMLFormElement>) => {
    e.preventDefault();
    setDragging(false);
    if (e.dataTransfer?.files?.length) {
      readFilesToAttachments(e.dataTransfer.files);
    }
  };

  const handlePaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const items = e.clipboardData?.files;
    if (items && items.length > 0) {
      readFilesToAttachments(items);
    }
  };

  const answeringId = answeringModelId(selectedModelId, dockCliId, projectId);
  const model = activeModel(options, answeringId);
  const modelEfforts = (() => {
    const decoded = decodeChatModel(answeringId);
    return decoded ? (options?.clis ?? []).find((cli) => cli.id === decoded.cliId)?.efforts : undefined;
  })();
  const agentName = options?.agents.find((a) => a.id === selectedAgentId)?.name;
  const project = projects.find((p) => p.id === projectId);
  const machine = machines.find((m) => m.id === machineId);
  const cli = herdrCatalog.find((c) => c.id === dockCliId);
  // Orders can only start by themselves in a project that has a folder to work on.
  const canTurbo = repositories.some((r) => r.projectId === projectId && r.localPath);
  const turbo = autonomy === 'turbo' && canTurbo;

  // The name read aloud starts with what is written on the button, as WCAG 2.5.3 asks.
  const modelPillName = `Model: ${
    single
      ? `${cli?.name ?? dockCliId}${cliModel ? ` ${cliModel}` : ''}`
      : `${agentName ? `${agentName} · ` : ''}${model?.label ?? chatModelLabel(answeringId, options?.clis ?? []) ?? unresolvedModelLabel(options !== null && options !== undefined)}${
          model?.source === 'claude' || (modelEfforts?.length ?? 0) > 0 ? ` ${effortLabel(effort)}` : ''
        }`
  }`;

  const trigger = useMemo(() => detectComposerTrigger(dockPrompt), [dockPrompt]);
  const triggerSignature = trigger ? `${trigger.kind}:${trigger.startIndex}:${trigger.query}` : null;

  // The skills and the prompts of the machine, read each time the menu opens: the files change outside too.
  const [library, setLibrary] = useState<LibraryEntry[]>([]);
  const slashOpen = trigger?.kind === '/';
  useEffect(() => {
    if (slashOpen) api.library().then((found) => setLibrary(found.entries), () => setLibrary([]));
  }, [slashOpen]);
  const slashItems = useMemo((): Array<SlashWorkflowItem | LibraryEntry> => {
    if (trigger?.kind !== '/') return [];
    // `/swarm` belongs to the local engine: the Orchestrator would only read it as text.
    const first = dockPrompt.slice(0, trigger.startIndex).trim() === '';
    const own = first ? filterSlashWorkflows(trigger.query).filter((w) => w.command !== '/swarm').slice(0, trigger.query ? 4 : 12) : [];
    const found = searchLibrary(library, trigger.query);
    // Whoever types a name wants what carries it; with nothing typed the whole library is there to scroll.
    return trigger.query ? [...own, ...found.slice(0, 12)] : [...found, ...own];
  }, [trigger, library, dockPrompt]);

  const activeSlashMode = useMemo<null | { kind: 'browser' | 'btw'; title: string; subtitle: string }>(() => {
    const trimmed = dockPrompt.trim();
    if (/^\/browser(?:\s|$)/i.test(trimmed)) {
      return {
        kind: 'browser',
        title: 'Live /browser Verifier',
        subtitle: 'Opens embedded preview, Chrome DevTools MCP bridge & live DOM/SEO audit',
      };
    }
    if (/^\/btw(?:\s|$)/i.test(trimmed)) {
      return {
        kind: 'btw',
        title: 'Side Question (/btw)',
        subtitle: 'Runs in the right panel without disrupting the main conversation thread',
      };
    }
    return null;
  }, [dockPrompt]);

  const mentionItems = useMemo(() => {
    if (trigger?.kind !== '@') return [];
    const base = filterMentions(trigger.query, verticals, herdrCatalog, repositories);
    const q = trigger.query.trim().toLowerCase();
    const extra: MentionItem[] = [];
    for (const a of agents) {
      if (!q || a.name.toLowerCase().includes(q) || a.provider.toLowerCase().includes(q)) {
        extra.push({
          kind: 'vertical',
          id: a.assignedVerticalIds[0] || selectedVerticalId,
          token: `@${a.name.replace(/\s+/g, '-')}`,
          label: a.name,
          meta: `Custom Agent · ${a.provider} (${a.model || 'auto'})`,
        });
      }
    }
    return [...extra.slice(0, 4), ...base].slice(0, 10);
  }, [trigger, verticals, herdrCatalog, repositories, agents, selectedVerticalId]);

  const autocompleteVisible =
    Boolean(trigger) &&
    triggerSignature !== dismissedTrigger &&
    ((trigger?.kind === '/' && slashItems.length > 0) ||
      (trigger?.kind === '@' && mentionItems.length > 0));

  useEffect(() => {
    setHighlightIdx(0);
  }, [triggerSignature]);

  // The arrows walk a list longer than its box.
  const optionsRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    optionsRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' });
  }, [highlightIdx, autocompleteVisible]);

  const applySlashWorkflow = (wf: SlashWorkflowItem | LibraryEntry) => {
    setDismissedTrigger(null);
    setMenu(null);
    if ('kind' in wf) {
      const before = trigger ? dockPrompt.slice(0, trigger.startIndex) : '';
      void api.libraryEntry(wf.kind, wf.id).then(
        (entry) => {
          onChangePrompt(before + asMessage(entry.kind, entry.id, entry.text));
          textareaRef.current?.focus();
        },
        (cause) => onToast(cause instanceof Error ? cause.message : 'It did not open.'),
      );
      return;
    }
    if (wf.mode === 'action') {
      if (wf.actionId === 'btw') {
        onChangePrompt('/btw ');
        textareaRef.current?.focus();
        return;
      }
      onChangePrompt('');
      if (wf.actionId === 'spawn_squad') void onSpawnSquad();
      else if (wf.actionId === 'probe') void onProbeCapabilities();
      else if (wf.actionId === 'mandate') onOpenMandateForm();
      else if (wf.actionId === 'open_browser') onOpenBrowser?.();
      return;
    }
    onChangeMode(wf.mode);
    if (wf.verticalId) onChangeVerticalId(wf.verticalId);
    onChangePrompt(wf.templatePrompt || '');
    textareaRef.current?.focus();
  };

  const applyMention = (item: MentionItem) => {
    if (!trigger) return;
    const prefix = dockPrompt.slice(0, trigger.startIndex);
    const nextText = `${prefix}${item.token} `;
    onChangePrompt(nextText);
    setDismissedTrigger(null);
    if (item.kind === 'vertical' && item.id) onChangeVerticalId(item.id);
    else if (item.kind === 'cli' && item.id) onChangeCliId(item.id);
    else if (item.kind === 'repo' && item.id) onSelectRepoId(item.id);
    textareaRef.current?.focus();
  };

  const insertTriggerChar = (ch: '/' | '@') => {
    setMenu(null);
    const trimmed = dockPrompt;
    const next = trimmed.length === 0 || /\s$/.test(trimmed) ? `${trimmed}${ch}` : `${trimmed} ${ch}`;
    onChangePrompt(next);
    setDismissedTrigger(null);
    textareaRef.current?.focus();
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (autocompleteVisible && trigger) {
      const count = trigger.kind === '/' ? slashItems.length : mentionItems.length;
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setHighlightIdx((idx) => (idx + 1) % count);
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        setHighlightIdx((idx) => (idx - 1 + count) % count);
        return;
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault();
        if (trigger.kind === '/' && slashItems[highlightIdx]) {
          applySlashWorkflow(slashItems[highlightIdx]);
        } else if (trigger.kind === '@' && mentionItems[highlightIdx]) {
          applyMention(mentionItems[highlightIdx]);
        }
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        setDismissedTrigger(triggerSignature);
        return;
      }
    }

    if (enterSends(e, window.matchMedia('(pointer: coarse)').matches)) {
      e.preventDefault();
      if (!busy && canManage && dockPrompt.trim()) {
        void onSubmit();
      }
    }
  };

  const handleFormSubmit = (e: FormEvent) => {
    e.preventDefault();
    setMenu(null);
    void onSubmit();
  };

  return (
    <form
      ref={cardRef}
      className={`ag-composer-card kp-composer cc-ring-host${dragging ? ' dragging' : ''}`}
      onSubmit={handleFormSubmit}
      onDragOver={(e) => {
        e.preventDefault();
        if (!dragging) setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={handleDrop}
    >
      {/* Live / Slash Workflow or @ Mention Autocomplete Menu */}
      {autocompleteVisible && trigger && (
        <div
          ref={optionsRef}
          className="ag-autocomplete"
          role="listbox"
          aria-label={trigger.kind === '/' ? 'Slash workflows' : 'Context mentions'}
        >
          <div className="ag-autocomplete-head">
            <span>
              {trigger.kind === '/' ? (library.length > 0 ? 'Actions, skills and prompts: type to search' : 'Actions') : 'Mention a repo, agent or CLI'}
            </span>
            <span className="cc-mono">↑↓ · Enter · Esc</span>
          </div>
          {trigger.kind === '/'
            ? slashItems.map((wf, idx) => (
                <button
                  key={'kind' in wf ? `${wf.kind}:${wf.id}` : wf.command}
                  type="button"
                  role="option"
                  aria-selected={idx === highlightIdx}
                  className={`ag-autocomplete-item ${idx === highlightIdx ? 'active' : ''}`}
                  onMouseEnter={() => setHighlightIdx(idx)}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    applySlashWorkflow(wf);
                  }}
                >
                  <div className="ag-autocomplete-main">
                    <span className="ag-autocomplete-cmd">{'kind' in wf ? `/${wf.id}` : wf.command}</span>
                    <span className="ag-autocomplete-title">{'kind' in wf ? (wf.kind === 'skill' ? 'Skill' : 'Prompt') : wf.title}</span>
                  </div>
                  <div className="ag-autocomplete-desc">{wf.description}</div>
                </button>
              ))
            : mentionItems.map((item, idx) => (
                <button
                  key={`${item.kind}-${item.token}-${idx}`}
                  type="button"
                  role="option"
                  aria-selected={idx === highlightIdx}
                  className={`ag-autocomplete-item ${idx === highlightIdx ? 'active' : ''}`}
                  onMouseEnter={() => setHighlightIdx(idx)}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    applyMention(item);
                  }}
                >
                  <div className="ag-autocomplete-main">
                    <span className="ag-autocomplete-cmd">{item.token}</span>
                    <span className="ag-autocomplete-title">{item.label}</span>
                  </div>
                  <div className="ag-autocomplete-desc">{item.meta}</div>
                </button>
              ))}
        </div>
      )}

      {menu?.kind === 'add' && (
        <ComposerMenu anchor={menu.anchor} label="Add context or action" onClose={closeMenu}>
          <div className="kp-cm-scroll">
            {onChangeAttachments && (
              <MenuItem icon={<Paperclip size={ICON_MD} />} label="Attach files" onClick={() => { closeMenu(); fileInputRef.current?.click(); }} />
            )}
            <MenuItem icon={<Sparkles size={ICON_MD} />} label="Mention" hint="@" onClick={() => insertTriggerChar('@')} />
            <MenuItem icon={<Slash size={ICON_MD} />} label="Actions" hint="/" onClick={() => insertTriggerChar('/')} />
            <hr />
            {onOpenBrowser && <MenuItem icon={<Globe size={ICON_MD} />} label="Open the browser preview" onClick={() => { closeMenu(); onOpenBrowser(); }} />}
            {onOpenRepoStudy && <MenuItem icon={<BookOpen size={ICON_MD} />} label="Study a repository" onClick={() => { closeMenu(); onOpenRepoStudy(); }} />}
            <MenuItem icon={<FileText size={ICON_MD} />} label="Write the documentation" disabled={!projectId} onClick={() => applySlashWorkflow(DOCUMENTATION_WORKFLOW)} />
            {onOpenAgentStudio && <MenuItem icon={<Bot size={ICON_MD} />} label="Create an agent" onClick={() => { closeMenu(); onOpenAgentStudio('agent'); }} />}
            <MenuItem icon={<LayoutGrid size={ICON_MD} />} label="Spawn a 3-agent squad" disabled={busy || !canManage} onClick={() => { closeMenu(); void onSpawnSquad(); }} />
            <MenuItem icon={<Activity size={ICON_MD} />} label="Check the tools on this machine" disabled={busy} onClick={() => { closeMenu(); void onProbeCapabilities(); }} />
            <MenuItem icon={<GitBranch size={ICON_MD} />} label="Assign a continuous mandate" onClick={() => { closeMenu(); onOpenMandateForm(); }} />
          </div>
        </ComposerMenu>
      )}
      {menu?.kind === 'machine' && (
        <ComposerMenu anchor={menu.anchor} label="Where it runs" onClose={closeMenu}>
          <div className="kp-cm-head">Runs on</div>
          <MenuItem icon={<Monitor size={ICON_MD} />} label="This Computer" checked={!single || !machine} onClick={() => { onChangeMachineId(''); closeMenu(); }} />
          {machines.map((m) => (
            <MenuItem
              key={m.id}
              icon={<Server size={ICON_MD} />}
              label={m.label}
              detail={single ? m.host : 'For a single agent only'}
              disabled={!single}
              checked={single && m.id === machineId}
              onClick={() => { onChangeMachineId(m.id); closeMenu(); }}
            />
          ))}
        </ComposerMenu>
      )}
      {menu?.kind === 'project' && (
        <ComposerMenu anchor={menu.anchor} label="Project" onClose={closeMenu}>
          <div className="kp-cm-head">Project</div>
          {browsing && onOpenFolder ? (
            <div className="kp-cm-folders">
              <FolderPicker value="" startOpen onChange={(path) => { closeMenu(); onOpenFolder(path); }} />
            </div>
          ) : (
            <div className="kp-cm-scroll">
              {[...projects].sort((a, b) => a.name.localeCompare(b.name)).map((p) => (
                <MenuItem key={p.id} icon={<Folder size={ICON_MD} />} label={p.name} checked={p.id === projectId} onClick={() => { onSelectProject(p.id); closeMenu(); }} />
              ))}
              {onOpenFolder && (
                <>
                  <hr />
                  <MenuItem icon={<FolderPlus size={ICON_MD} />} label="Open a folder…" onClick={() => setBrowsing(true)} />
                </>
              )}
            </div>
          )}
        </ComposerMenu>
      )}
      {menu?.kind === 'model' && !single && (
        <Suspense fallback={null}>
          <ModelMenu
            anchor={menu.anchor}
            onClose={closeMenu}
            options={options}
            modelId={answeringId}
            onModel={onChangeModelId}
            onCli={onChangeCliId}
            effort={effort}
            onEffort={onChangeEffort}
            agentId={selectedAgentId}
            onAgent={onChangeAgentId}
            onOpenModelSettings={onOpenModelSettings}
          />
        </Suspense>
      )}
      {menu?.kind === 'model' && single && (
        <CliMenu anchor={menu.anchor} onClose={closeMenu} catalog={herdrCatalog} cliId={dockCliId} onCli={(id) => { onChangeCliId(id); onChangeCliModel(''); }} model={cliModel} onModel={onChangeCliModel} effort={effort} onEffort={onChangeEffort} />
      )}
      {menu?.kind === 'autonomy' && (
        <ComposerMenu anchor={menu.anchor} label="Autonomy" onClose={closeMenu}>
          <div className="kp-cm-head">Autonomy</div>
          <MenuItem icon={<Shield size={ICON_MD} />} label="Review first" detail="Orders wait for your click, unless you ask to start them" checked={!turbo} onClick={() => { onChangeAutonomy('review'); closeMenu(); }} />
          <MenuItem
            icon={<Zap size={ICON_MD} />}
            label="Turbo"
            detail={canTurbo ? 'Valid orders start at once. Changes to Kepler itself still ask.' : 'Needs a project with a folder'}
            disabled={!canTurbo}
            checked={turbo}
            onClick={() => { onChangeAutonomy('turbo'); closeMenu(); }}
          />
        </ComposerMenu>
      )}

      <div className="kp-composer-context">
        <button {...pill('machine')} className="kp-pill" aria-label={`Where it runs: ${single && machine ? machine.label : 'This Computer'}`}>
          {single && machine ? <Server size={ICON_MD} aria-hidden="true" /> : <Monitor size={ICON_MD} aria-hidden="true" />}
          <span>{single && machine ? machine.label : 'This Computer'}</span>
          <ChevronDown size={ICON_SM} aria-hidden="true" />
        </button>
        <button {...pill('project')} className="kp-pill" aria-label={`Project: ${project?.name ?? 'No project'}`}>
          <Folder size={ICON_MD} aria-hidden="true" />
          <span>{project?.name ?? 'No project'}</span>
          <ChevronDown size={ICON_SM} aria-hidden="true" />
        </button>
      </div>

      <div className="kp-composer-input">
      {attachments.length > 0 && (
        <div className="kp-ag-attach-row" style={{ padding: '0 4px 8px' }}>
          {attachments.map((att, idx) => (
            <AttachmentChip key={`${att.name}-${idx}`} attachment={att} onRemove={() => onChangeAttachments?.(attachments.filter((_, i) => i !== idx))} />
          ))}
        </div>
      )}

      {attachNote && (
        <p className="kp-ag-attach-note" role="status">
          {attachNote}
        </p>
      )}

      <input
        ref={fileInputRef}
        type="file"
        multiple
        accept="image/*,.ts,.tsx,.js,.jsx,.json,.md,.py,.go,.rs,.css,.html,.txt,.yml,.yaml"
        style={{ display: 'none' }}
        onChange={(e) => {
          if (e.target.files?.length) readFilesToAttachments(e.target.files);
          e.target.value = '';
        }}
      />


      <input
        ref={fileInputRef}
        type="file"
        multiple
        accept="image/*,.ts,.tsx,.js,.jsx,.json,.md,.py,.go,.rs,.css,.html,.txt,.yml,.yaml"
        style={{ display: 'none' }}
        onChange={(e) => {
          if (e.target.files?.length) readFilesToAttachments(e.target.files);
          e.target.value = '';
        }}
      />

      {activeSlashMode && (
        <div className={`kp-ag-composer-mode-banner is-${activeSlashMode.kind}`} role="status">
          <span className="kp-ag-composer-mode-ico">
            {activeSlashMode.kind === 'browser' ? <Globe size={ICON_SM} aria-hidden="true" /> : <MessageSquare size={ICON_SM} aria-hidden="true" />}
          </span>
          <strong>{activeSlashMode.title}</strong>
          <span className="kp-ag-composer-mode-sub">{activeSlashMode.subtitle}</span>
        </div>
      )}

      <textarea
        ref={textareaRef}
        aria-label="Ask anything"
        className={`ag-composer-textarea ${compact ? 'compact' : ''}`}
        rows={1}
        placeholder="Ask anything, @ to mention, / for actions"
        value={dockPrompt}
        onChange={(e) => {
          onChangePrompt(e.target.value);
          setDismissedTrigger(null);
        }}
        onPaste={handlePaste}
        onKeyDown={handleKeyDown}
      />

      <div className="kp-composer-bar">
        <button {...pill('add')} className="kp-pill is-icon" aria-label="Add context or actions">
          <Plus size={ICON_LG} aria-hidden="true" />
        </button>
        <button {...pill('model')} className="kp-pill is-model" aria-label={modelPillName}>
          {single ? (
            <>
              <Terminal size={ICON_MD} aria-hidden="true" />
              <span>{cli?.name ?? dockCliId}</span>
              {cliModel && (
                <>
                  {' '}
                  <em>{cliModel}</em>
                </>
              )}
            </>
          ) : (
            <>
              {agentName && <Bot size={ICON_MD} aria-hidden="true" />}
              <span>{agentName ? `${agentName} · ` : ''}{model?.label ?? chatModelLabel(answeringId, options?.clis ?? []) ?? unresolvedModelLabel(options !== null && options !== undefined)}</span>
              {(model?.source === 'claude' || (modelEfforts?.length ?? 0) > 0) && (
                <>
                  {' '}
                  <em>{effortLabel(effort)}</em>
                </>
              )}
            </>
          )}
          <ChevronDown size={ICON_SM} aria-hidden="true" />
        </button>

        <span className="kp-composer-space" />

        {!single && (
          <button {...pill('autonomy')} className={`kp-pill${turbo ? ' is-turbo' : ''}`} aria-label={`Autonomy: ${turbo ? 'Turbo' : 'Review'}`}>
            {turbo ? <Zap size={ICON_MD} aria-hidden="true" /> : <Shield size={ICON_MD} aria-hidden="true" />}
            <span>{turbo ? 'Turbo' : 'Review'}</span>
            <ChevronDown size={ICON_SM} aria-hidden="true" />
          </button>
        )}
        {readAloud && (
          <button
            type="button"
            className="kp-pill is-icon"
            aria-pressed={readAloud.on}
            aria-label={readAloud.speaking ? 'Stop the voice' : 'Read answers aloud'}
            title={readAloud.speaking ? 'Stop the voice' : `Read answers aloud: ${readAloud.on ? 'on' : 'off'}`}
            onClick={readAloud.speaking ? readAloud.onHush : readAloud.onToggle}
          >
            {readAloud.speaking ? <Square size={ICON_MD} aria-hidden="true" /> : readAloud.on ? <Volume2 size={ICON_LG} aria-hidden="true" /> : <VolumeX size={ICON_LG} aria-hidden="true" />}
          </button>
        )}
        {voiceAvailable && (
          <button
            type="button"
            className="kp-pill is-icon"
            aria-pressed={listening}
            aria-label={listening ? 'Stop voice dictation' : 'Voice dictation'}
            title={listening ? 'Stop voice dictation' : 'Voice dictation'}
            onClick={toggleVoiceDictation}
          >
            {listening ? <MicOff size={ICON_LG} style={{ color: 'var(--cc-danger)' }} aria-hidden="true" /> : <Mic size={ICON_LG} aria-hidden="true" />}
          </button>
        )}
        {standbyOn && voiceAvailable && (
          <span className="kp-voice-status" role="status" aria-live="polite" data-state={voicePhase}>
            {voicePhase === 'speaking' ? 'Speaking' : voicePhase === 'listening' || voicePhase === 'followup' ? 'Listening' : 'Hey Kepler'}
          </span>
        )}
        {streaming && onStopStream ? (
          <button type="button" className="kp-ag-send-round is-stop" aria-label="Stop response" title="Stop response" onClick={onStopStream}>
            <Square size={ICON_MD} aria-hidden="true" />
          </button>
        ) : (
          <button type="submit" className="kp-ag-send-round" disabled={busy || !canManage || !dockPrompt.trim()} aria-label="Send message" title="Send message (Enter)">
            <ArrowUp size={ICON_LG} aria-hidden="true" />
          </button>
        )}
      </div>
      </div>
    </form>
  );
}
