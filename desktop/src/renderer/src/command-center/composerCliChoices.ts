import type { HerdrCliProfile } from '../../../shared/commandCenter';

export interface CliChoiceGroups {
  installed: HerdrCliProfile[];
  unavailable: HerdrCliProfile[];
}

/**
 * The composer only offers a CLI it can actually launch. The probe proves the binary exists; sign-in
 * is not checked, so the label says "Installed" and never "Ready".
 */
export function groupCliChoices(catalog: readonly HerdrCliProfile[]): CliChoiceGroups {
  const installed: HerdrCliProfile[] = [];
  const unavailable: HerdrCliProfile[] = [];
  for (const cli of catalog) {
    if (cli.binaryInstalledLocally) installed.push(cli);
    else unavailable.push(cli);
  }
  return { installed, unavailable };
}

export function cliUnavailableReason(cli: HerdrCliProfile): string {
  return `${cli.name} is not installed on this machine. Install the ${cli.binary} binary to use it.`;
}

export function cliStateLabel(cli: HerdrCliProfile): string {
  if (!cli.binaryInstalledLocally) return 'Not installed';
  const version = cli.localVersion ? ` ${cli.localVersion}` : '';
  const models =
    (cli.models?.length ?? 0) > 0
      ? `${cli.models?.length} ${cli.models?.length === 1 ? 'model' : 'models'}`
      : cli.modelsOpen
        ? 'open model list'
        : 'own model picker';
  return `Installed${version} · sign-in unverified · ${models}`;
}

/** One CLI as the chat options offer it: the cascade's first level. */
export interface ChatCliChoice {
  id: string;
  label: string;
  available: boolean;
  models: string[];
  /** Wire spelling is `models_open`; both are accepted where this shape is built by hand. */
  modelsOpen?: boolean;
  models_open?: boolean;
  efforts: string[];
}

/** Catalog id to chat model prefix. Only these CLIs can answer an Orchestrator turn today. */
const CHAT_PREFIX: Record<string, string> = {
  'claude-code': 'claude',
  'codex-cli': 'codex',
  opencode: 'opencode',
};

const PREFIX_CLI: Record<string, string> = {
  claude: 'claude-code',
  codex: 'codex-cli',
  opencode: 'opencode',
};

/** The chat prefix for a catalog CLI, or undefined when it cannot answer chat turns. */
export function chatCliPrefix(cliId: string): string | undefined {
  return CHAT_PREFIX[cliId];
}

/**
 * Encodes a picked model the way the turn backend reads it: `codex:<model>`. An empty
 * model stays a bare prefix (`codex:`), which the backend reads as the CLI's own default.
 */
export function encodeChatModel(cliId: string, model: string): string {
  const prefix = CHAT_PREFIX[cliId];
  return prefix ? `${prefix}:${model.trim()}` : model;
}

/** Reads an encoded chat model id back into its CLI and model. Null for endpoint ids. */
export function decodeChatModel(id: string): { cliId: string; model: string } | null {
  const separator = id.indexOf(':');
  if (separator < 0) return null;
  const cliId = PREFIX_CLI[id.slice(0, separator)];
  return cliId ? { cliId, model: id.slice(separator + 1) } : null;
}

/** The CLI behind a selected chat model id, when the options carry it. */
export function chatCliForModel(id: string, clis: readonly ChatCliChoice[]): ChatCliChoice | undefined {
  const decoded = decodeChatModel(id);
  return decoded ? clis.find((cli) => cli.id === decoded.cliId) : undefined;
}

/** What the model button says when no model name is known: still loading, or nothing is chosen. */
export function unresolvedModelLabel(optionsLoaded: boolean): string {
  return optionsLoaded ? 'Choose a model' : 'Loading models…';
}

/**
 * The model that answers a chat message. In a project, Claude Code answers in the thread itself, and a
 * choice left on `auto` means its Sonnet: what is sent and what the button says must agree on that.
 */
export function answeringModelId(selected: string, cliId: string, projectId: string | undefined): string {
  const open = !selected || selected === 'auto';
  return open && cliId === 'claude-code' && projectId ? 'claude:sonnet' : selected;
}

/** The label the pill shows for a CLI-encoded selection the model list does not carry. */
export function chatModelLabel(id: string, clis: readonly ChatCliChoice[]): string | undefined {
  const decoded = decodeChatModel(id);
  if (!decoded) return undefined;
  if (decoded.model) return decoded.model;
  const cli = clis.find((entry) => entry.id === decoded.cliId);
  return cli ? `${cli.label} default` : undefined;
}

/**
 * Whether a saved selection is still offered: a listed model id, or a CLI-encoded id
 * whose CLI is installed and whose model is known (or the CLI keeps an open list).
 * Unknown while options are still loading, so a saved choice is never reset on a guess.
 */
export function isOfferedChatModel(
  id: string,
  options: { models: readonly { id: string }[]; clis?: readonly ChatCliChoice[] } | null,
): boolean {
  if (!id || id === 'auto' || !options) return true;
  if (options.models.some((model) => model.id === id)) return true;
  const decoded = decodeChatModel(id);
  if (!decoded) return false;
  const cli = (options.clis ?? []).find((entry) => entry.id === decoded.cliId);
  if (!cli?.available) return false;
  return decoded.model === '' || cli.modelsOpen || cli.models_open || cli.models.includes(decoded.model);
}
