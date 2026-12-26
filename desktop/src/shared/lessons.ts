/** What the reviews taught about one file of a project (crates/control-plane/src/brain/lessons.rs). */
export interface Lesson {
  id: string;
  statement: string;
  evidence: string;
  regression_test: string | null;
  status: 'draft' | 'pending' | 'verified' | 'rejected' | 'superseded';
  reviewer: string | null;
  source: string;
  rule: string;
  file_path: string;
  occurrences: number;
  updated_at: string;
}
