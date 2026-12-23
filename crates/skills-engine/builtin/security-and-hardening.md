Read the change as somebody who wants to misuse it.

- Who may call this? Check the session, the role and that the record belongs to the caller's organization,
  on the server, on every path that reaches the data.
- What comes from outside? Validate type, size and allowed values at the edge. Bind values in queries, never
  join them into the text. The same holds for shell commands, file paths, HTML and addresses to fetch.
- A path from a user is resolved first and then compared with the folder it must stay in. An address from a
  user must not reach the private network.
- Secrets come from the environment or a vault. They do not go into code, logs, errors, addresses or tests.
- Limit size, time and number of attempts wherever somebody can ask again.
- An error tells the user what to do, and keeps the internals in the log.

Report each finding with the file and line, the input that triggers it, what it gives away and the smallest
fix. Add a test that fails without the fix. Do not report what you could not follow to its effect.
