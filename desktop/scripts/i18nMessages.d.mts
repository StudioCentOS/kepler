export function messagesOf(source: string, file: string): { found: Map<string, string>; pieces: Set<string> };
export function interfaceMessages(): { found: Map<string, string>; pieces: string[] };
export function catalogs(): Array<{ name: string; path: string; pieces: string[]; messages: Record<string, string> }>;
