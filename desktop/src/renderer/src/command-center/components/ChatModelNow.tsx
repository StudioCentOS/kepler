// The model that answers the next message, read from the same choice the message box keeps.
import { useEffect, useState, type ReactElement } from 'react';
import type { ChatOptions } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { answeringModelId, chatCliForModel, chatModelLabel, isOfferedChatModel } from '../composerCliChoices';
import { LAYOUT_STORAGE_KEY, parseLayoutPrefs } from '../workspaceLayout';
import { StatePill, Surface, SurfaceRow } from './Surface';

export interface ModelNow {
  name: string;
  note: string;
  available: boolean;
}

/** Its name and where it runs, in plain words. The same rule the message box follows in a project. */
export function modelNow(saved: string | undefined, options: Pick<ChatOptions, 'models' | 'default_model' | 'endpoint_name' | 'clis'>, cliId = 'claude-code'): ModelNow {
  // A saved model that is no longer offered goes back to automatic.
  const automatic = !saved || saved === 'auto' || !isOfferedChatModel(saved, options);
  const answering = answeringModelId(automatic ? 'auto' : saved, cliId, 'project');
  const id = answering === 'auto' ? options.default_model : answering;
  const model = options.models.find((m) => m.id === id);
  if (!id) return { name: 'No model yet', note: 'Add one below, or connect Claude, and the chat can answer.', available: false };
  const cli = model ? undefined : chatCliForModel(id, options.clis);
  const where = model?.source === 'claude' ? 'Claude, on your subscription' : cli ? cli.label : (options.endpoint_name ?? 'your model server');
  return {
    name: model?.label ?? chatModelLabel(id, options.clis) ?? id,
    note: `${automatic ? 'Automatic' : 'Your choice'}. Runs on ${where}. Change it under the message box.`,
    available: model?.available ?? cli?.available ?? false,
  };
}

/** The model of the next message, or null until it is known. Every page that names it reads it here. */
export function useModelNow(): ModelNow | null {
  const [options, setOptions] = useState<ChatOptions | null>(null);
  useEffect(() => {
    let live = true;
    api.chatOptions().then((next) => live && setOptions(next)).catch(() => undefined);
    return () => { live = false; };
  }, []);
  if (!options) return null;
  let saved: string | null = null;
  try { saved = window.localStorage.getItem(LAYOUT_STORAGE_KEY); } catch { /* a private window keeps nothing */ }
  const prefs = parseLayoutPrefs(saved);
  return modelNow(prefs.modelId, options, prefs.cliId ?? 'claude-code');
}

export function ChatModelNow(): ReactElement | null {
  const now = useModelNow();
  if (!now) return null;
  return (
    <Surface title="The chat uses">
      <ul className="kp-sf-rows">
        <SurfaceRow title={now.name} note={now.note}>
          <StatePill state={now.available ? 'ok' : 'bad'}>{now.available ? 'Answers' : 'Not available'}</StatePill>
        </SurfaceRow>
      </ul>
    </Surface>
  );
}
