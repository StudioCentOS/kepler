/** An agent in a terminal of the machine of the server, or of one it is joined to. */
export interface AgentTerminal {
  id: string;
  name: string | null;
  agent: string | null;
  place: string | null;
  folder: string | null;
  status: string | null;
}
