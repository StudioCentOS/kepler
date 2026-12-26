// A plan of a conversation: what was asked, the orders, and the work they started.
export interface ChatPlan {
  /** The answer that holds the plan. */
  turnId: string;
  projectId: string | null;
  conversationId: string | null;
  request: string;
  createdAt: string;
  valid: boolean;
  problems: string[];
  orders: string[];
  runId: string | null;
  runStatus: string | null;
  tasks: Array<{ taskId: string; title: string; status: string; summary: string }>;
  deletedAt: string | null;
}
