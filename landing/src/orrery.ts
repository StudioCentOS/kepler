// The three example orders of the first screens. They work without the drawing behind them, which only follows.
type Phase = "idle" | "run" | "checks" | "review" | "wait" | "merged" | "discarded";

const NAMES = ["Limit requests at checkout", "Fix the sign-in test", "Translate the invoice"];
const SAYS: Record<Phase, string> = {
  idle: "Ready to send",
  run: "An agent is working in its own worktree",
  checks: "The checks are running",
  review: "A second model is reading the change",
  wait: "Checked and reviewed. It waits for you",
  merged: "Merged into main",
  discarded: "Discarded. Main did not change",
};
const NEXT: Partial<Record<Phase, [Phase, number]>> = { run: ["checks", 2600], checks: ["review", 2600], review: ["wait", 2600] };

const canvas = document.querySelector<HTMLCanvasElement>("#scene");
const lists = [...document.querySelectorAll<HTMLUListElement>("[data-orders]")];
const said = document.getElementById("orders-said");
const phases: Phase[] = canvas ? JSON.parse(canvas.dataset.state ?? "{}").phases : [];

function move(index: number, phase: Phase) {
  phases[index] = phase;
  draw();
  dispatchEvent(new CustomEvent("orrery:state", { detail: { phases: [...phases] } }));
  const next = NEXT[phase];
  if (next) setTimeout(() => move(index, next[0]), next[1]);
}

const canSend = (phase: Phase) => phase === "idle" || phase === "merged" || phase === "discarded";

function act(index: number, action: string) {
  const phase = phases[index];
  if (action === "send" && canSend(phase)) move(index, "run");
  if (phase !== "wait") return;
  if (action === "merge" || action === "discard") {
    move(index, action === "merge" ? "merged" : "discarded");
    if (said) said.textContent = action === "merge" ? `“${NAMES[index]}” is in main, because you said yes.` : `“${NAMES[index]}” is gone, and main is as it was.`;
  }
}

const rows = lists.flatMap((list) => NAMES.map((name, index) => {
  const row = document.createElement("li");
  const words = document.createElement("div");
  const title = document.createElement("b");
  const state = document.createElement("span");
  const buttons = document.createElement("div");
  title.textContent = name;
  words.append(title, state);
  const actions = list.dataset.orders === "send" ? [["send", "Send"]] : [["merge", "Merge"], ["discard", "Discard"]];
  for (const [action, label] of actions) {
    const button = document.createElement("button");
    button.type = "button";
    button.dataset.action = action;
    button.textContent = label;
    button.setAttribute("aria-label", `${label}: ${name}`);
    if (action === "merge") button.className = "yes";
    button.addEventListener("click", () => act(index, action));
    buttons.append(button);
  }
  row.append(document.createElement("i"), words, buttons);
  list.append(row);
  return { index, row, state, buttons };
}));

function draw() {
  for (const { index, row, state, buttons } of rows) {
    const phase = phases[index];
    row.dataset.phase = phase;
    state.textContent = SAYS[phase];
    for (const button of buttons.querySelectorAll("button")) button.disabled = button.dataset.action === "send" ? !canSend(phase) : phase !== "wait";
  }
}

if (canvas && phases.length) {
  phases.forEach((phase, index) => { if (NEXT[phase]) move(index, phase); });
  draw();
  addEventListener("orrery:pick", (event) => {
    const { kind, index } = (event as CustomEvent<{ kind: "order" | "sun"; index?: number }>).detail;
    const waiting = phases.indexOf("wait");
    if (kind === "sun") {
      if (waiting >= 0) act(waiting, "merge");
    } else if (index !== undefined) act(index, phases[index] === "wait" ? "merge" : "send");
  });
  // The room is an extra: the words, the buttons and the photograph are already on the page.
  const saving = (navigator as Navigator & { connection?: { saveData?: boolean } }).connection?.saveData;
  if (!saving && canvas.dataset.scene) {
    const script = document.createElement("script");
    script.src = canvas.dataset.scene;
    script.async = true;
    document.body.append(script);
  }
}
