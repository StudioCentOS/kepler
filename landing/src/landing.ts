import { mount } from "ascii.rest";
import * as galaxy from "ascii.rest/pieces/galaxy";
import "./orrery";

// Decorative ASCII strip; the library shows a still frame for reduced motion.
const galaxyEl = document.getElementById("galaxy");
if (galaxyEl) mount(galaxyEl, galaxy);

// Responsive navigation: one list, inline when the row fits and a native popover when it does not.
const header = document.querySelector<HTMLElement>(".site-header");
const inner = header?.querySelector<HTMLElement>(".header-inner");
const menu = header?.querySelector<HTMLElement>(".site-menu");
const menuButton = header?.querySelector<HTMLButtonElement>(".menu-button");

if (header && inner && menu && menuButton) {
  let lastWidth = 0;

  const syncExpanded = () => {
    const open = !header.classList.contains("is-wide") && menu.matches(":popover-open");
    menuButton.setAttribute("aria-expanded", String(open));
  };

  const fitNavigation = () => {
    const wasWide = header.classList.contains("is-wide");
    const wasOpen = !wasWide && menu.matches(":popover-open");

    header.classList.add("is-measuring");
    header.classList.add("is-wide");
    const wide = inner.scrollWidth <= inner.clientWidth + 1;
    header.classList.toggle("is-wide", wide);

    if (wide) {
      menu.removeAttribute("popover");
    } else {
      menu.setAttribute("popover", "auto");
      if (wasOpen) {
        try {
          if (!menu.matches(":popover-open")) menu.showPopover();
        } catch {
          // The layout stays usable without reopening.
        }
      }
    }

    header.classList.remove("is-measuring");
    syncExpanded();
  };

  const resize = () => {
    const width = inner.clientWidth;
    const collapsed = !header.classList.contains("is-wide");
    if (collapsed && width <= lastWidth && width !== 0) return;
    lastWidth = width;
    fitNavigation();
  };

  menu.addEventListener("toggle", syncExpanded);
  new ResizeObserver(resize).observe(inner);
  if (document.fonts?.ready) void document.fonts.ready.then(resize);
  resize();
}

// Copy buttons: Invoker Commands where available, one shared handler with an async clipboard fallback.
const timers = new WeakMap<HTMLButtonElement, number>();
let lastMessage = "";

function legacyCopy(text: string): boolean {
  const previousFocus = document.activeElement as HTMLElement | null;
  const field = document.createElement("textarea");
  field.value = text;
  field.setAttribute("readonly", "");
  field.style.cssText = "position:fixed;inset-block-start:0;opacity:0";
  document.body.append(field);
  field.select();
  try {
    return document.execCommand("copy");
  } finally {
    field.remove();
    previousFocus?.focus({ preventScroll: true });
  }
}

function reportCopy(button: HTMLButtonElement, ok: boolean) {
  const tip = button.parentElement?.querySelector<HTMLElement>(".copy-tip");
  clearTimeout(timers.get(button));
  button.removeAttribute("data-copied");
  button.removeAttribute("data-failed");
  let message = ok ? "Copied" : "Copy failed";
  if (message === lastMessage) message += "\u00A0";
  lastMessage = message;
  if (tip) tip.textContent = "";
  void button.offsetWidth;
  button.setAttribute(ok ? "data-copied" : "data-failed", "");
  requestAnimationFrame(() => {
    if (tip) tip.textContent = message;
  });
  timers.set(button, window.setTimeout(() => {
    button.removeAttribute("data-copied");
    button.removeAttribute("data-failed");
    if (tip) tip.textContent = "";
  }, 2000));
}

async function copyFrom(button: HTMLButtonElement, target: HTMLElement) {
  const text = target.matches("input, textarea")
    ? (target as HTMLInputElement | HTMLTextAreaElement).value
    : target.innerText.trim();
  if (!text) return;
  try {
    if (!navigator.clipboard) throw new Error("Clipboard unavailable");
    await navigator.clipboard.writeText(text);
    reportCopy(button, true);
  } catch {
    if (legacyCopy(text)) {
      reportCopy(button, true);
    } else {
      reportCopy(button, false);
    }
  }
}

if ("CommandEvent" in window) {
  document.addEventListener("command", (event) => {
    const commandEvent = event as Event & { command?: string; source?: HTMLButtonElement | null; target?: EventTarget | null };
    if (!commandEvent.command?.startsWith("--copy")) return;
    const button = commandEvent.source;
    const target = commandEvent.target;
    if (button instanceof HTMLButtonElement && target instanceof HTMLElement) {
      void copyFrom(button, target);
    }
  }, true);
} else {
  document.addEventListener("click", (event) => {
    if (event.defaultPrevented) return;
    const button = (event.target as Element | null)?.closest<HTMLButtonElement>('button[command^="--copy"]');
    if (!button) return;
    const target = document.getElementById(button.getAttribute("commandfor") ?? "");
    if (target) void copyFrom(button, target);
  });
}

// Old bookmarks such as https://kepler.studiocentos.com/#/projects keep working: the app lives under /app/.
if (location.hash.startsWith("#/")) location.replace("/app/" + location.hash);
