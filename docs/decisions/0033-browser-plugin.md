# 0033: The Browser plugin

- **Status:** Accepted
- **Date:** 2026-12-23
- **Changes:** [0011](0011-browser-is-a-permissioned-tool.md): a second way to give agents a browser, off by default

## Context

Decision 0011 gave an agent a browser only on a loopback page a person had opened in the desktop app, with a
script wired by hand. Agents could not check a page that is online, and nothing said how far they could go.

## Decision

1. **It is a plugin** ([0031](0031-kepler-plugins.md)): nobody has it until somebody installs it.
2. **A person lists the sites.** The browser opens those and their subdomains, on the port that was written.
   Every document that wants to load in the page is checked before it leaves, redirects included.
3. **Three levels.** *Look*: open, read, scroll. *Ask*: each click, word or key waits in the Inbox for a
   person, five minutes at the most, and happens only if the page is still the one that was shown. *Act*: no
   question. A new organization starts at *look*.
4. **Passwords and cards are never typed by an agent.** To open a site signed in, an owner or an admin gives
   the cookies of the listed sites. They are sealed like any other secret, counted but never shown, loaded in a
   browser that lives in memory, and removed with the site.
5. **An agent does not change the rules.** The operations that choose level, sites and cookies, and the one
   that answers an approval, are not among the tools of the MCP server.
6. The text of a page is content written by somebody else. The answer says so to who reads it.

## Consequences

- It uses the Chrome or Chromium of the machine Kepler runs on, or the one in `KEPLER_BROWSER`. There is no
  new dependency.
- One browser for each organization, one step at a time, closed after ten quiet minutes. New windows and
  downloads are refused.
- A listed page can still load pictures and scripts from elsewhere, as in any browser.
- Decision 0011 stays for the preview of the desktop app.
