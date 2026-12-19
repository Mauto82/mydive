import {
  api,
  onAgentEvent,
  onConfirmDone,
  onConfirmRequest,
  onFinished,
  onHeard,
  onSettingsSaved,
  type Settings,
  STATUS_LABEL,
} from "./api";

// The HUD is myDive's face: an orb always on screen, bottom right. At rest it shows how to give
// it a task: a keyboard (a click opens a bubble to type it, Enter runs it), a white mic (hold right
// Option or the orb and speak; release runs it) or a red mic (always listening for "myDive, …").
// The words heard show live in a red bubble (voice.rs); a command heard in always mode counts
// down there first, and a click on the orb or the bubble, or Esc, cancels it. While the model thinks a thought cloud
// says what about; a question comes out as a bubble with Allow and Deny; the end, and any text
// answer, comes out as a bubble that stays until clicked. The window is sized to what shows
// (fit): it is transparent but takes clicks over its whole area. While actions run there is only
// the orb (lib.rs shrinks the window, so it covers nothing the model clicks). A click on the orb
// during a run stops it. Colours and icons live in orb.css and hud.html.
type OrbState = "idle" | "listen" | "think" | "act" | "ask" | "pause" | "block" | "done";

const TITLE: Record<OrbState, string> = {
  idle: "Ready",
  listen: "Listening",
  think: "Thinking",
  act: "Working",
  ask: "Needs you",
  pause: "Paused",
  block: "Blocked",
  done: "Done",
};
const PAUSED = new Set(["takeover", "stopped", "denied"]);

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const orb = $<HTMLButtonElement>("orb");
const bubble = $<HTMLDivElement>("bubble");
const cloud = $<HTMLDivElement>("cloud");
const say = $<HTMLDivElement>("say");
const ask = $<HTMLFormElement>("ask");
const task = $<HTMLTextAreaElement>("task");
let running = false;
let voice: Settings["voice"] = "off";
const IDLE_HINT: Record<Settings["voice"], string> = {
  off: "click to type a task",
  hold: "hold right ⌥ or the orb and say what to do; a click types it",
  always: "say “myDive, …” and what to do; a click types it",
};
let pending: number | null = null;
/** What the model said it was doing with its last batch. */
let intent = "";

function show(state: OrbState, detail: string) {
  orb.className = `orb s-${state}`;
  const hint = running ? " · click to stop (⌘⇧⎋)" : state === "idle" ? "" : " · click for a new task";
  orb.title = `${TITLE[state]}: ${detail}${hint}`;
  orb.setAttribute("aria-label", `myDive: ${TITLE[state]}. ${detail}`);
}

const ORB = 88;
/** Room for the shadows of a cloud or bubble. */
const PAD = 16;
const talking = [cloud, bubble, say, ask];

/** Sizes the window to the orb and whatever cloud or bubble shows. Everything is placed from the
 * bottom-right corner, so the room needed does not depend on the window's size now; offsets
 * rather than bounding boxes, so an opening animation's scale does not shrink it. */
function fit(focus = false) {
  let left = innerWidth - ORB;
  let top = innerHeight - ORB;
  for (const el of talking) {
    if (el.hidden) continue;
    left = Math.min(left, el.offsetLeft - PAD);
    top = Math.min(top, el.offsetTop - PAD);
    for (const c of el.children) {
      if (!(c instanceof HTMLElement) || c.offsetParent !== el) continue;
      left = Math.min(left, el.offsetLeft + c.offsetLeft);
      top = Math.min(top, el.offsetTop + c.offsetTop);
    }
  }
  api.hudSize(innerWidth - left, innerHeight - top, focus);
}
// A cloud or bubble that appears, goes or changes size (longer text, the font loading).
const resized = new ResizeObserver(() => fit());
talking.forEach((el) => resized.observe(el));

/** Only one of cloud, question, final word and task box at a time. */
function only(el: HTMLElement | null) {
  for (const x of [cloud, bubble, say, ask]) x.hidden = x !== el;
}

function idle() {
  only(null);
  show("idle", IDLE_HINT[voice]);
}

function setVoice(v: Settings["voice"]) {
  voice = v;
  document.body.dataset.voice = v;
  if (orb.classList.contains("s-idle")) show("idle", IDLE_HINT[voice]);
}
api.getSettings().then((s) => setVoice(s.voice));
onSettingsSaved((s) => setVoice(s.voice));

function think(text: string, sub = "") {
  $("cloud-text").textContent = text;
  $("cloud-sub").textContent = sub;
  only(cloud);
  show("think", sub ? `${text} (${sub})` : text);
}

/** The final word, or an error; it stays until clicked. */
function speak(state: OrbState, text: string, settingsLink = false) {
  stopCountdown();
  $("say-text").textContent = text;
  $("say-sub").textContent = "";
  $("say-settings").hidden = !settingsLink;
  say.className = `bubble say s-${state}`;
  only(say);
  show(state, text);
}

// --- typing a task -------------------------------------------------------------
function openInput() {
  only(ask);
  fit(true);
  show("idle", "type what to do, Enter runs it");
  requestAnimationFrame(() => task.focus());
}

async function submit() {
  const text = task.value.trim();
  if (!text) return;
  only(null);
  try {
    await api.startTask(text);
    task.value = "";
  } catch (e) {
    const msg = String(e);
    // A missing key or model is fixed in the settings.
    speak("block", msg, /key|model|provider|settings/i.test(msg));
  }
}

task.addEventListener("keydown", (ev) => {
  if (ev.key === "Enter" && !ev.shiftKey) {
    ev.preventDefault();
    submit();
  } else if (ev.key === "Escape") {
    ev.preventDefault();
    idle();
  }
});
ask.addEventListener("submit", (ev) => {
  ev.preventDefault();
  submit();
});
$("open-settings").onclick = () => {
  idle();
  api.showSettings();
};
$("say-settings").onclick = (ev) => {
  ev.stopPropagation();
  idle();
  api.showSettings();
};
say.onclick = () => {
  if (counting !== undefined) api.voiceCancel();
  else if (!running) idle();
};

// --- voice ------------------------------------------------------------------------
/** The words heard so far, in a red bubble while the orb listens. */
function hearing(text: string) {
  stopCountdown();
  $("say-text").textContent = text || "Listening…";
  $("say-sub").textContent = "";
  $("say-settings").hidden = true;
  say.className = "bubble say s-listen";
  only(say);
  show("listen", text || "listening");
}

/** A spoken command waiting to run: it shows, with the seconds left to cancel it. */
let counting: number | undefined;
function countdown(text: string, ms: number) {
  hearing(text);
  const end = Date.now() + ms;
  const tick = () => {
    const s = Math.max(1, Math.ceil((end - Date.now()) / 1000));
    $("say-sub").textContent = `runs in ${s} s · click or Esc to cancel`;
    show("listen", `${text} (runs in ${s} s, click or Esc to cancel)`);
  };
  tick();
  counting = window.setInterval(tick, 250);
}
function stopCountdown() {
  window.clearInterval(counting);
  counting = undefined;
}
document.addEventListener("keydown", (ev) => {
  if (ev.key === "Escape" && counting !== undefined) api.voiceCancel();
});

/** The cloud shows a voice status (the speech model downloading) until listening starts. */
let voiceStatus = false;
onHeard((h) => {
  if (running) return;
  if (h.kind !== "status" && voiceStatus) {
    voiceStatus = false;
    if (orb.classList.contains("s-think")) idle();
  }
  switch (h.kind) {
    case "listening":
      // Always mode keeps its red mic until someone says "myDive".
      if (h.purpose === "hold") hearing("");
      return;
    case "words":
      return hearing(h.text);
    case "countdown":
      return countdown(h.text, h.ms);
    case "status":
      voiceStatus = true;
      return think(h.text, "voice");
    case "run":
      stopCountdown();
      return think(h.text, "on it");
    case "off":
      stopCountdown();
      if (orb.classList.contains("s-listen")) idle();
      return;
    case "error":
      return speak("block", h.text, /microphone|Microphone/.test(h.text));
  }
});

// Hold the orb to talk: a press longer than HOLD_MS listens until release; a shorter one is a
// click. The pointer is captured so the release counts wherever it happens.
const HOLD_MS = 250;
let holdTimer: number | undefined;
let holding = false;
let swallowClick = false;
orb.addEventListener("pointerdown", (ev) => {
  if (voice !== "hold" || running || ev.button !== 0) return;
  orb.setPointerCapture(ev.pointerId);
  holdTimer = window.setTimeout(() => {
    holding = true;
    api.voiceHold(true);
  }, HOLD_MS);
});
const release = () => {
  window.clearTimeout(holdTimer);
  if (!holding) return;
  holding = false;
  swallowClick = true;
  api.voiceHold(false);
};
orb.addEventListener("pointerup", release);
orb.addEventListener("pointercancel", release);

// --- the run ---------------------------------------------------------------------
onAgentEvent((e) => {
  switch (e.kind) {
    case "started":
      stopCountdown();
      running = true;
      intent = "";
      return think("Let me look at the screen");
    case "step":
      if (!e.actions.length) return think(e.message || "I think it's done", "checking");
      intent = e.message;
      only(null);
      return show("act", e.message || e.actions.join(", "));
    case "verify":
      return think("Is it really done?", `checking ${e.round} of ${e.of}`);
    case "acted":
      if (e.blocked) {
        only(null);
        return show("block", "a safety rule stopped that action");
      }
      return e.ok ? think("What changed?", intent) : think("That didn't work", "trying another way");
    case "note":
      // With no run going on (it cancelled voice) the orb goes back to rest.
      if (!e.text.startsWith("kill switch")) return;
      if (running) show("pause", "stopping after the current action");
      else idle();
  }
});

onConfirmRequest((r) => {
  pending = r.id;
  $("confirm-what").textContent = r.what;
  only(bubble);
  show("ask", `allow ${r.what}?`);
});
onConfirmDone((r) => {
  pending = null;
  only(null);
  show(r.allow ? "act" : "pause", r.allow ? "going on" : "not allowed");
});

function answer(allow: boolean) {
  if (pending === null) return;
  api.confirmResponse(pending, allow);
}
$("allow").onclick = () => answer(true);
$("deny").onclick = () => answer(false);

onFinished((r) => {
  running = false;
  pending = null;
  const state: OrbState = r.status === "done" ? "done" : PAUSED.has(r.status) ? "pause" : "block";
  speak(state, r.message || STATUS_LABEL[r.status] || r.status);
});

orb.onclick = () => {
  if (swallowClick) {
    swallowClick = false;
    return;
  }
  if (counting !== undefined) {
    api.voiceCancel();
  } else if (running) {
    answer(false);
    api.stopTask();
    show("pause", "stopping after the current action");
  } else if (!ask.hidden) {
    idle();
  } else {
    openInput();
  }
};

idle();
