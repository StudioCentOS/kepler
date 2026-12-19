// Which Market skills count as installed. A skill can live in two places: the Governor's ingested documents, and the
// organization registry that a Market install writes to. Reading only the first left a freshly installed skill
// looking uninstalled, so the card offered Install again.

export interface SlugOnly {
  slug: string;
}

export function installedSkillSlugs(governor: readonly SlugOnly[], registry: readonly SlugOnly[]): Set<string> {
  return new Set([...governor, ...registry].map((skill) => skill.slug.toLowerCase()));
}
