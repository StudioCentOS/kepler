/** An agent in a terminal of the machine of the server, or of one it is joined to. */
export interface AgentTerminal {
  id: string;
  name: string | null;
  agent: string | null;
  place: string | null;
  folder: string | null;
  status: string | null;
}

/** What an agent asks, when the answer is one of the lines on its screen. */
export interface TerminalQuestion {
  options: string[];
  /** Stands for the question that was read. The server refuses an answer to another one. */
  mark: string;
}

/** A machine the terminals are joined to, besides this one. */
export interface TerminalMachine {
  name: string;
  state: string;
}
