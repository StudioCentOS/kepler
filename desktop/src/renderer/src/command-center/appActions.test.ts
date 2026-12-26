import { expect, test } from 'vitest';
import { actionDetail, describeAction, isFreshTurn, needsConfirmation, readAction, splitActions, summarizeAction } from './appActions';

test('action lines leave the answer and fenced or unknown ones stay text', () => {
  const answer = [
    'I will set it up.',
    'ACTION: {"do":"create_project","name":"shop","agents":["Frontend Engineering"]}',
    'ACTION: {"do":"delete_project","project":"shop"}',
    '```',
    'ACTION: {"do":"set_team","project":"shop","agents":["QA"]}',
    '```',
  ].join('\n');

  const { body, actions } = splitActions(answer);

  expect(actions).toEqual([{ do: 'create_project', name: 'shop', agents: ['Frontend Engineering'] }]);
  expect(body).toContain('delete_project');
  expect(body).toContain('set_team');
  expect(body).not.toContain('create_project');
});

test('an incomplete action is not offered and a bad schedule is dropped', () => {
  // Without agents Kepler chooses the team; without a name there is nothing to make.
  expect(readAction('{"do":"create_project","name":"shop","purpose":"sell bread"}')).toMatchObject({ agents: [], purpose: 'sell bread' });
  expect(readAction('{"do":"create_project","agents":["Frontend Engineering"]}')).toBeNull();
  expect(readAction('not json')).toBeNull();
  const routine = readAction('{"do":"add_automation","project":"shop","name":"Sweep","prompt":"look","daily":"25:00","every_minutes":1}');
  expect(describeAction(routine!)).toContain('when you press Run');
});

test('a drawing keeps the shapes it knows and says what will be drawn', () => {
    const action = readAction(JSON.stringify({ do: 'draw', project: 'shop', shapes: [{ kind: 'box', text: 'API', x: 0 }, { kind: 'script', text: 'no' }, { kind: 'arrow', from: 'a', to: 'b' }] }));
    expect(action).toMatchObject({ do: 'draw', project: 'shop', shapes: [{ kind: 'box', text: 'API', x: 0 }, { kind: 'arrow', from: 'a', to: 'b' }] });
    expect(describeAction(action!)).toBe('Draw on the whiteboard of shop, 2 shapes: API');
    expect(readAction(JSON.stringify({ do: 'draw', project: 'shop', shapes: [] }))).toBeNull();
});
test('only a human-first automation asks the owner for a click', () => {
  const normal = readAction('{"do":"add_automation","project":"shop","name":"Sweep","prompt":"look"}');
  expect(normal).toMatchObject({ do: 'add_automation', project: 'shop', name: 'Sweep', prompt: 'look' });
  expect(needsConfirmation(normal!)).toBe(false);
  const human = readAction('{"do":"add_automation","project":"shop","name":"Sweep","prompt":"look","human_first":true}');
  expect(human).toMatchObject({ do: 'add_automation', human_first: true });
  expect(needsConfirmation(human!)).toBe(true);
  expect(needsConfirmation(readAction('{"do":"draw","project":"shop","shapes":[{"kind":"box","text":"A"}]}')!)).toBe(false);
  expect(describeAction(normal!)).toContain('runs through the Orchestrator');
  expect(describeAction(human!)).toContain('human-first');
});

const note = (n: number): string => `ACTION: {"do":"add_note","project":"shop","for":"project","title":"Note ${n}","text":"Long text ${n}"}`;

test('a team set-up of a dozen actions runs whole, not only the first eight', () => {
  const answer = ['Team ready.', 'ACTION: {"do":"set_team","project":"shop","agents":["QA"]}', ...Array.from({ length: 11 }, (_, i) => note(i))].join('\n');
  const { body, actions, skipped } = splitActions(answer);
  expect(actions).toHaveLength(12);
  expect(skipped).toBe(0);
  expect(body).toBe('Team ready.');
});

test('actions past the limit are counted and never left in the answer as raw JSON', () => {
  const { body, actions, skipped } = splitActions(Array.from({ length: 45 }, (_, i) => note(i)).join('\n'));
  expect(actions).toHaveLength(40);
  expect(skipped).toBe(5);
  expect(body).not.toContain('ACTION');
});

test('a list of changes shows one short line per note and keeps the text apart', () => {
  const action = readAction('{"do":"add_note","project":"shop","for":"Security Engineering","title":"Open question","text":"A very long paragraph about the proxy."}')!;
  expect(summarizeAction(action)).toBe('Note for Security Engineering in shop: “Open question”');
  expect(summarizeAction(action)).not.toContain('paragraph');
  expect(actionDetail(action)).toBe('A very long paragraph about the proxy.');
});

test('only a fresh answer runs its changes by itself', () => {
  const now = Date.parse('2026-12-19T23:30:00Z');
  expect(isFreshTurn('2026-12-19T23:28:00Z', now)).toBe(true);
  expect(isFreshTurn('2026-12-19T22:00:00Z', now)).toBe(false);
  expect(isFreshTurn('not a date', now)).toBe(false);
});

test('a card and a goal are read from an answer and shown as one short line', () => {
  const { actions } = splitActions(
    [
      'ACTION: {"do":"add_goal","project":"shop","title":"Ship safely"}',
      'ACTION: {"do":"add_task","project":"shop","title":"Block origins","agent":"Security Engineering","goal":"Ship safely","priority":"urgent"}',
      'ACTION: {"do":"add_task","project":"shop"}',
    ].join('\n'),
  );
  expect(actions).toHaveLength(2);
  expect(actions[1]).toMatchObject({ do: 'add_task', title: 'Block origins', priority: undefined });
  expect(summarizeAction(actions[1]!)).toBe('Card in shop: “Block origins” for Security Engineering');
  expect(summarizeAction(actions[0]!)).toBe('Goal in shop: “Ship safely”');
});

test('the launch action takes no arguments and is read from an answer', () => {
  const { actions } = splitActions('ACTION: {"do":"launch"}');
  expect(actions).toEqual([{ do: 'launch' }]);
});

test('moving, deleting and stopping are read, and a delete waits for the owner', () => {
  const move = readAction('{"do":"move_task","project":"shop","title":"Fix login","status":"in_review"}');
  expect(move).toEqual({ do: 'move_task', project: 'shop', title: 'Fix login', status: 'in_review' });
  expect(needsConfirmation(move!)).toBe(false);
  expect(readAction('{"do":"move_task","project":"shop","title":"Fix login","status":"archived"}')).toBeNull();
  const remove = readAction('{"do":"delete_task","project":"shop","title":"Fix login"}');
  expect(needsConfirmation(remove!)).toBe(true);
  expect(describeAction(remove!)).toBe('Delete the card “Fix login” from the Task board of shop');
  // The server runs these for every client: the window neither reads nor shows them as plain JSON.
  expect(readAction('{"do":"stop_workers","project":"shop"}')).toBeNull();
  const split = splitActions('Stopping.\nACTION: {"do":"stop_workers","project":"shop"}\nACTION: {"do":"merge_branch","project":"shop","branch":"work/a/b"}\nACTION: {"do":"tell_lead","project":"shop","text":"Fix it"}\nACTION: {"do":"ask_owner","about":"release","title":"Ship"}\nDone.');
  expect(split.actions).toEqual([]);
  expect(split.body).toBe('Stopping.\nDone.');
});

test('hides a launch written without its JSON', () => {
  expect(splitActions('I start it.\nACTION: launch').body).toBe('I start it.');
});

test('a project, a note and an automation are changed by name, and only what was asked', () => {
  expect(readAction('{"do":"edit_project","project":"shop","name":"Shop two"}')).toEqual({ do: 'edit_project', project: 'shop', name: 'Shop two', branch: undefined, archived: undefined });
  expect(readAction('{"do":"edit_project","project":"shop"}')).toBeNull();
  expect(readAction('{"do":"edit_note","project":"shop","title":"Tone"}')).toBeNull();
  expect(readAction('{"do":"set_automation","project":"shop","name":"Sweep","paused":"yes"}')).toBeNull();
  const archive = readAction('{"do":"edit_project","project":"shop","archived":true}')!;
  expect(describeAction(archive)).toBe('Project shop: move it to the archive');
  expect(needsConfirmation(archive)).toBe(false);
  expect(needsConfirmation(readAction('{"do":"delete_automation","project":"shop","name":"Sweep"}')!)).toBe(true);
});

test('only a page and a theme that exist are opened', () => {
  expect(readAction('{"do":"open_page","page":"Cloud"}')).toMatchObject({ do: 'open_page', page: 'cloud' });
  expect(readAction('{"do":"open_page","page":"https://example.test"}')).toBeNull();
  expect(readAction('{"do":"set_theme","theme":"blue"}')).toBeNull();
  expect(describeAction(readAction('{"do":"open_page","page":"market","search":"review"}')!)).toBe('Open Market, searching “review”');
});

test('an install asked in chat waits for the owner and names the program that will run', () => {
  const install = readAction('{"do":"install","name":"Chrome DevTools MCP"}')!;
  expect(needsConfirmation(install)).toBe(true);
  expect(summarizeAction(install)).toContain('npx -y chrome-devtools-mcp@latest');
});
