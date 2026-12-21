# 0029: One doctrine, kept in the Brain and read by every agent

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

The rules and lessons that agents follow live in several files on one machine: the instructions of one
CLI, a file of a personal vault, a document of another repository. An agent reads the file its own tool
loads and misses the others, and the same rule is written twice with different words.

## Decision

1. An organization has one doctrine: Brain entries of scope `organization` with the tag `doctrine`,
   one for each heading of the files it comes from.
2. `GET /api/v1/brain/doctrine` serves it to anyone in the organization, and `kepler-mcp` offers it to
   every agent as the tool `kepler_read_doctrine`: the list of sections, the rules that hold some words, or
   one section whole. An answer has a size limit and says how many rules it left out. It has its own
   tag in the contract: `KEPLER_MCP_TAGS=doctrine` gives an agent the rules and nothing else, because a tag
   filter also takes away the free `kepler_request`, which reaches every route.
3. The doctrine is not added to prompts. It is longer than a prompt can hold, so an agent asks for the
   part its work needs. The instructions of a direct conversation tell it to.
4. `import-brain doctrine <file.md>...` copies the files in. They stay the source for now: a section
   that changed gets a new version, and one that left its file is archived. When agents read the
   doctrine from Kepler every day, the files become copies generated from it.

`import-brain vault <folder>` is the importer of [0024](0024-owner-brain-single-vault.md). It names a
note by its path, as the Brain screen does, so notes imported from the screen are continued. Vault notes
arrive as drafts: the owner reads and searches them, and no prompt includes one until the owner
activates it.

## Consequences

- One question gives an agent the rules for its work, whichever CLI runs it.
- The files are read again only when someone runs the import.
- Secrets are replaced before a text is stored; the doctrine also loses personal data.
