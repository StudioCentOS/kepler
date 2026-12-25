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

/** A number about an agent, with the events it is made of. `null` was not measured, and is not a zero. */
export interface HistoryMeasure {
  value: number | null;
  events: { id: string; at: string; about: string | null; text: string | null }[];
}

export interface HistoryAgent {
  /** `machine/terminal`, or the start of its session where the terminal is not known. */
  id: string;
  projects: string[];
  /** Whether its messages are orders. */
  lead: boolean;
  orders: HistoryMeasure;
  closed: HistoryMeasure;
  reopened: HistoryMeasure;
  /** Seconds from a request to its proof. */
  proof: HistoryMeasure;
  unanswered: HistoryMeasure;
  errors: HistoryMeasure;
  votes: HistoryMeasure;
}

export interface HistoryMessage {
  id: string;
  at: string;
  from: string | null;
  to: string | null;
  /** Who wrote words that have no agent on them. */
  author: 'person' | 'unknown' | null;
  project: string;
  /** `null` where numbers alone are kept. */
  text: string | null;
  letters: number | null;
  arrived: boolean;
  /** Seconds to the first message back. */
  answeredAfter: number | null;
}

export interface AgentHistory {
  available: boolean;
  /** The name of this machine in the ids. */
  here: string;
  machines: { name: string; readAt: string | null; partial: boolean }[];
  agents: HistoryAgent[];
  messages: HistoryMessage[];
  cut: boolean;
}

/** A machine the terminals are joined to, besides this one. */
export interface TerminalMachine {
  name: string;
  state: string;
}
