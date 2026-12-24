import { createContext, useContext, type ReactElement } from 'react';
import { AgentFace } from '../AgentFace';

/** Which creature each member of the swarm on screen is. */
export const FacesContext = createContext<Map<string, string>>(new Map());

/** A member's face; only who is working moves. The creature is drawn small inside its square, so it is drawn larger and cut to size. */
export function SwarmFace({ name, size, tile = false, status }: { name: string; size: number; tile?: boolean; status?: string }): ReactElement {
  const id = useContext(FacesContext).get(name) ?? name;
  return (
    <span className={tile ? 'kp-sw-face is-tile' : 'kp-sw-face'} style={{ width: size, height: size }}>
      <AgentFace id={id} name={name} size={Math.round(size * (tile ? 1.45 : 1.7))} status={status} paused={status !== 'running'} />
    </span>
  );
}
