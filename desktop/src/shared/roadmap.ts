/** One request of the owner: a card of the board, with who follows it and what closed it. */
export interface RoadmapRow {
  id: string;
  key: string;
  projectId: string;
  project: string;
  title: string;
  words: string;
  theme: string;
  state: 'open' | 'in_progress' | 'merged' | 'online' | 'proved' | 'double' | 'dropped';
  closed: boolean;
  personal: boolean;
  /** `machine/agent`. */
  follower?: string;
  followerStopped: boolean;
  waitingForOwner: boolean;
  reason?: string;
  proof?: { saw: string; where: string; machine: string };
  evidence: string[];
  ticked: boolean;
  closedBy?: string;
  closedAt?: string;
  doubleOf?: string;
  /** The person signed in may tick it. */
  mine: boolean;
  createdAt: string;
}

export interface Roadmap {
  rows: RoadmapRow[];
  /** Personal rows of other people: only how many. */
  personal: { total: number; closed: number };
  round: { nobodyFollows: string[]; olderThanSevenDays: string[]; closedToday: string[] };
}
