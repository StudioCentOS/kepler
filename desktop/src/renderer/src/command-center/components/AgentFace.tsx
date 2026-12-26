import { BotAvatar, type BotAvatarShading } from 'bot-avatars';
import type { ReactElement } from 'react';
import { agentFaceSeed, agentFaceState, agentFaceType } from '../agentFace';

interface AgentFaceProps {
  /** The agent id: the same id always draws the same creature. */
  id: string;
  /** The person-facing name, used as the canvas's accessible label. */
  name: string;
  /** The registry status: running agents hop, offline ones sleep, the rest idle. */
  status?: string | null;
  size?: number;
  shading?: BotAvatarShading;
  theme?: 'auto' | 'dark' | 'light';
  /** A still face, for long tables; the animation resumes only where it matters. */
  paused?: boolean;
  className?: string;
}

export function AgentFace({
  id,
  name,
  status,
  size = 40,
  // Fur is worked out pixel by pixel, half a second before the first letter can be typed, and nobody sees it this small.
  shading = size <= 24 ? 'smooth' : 'fabric',
  theme = 'auto',
  paused = false,
  className,
}: AgentFaceProps): ReactElement {
  return (
    <BotAvatar
      type={agentFaceType(id)}
      seed={agentFaceSeed(id)}
      state={agentFaceState(status)}
      size={size}
      shading={shading}
      theme={theme}
      paused={paused}
      aria-label={name}
      role="img"
      className={['kp-agent-face', className].filter(Boolean).join(' ')}
      style={{ width: size, height: size }}
    />
  );
}
