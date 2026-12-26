// The library of the machine: skills and prompts kept as files (crates/control-plane/src/library.rs).
export type LibraryKind = 'skill' | 'prompt';

export interface LibraryEntry {
  kind: LibraryKind;
  /** Its place in the folder: `rust`, or `video/teaser`. */
  id: string;
  name: string;
  description: string;
  /** A skill only a person starts, by its name. */
  byHand: boolean;
  updatedAt: string;
}

export interface LibraryDocument extends LibraryEntry {
  text: string;
  revision: string;
}

/** One request a skill was tried on, answered with it and without it. */
export interface SkillTrialCase {
  ask: string;
  expected: string;
  withSkill: string;
  without: string;
  verdict: 'better' | 'same' | 'worse' | 'unknown';
  why: string;
}
