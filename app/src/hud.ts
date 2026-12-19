import {
  api,
  onAgentEvent,
  onConfirmDone,
  onConfirmRequest,
  onFinished,
  onHeard,
  onHudSide,
  onSettingsSaved,
  type HudSide,
  type Settings,
  STATUS_LABEL,
} from "./api";

// The HUD is myDive's face: an orb always on screen, bottom right. At rest it shows how to give
// it a task: a keyboard (a click opens a bubble to type it, Enter runs it), a white mic (a click on
// the orb listens until the next click; holding right Option or the orb listens until release; the
// bubble's "Type instead" drops the words and opens the typing bubble) or a red mic (always
// listening for "myDive, …"; a click types).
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
/** Listening opened by a click on the orb: the next click ends it and runs the words. */
let clickTalk = false;
let voice: Settings["voice"] = "off";
const IDLE_HINT: Record<Settings["voice"], string> = {
  off: "click to type a task",
  hold: "click and say what to do, click again to run it (or hold right ⌥)",
  always: "say “myDive, …” and what to do; a click types it",
};
let pending: number | null = null;
/** What the model said it was doing with its last batch. */
let intent = "";

function show(state: OrbState, detail: string) {
  const metered = orb.classList.contains("metered") && state === "listen";
  orb.className = `orb s-${state}${metered ? " metered" : ""}`;
  const hint = running ? " · click to stop (⌘⇧⎋)" : state === "idle" ? "" : " · click for a new task";
  orb.title = `${TITLE[state]}: ${detail}${hint}`;
  orb.setAttribute("aria-label", `myDive: ${TITLE[state]}. ${detail}`);
}

const talking = [cloud, bubble, say, ask];

/** Tells lib.rs where the orb and whatever cloud or bubble shows are: the window keeps its size
 * (a resize redraws a frame late, the orb seen jumping) and takes clicks only there. Offsets
 * rather than bounding boxes, so an opening animation's scale does not shrink them. */
function fit(focus = false) {
  const slot = orb.parentElement as HTMLElement;
  const rects: [number, number, number, number][] = [
    [slot.offsetLeft, slot.offsetTop, slot.offsetWidth, slot.offsetHeight],
  ];
  for (const el of talking) {
    if (el.hidden) continue;
    rects.push([el.offsetLeft, el.offsetTop, el.offsetWidth, el.offsetHeight]);
    for (const c of el.children) {
      if (!(c instanceof HTMLElement) || c.offsetParent !== el) continue;
      rects.push([el.offsetLeft + c.offsetLeft, el.offsetTop + c.offsetTop, c.offsetWidth, c.offsetHeight]);
    }
  }
  api.hudShows(rects, focus);
}

/** The bubbles come out on the side of the screen with room (lib.rs tells which). */
function side(s: HudSide) {
  const b = document.body.classList;
  const was = b.contains("open-right") === !s.left && b.contains("open-down") === !s.up;
  b.toggle("open-right", !s.left);
  b.toggle("open-down", !s.up);
  if (!was) fit();
}
onHudSide(side);
api.hudSide().then(side);
// A cloud or bubble that appears, goes or changes size (longer text, the font loading).
const resized = new ResizeObserver(() => fit());
talking.forEach((el) => resized.observe(el));

/** Only one of cloud, question, final word and task box at a time. */
function only(el: HTMLElement | null) {
  for (const x of [cloud, bubble, say, ask]) x.hidden = x !== el;
}

function idle() {
  clickTalk = false;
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
  $("say-actions").hidden = true;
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
  else if (clickTalk) endTalking();
  else if (!running) idle();
};
/** Listening by mistake: nothing runs and the orb goes back to rest. */
function dropTalking() {
  clickTalk = false;
  api.voiceDrop();
  idle();
}
$("say-cancel").onclick = (ev) => {
  ev.stopPropagation();
  dropTalking();
};
$("say-type").onclick = (ev) => {
  ev.stopPropagation();
  clickTalk = false;
  api.voiceDrop();
  openInput();
};

/** A click listens; the next one runs what was heard. */
function startTalking() {
  clickTalk = true;
  hearing("");
  $("say-sub").textContent = "opening the microphone…";
  api.voiceHold(true);
}
function endTalking() {
  clickTalk = false;
  $("say-sub").textContent = "one moment…";
  api.voiceHold(false);
}

// --- voice ------------------------------------------------------------------------
/** The words heard so far, in a red bubble while the orb listens. */
function hearing(text: string) {
  stopCountdown();
  $("say-text").textContent = text || "Listening…";
  $("say-sub").textContent = clickTalk ? "click the orb again to run it" : "";
  $("say-settings").hidden = true;
  say.className = "bubble say s-listen";
  $("say-actions").hidden = voice !== "hold";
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
  if (ev.key !== "Escape") return;
  if (counting !== undefined) api.voiceCancel();
  else if (orb.classList.contains("s-listen") && voice === "hold") dropTalking();
});

/** The cloud shows a voice status (the speech model downloading) until listening starts. */
let voiceStatus = false;
onHeard((h) => {
  if (running) return;
  if (h.kind !== "status" && voiceStatus) {
    voiceStatus = false;
    // The cloud goes, but a click-to-talk under way stays one: the next click still runs it.
    if (orb.classList.contains("s-think")) {
      only(null);
      show("idle", IDLE_HINT[voice]);
    }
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
    case "level":
      // The real input level: the orb's bars and the bubble's meter follow it.
      document.body.style.setProperty("--lvl", String(h.level));
      orb.classList.add("metered");
      return;
    case "status":
      voiceStatus = true;
      return think(h.text, "voice");
    case "run":
      clickTalk = false;
      stopCountdown();
      return think(h.text, "on it");
    case "off":
      clickTalk = false;
      stopCountdown();
      if (orb.classList.contains("s-listen")) idle();
      return;
    case "error":
      clickTalk = false;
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

// The grip over the orb moves it; lib.rs remembers where it was put.
$("grip").addEventListener("pointerdown", (ev) => {
  if (ev.button !== 0) return;
  ev.preventDefault();
  ev.stopPropagation();
  api.hudDrag();
});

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
  } else if (clickTalk) {
    endTalking();
  } else if (!ask.hidden) {
    idle();
  } else if (voice === "hold") {
    startTalking();
  } else {
    openInput();
  }
};

idle();
