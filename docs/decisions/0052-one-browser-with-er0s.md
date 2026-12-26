# 0052: One browser with er0s

- **Status:** Accepted
- **Date:** 2026-12-26
- **Changes:** [0033](0033-browser-plugin.md): on the computer of a person, the plugin can use the er0s browser

## Context

The Browser plugin opened an empty Chrome. To work signed in, somebody had to export cookies by hand, and they
expired. er0s now has a browser where each account of a person stays signed in, and where agents work without a
window.

## Decision

1. **The same browser.** When `KEPLER_ACCOUNT_BROWSER` names the er0s browser program, the Browser page offers its
   accounts. An owner or an admin picks one, or nobody. Nobody is the start.
2. **Off unless the owner of the machine names it.** The program opens signed in as that person: the variable is
   set only on a computer that one person uses, never on a shared server.
3. **The rules of 0033 stay**: the sites, the three levels, the Inbox, the refusal of passwords. The list of sites
   goes along with each page, and that browser stops any other document before it leaves.
4. **Kepler asks, it does not drive.** It sends open, read, press, write, key and scroll. It runs no script in a page
   and sees no cookie. That browser also refuses to press what pays, sends, publishes or deletes.
5. A server keeps the empty Chrome.

## Consequences

- One account is used by one agent at a time. A second one is told to wait.
- Kepler and er0s share one program and one place for the accounts: a fix there arrives in both.
