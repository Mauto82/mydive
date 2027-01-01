import "./dev-mock";
import {
  api,
  onAgentEvent,
  onConfirmDone,
  onConfirmRequest,
  onFinished,
  onHeard,
  type Heard,
  onHudSide,
  onKillSwitch,
  onSettingsSaved,
  type ConfirmRequest,
  type HudSide,
  type Settings,
} from "./api";
import { listen } from "@tauri-apps/api/event";
import { applyI18n, asNotice, type Key, loadLanguage, said, statusLabel, t } from "./i18n";

// The HUD is myDive's face: an orb always on screen, bottom right. At rest it shows how to give
// it a task: a keyboard (a click opens a bubble to type it, Enter runs it), a white mic (a click on
// the orb listens until the next click; holding right Option or the orb listens until release; the
// bubble's "Type instead" drops the words and opens the typing bubble) or a red mic (always
// listening for "myDive, …"; a click types).
// The words heard show live in a red bubble (voice.rs); a command heard in always mode counts
// down there first, and a click on the orb or the bubble, or Esc, cancels it. While the model thinks a thought cloud
// says what about; a question comes out as a bubble with Allow and Deny, or with the ways to go on
// the model offers; the end, and any text answer, comes out as a bubble that stays until clicked,
// and can be copied and enlarged. The window is sized to what shows
// (fit): it is transparent but takes clicks over its whole area. While actions run there is only
// the orb (hud.rs shrinks the window, so it covers nothing the model clicks). A click on the orb
// during a run stops it. Colours and icons live in orb.css and hud.html.
type OrbState = "idle" | "listen" | "think" | "act" | "ask" | "pause" | "block" | "done";

const TITLE: Record<OrbState, Key> = {
  idle: "orb.ready",
  listen: "orb.listen",
  think: "orb.think",
  act: "orb.act",
  ask: "orb.ask",
  pause: "orb.pause",
  block: "orb.block",
  done: "orb.done",
};
const PAUSED = new Set(["takeover", "stopped", "denied", "not_chosen"]);

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const orb = $<HTMLButtonElement>("orb");
const bubble = $<HTMLDivElement>("bubble");
const cloud = $<HTMLDivElement>("cloud");
const say = $<HTMLDivElement>("say");
const ask = $<HTMLFormElement>("ask");
const task = $<HTMLTextAreaElement>("task");
const guide = $<HTMLDivElement>("guide");
const choice = $<HTMLDivElement>("choice");
const choiceWords = $<HTMLTextAreaElement>("choice-words");
const guideToggle = $<HTMLButtonElement>("guide-toggle");
/** Guide mode: myDive shows each step and the user does it. Remembered for the next task. */
let guideMode = localStorage.getItem("mydive.guide") === "1";
let running = false;
/** Listening opened by a click on the orb: the next click ends it and runs the words. */
let clickTalk = false;
let voice: Settings["voice"] = "off";
const IDLE_HINT: Record<Settings["voice"], Key> = {
  off: "idle.off",
  hold: "idle.hold",
  always: "idle.always",
};
/** The hints name the wake word the user chose. */
let wakeName = "myDive";
const idleHint = () => t(IDLE_HINT[voice]).replace("myDive", wakeName);
let pending: number | null = null;
/** What the model said it was doing with its last batch. */
let intent = "";

function show(state: OrbState, detail: string) {
  const metered = orb.classList.contains("metered") && state === "listen";
  orb.className = `orb s-${state}${metered ? " metered" : ""}`;
  const hint = running ? t("orb.stopHint") : state === "idle" ? "" : t("orb.newHint");
  orb.title = `${t(TITLE[state])}: ${detail}${hint}`;
  orb.setAttribute("aria-label", t("orb.label", { state: t(TITLE[state]), detail }));
}

const talking = [cloud, bubble, say, ask, guide, choice];

/** Tells hud.rs where the orb and whatever cloud or bubble shows are: the window keeps its size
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

/** The thought cloud's outline: puffs around the box the text takes, redrawn when it changes size.
 * Each puff is an arc between two points of the box's edge, bulging out; the radii vary a little so
 * it looks drawn rather than stamped. */
const CLOUD_MARGIN = 14;
function drawCloud() {
  const w = cloud.offsetWidth;
  const h = cloud.offsetHeight;
  if (!w || !h) return;
  const m = CLOUD_MARGIN;
  const svg = cloud.querySelector("svg") as SVGSVGElement;
  svg.setAttribute("width", String(w + 2 * m));
  svg.setAttribute("height", String(h + 2 * m));
  svg.setAttribute("viewBox", `0 0 ${w + 2 * m} ${h + 2 * m}`);
  // The edge the puffs sit on: a little inside the box, so the bumps end near its border.
  const [x0, y0, x1, y1] = [m + 9, m + 9, m + w - 9, m + h - 9];
  const k = 12; // corners are cut, then rounded by the puff across them
  const along = (a: number, b: number, n: number) =>
    Array.from({ length: n + 1 }, (_, i) => a + ((b - a) * i) / n);
  const count = (len: number) => Math.max(1, Math.round(len / 46));
  const pts: [number, number][] = [
    ...along(x0 + k, x1 - k, count(x1 - x0)).map((x) => [x, y0] as [number, number]),
    ...along(y0 + k, y1 - k, count(y1 - y0)).map((y) => [x1, y] as [number, number]),
    ...along(x1 - k, x0 + k, count(x1 - x0)).map((x) => [x, y1] as [number, number]),
    ...along(y1 - k, y0 + k, count(y1 - y0)).map((y) => [x0, y] as [number, number]),
  ];
  // Smaller radius, rounder puff: big and small ones in turn.
  const roundness = [0.55, 0.7, 0.6, 0.76, 0.58];
  let d = `M ${pts[0][0]} ${pts[0][1]}`;
  pts.forEach((p, i) => {
    const q = pts[(i + 1) % pts.length];
    const chord = Math.hypot(q[0] - p[0], q[1] - p[1]);
    const r = chord * roundness[i % roundness.length];
    d += ` A ${r.toFixed(1)} ${r.toFixed(1)} 0 0 1 ${q[0].toFixed(1)} ${q[1].toFixed(1)}`;
  });
  $("cloud-path").setAttribute("d", `${d} Z`);
}
new ResizeObserver(drawCloud).observe(cloud);

/** The bubbles come out on the side of the screen with room (hud.rs tells which). */
function side(s: HudSide) {
  const b = document.body.classList;
  const was = b.contains("open-right") === !s.left && b.contains("open-down") === !s.up;
  b.toggle("open-right", !s.left);
  b.toggle("open-down", !s.up);
  if (!was) fit();
}
// No side until the orb is placed. Asked again rather than waited for: on Windows an event sent
// while the app starts does not get here, though the page is listening.
async function firstSide() {
  for (;;) {
    const s = await api.hudSide();
    if (s) return side(s);
    await new Promise((r) => setTimeout(r, 50));
  }
}
onHudSide(side).then(firstSide);
// A cloud or bubble that appears, goes or changes size (longer text, the font loading).
const resized = new ResizeObserver(() => fit());
talking.forEach((el) => resized.observe(el));

/** Only one of cloud, question, final word and task box at a time. */
function only(el: HTMLElement | null) {
  for (const x of talking) x.hidden = x !== el;
}

function idle() {
  clickTalk = false;
  only(null);
  show("idle", idleHint());
}

function setVoice(v: Settings["voice"], word: Settings["wake_word"] = "my_dive") {
  voice = v;
  wakeName = word === "computer" ? "Computer" : "myDive";
  document.body.dataset.voice = v;
  if (orb.classList.contains("s-idle")) show("idle", idleHint());
}
const setTextSize = (s: Settings) => {
  document.body.dataset.text = s.text_size;
};
api.getSettings().then((s) => {
  setTextSize(s);
  setVoice(s.voice, s.wake_word);
});
onSettingsSaved(async (s) => {
  setTextSize(s);
  await loadLanguage();
  setVoice(s.voice, s.wake_word);
  if (orb.classList.contains("s-idle")) show("idle", idleHint());
});

function think(text: string, sub = "") {
  $("cloud-text").textContent = text;
  $("cloud-sub").textContent = sub;
  only(cloud);
  show("think", sub ? `${text} (${sub})` : text);
  window.clearInterval(waiting);
  if (running) countWait();
}

/** The model is answering: past a few seconds the cloud counts them, so a slow answer does not look
 * like a hang. */
const WAIT_SHOWN_S = 5;
let waiting: number | undefined;
function countWait() {
  const start = Date.now();
  waiting = window.setInterval(() => {
    if (cloud.hidden || !running) return window.clearInterval(waiting);
    const s = Math.floor((Date.now() - start) / 1000);
    if (s < WAIT_SHOWN_S) return;
    // Alone: the line has no room for both.
    $("cloud-sub").textContent = t("run.waiting", { s });
  }, 1000);
}

/** From how many characters a message that is no result can be copied and enlarged. */
const TOOLS_FROM = 60;
/** The final word, or an error; it stays until clicked. `sub` says more, in small type. */
function speak(state: OrbState, text: string, settingsLink = false, sub = "") {
  stopCountdown();
  $("say-text").textContent = text;
  $("say-sub").textContent = sub;
  $("say-settings").hidden = !settingsLink;
  $("say-actions").hidden = true;
  say.className = `bubble say s-${state}`;
  enlarge(false);
  // Nothing to copy or to read at ease in a "Stopped".
  $("say-tools").hidden = state !== "done" && text.length < TOOLS_FROM;
  only(say);
  show(state, text);
}

/** An answer to read at ease: wider, in larger type, and there until it is closed. */
const large = () => say.classList.contains("big");
function enlarge(on: boolean) {
  say.classList.toggle("big", on);
  say.title = on ? "" : t("say.close");
  tool("say-size", on ? "say.smaller" : "say.larger", on);
  $("say-close").hidden = !on;
  tool("say-copy", "say.copy", false);
}
/** A button under an answer: its word, and which of its two icons shows. */
function tool(id: string, word: Key, on: boolean) {
  $(id).classList.toggle("on", on);
  $(id).querySelector("span")!.textContent = t(word);
}
/** How long "Copied" shows before the button says "Copy" again. */
const COPIED_MS = 2000;
let copiedTimer: number | undefined;
$("say-size").onclick = (ev) => {
  ev.stopPropagation();
  enlarge(!large());
};
$("say-close").onclick = (ev) => {
  ev.stopPropagation();
  idle();
};
$("say-copy").onclick = async (ev) => {
  ev.stopPropagation();
  const copied = await copy($("say-text"));
  tool("say-copy", copied ? "say.copied" : "say.notCopied", copied);
  window.clearTimeout(copiedTimer);
  copiedTimer = window.setTimeout(() => tool("say-copy", "say.copy", false), COPIED_MS);
};
/** The page has no clipboard of its own everywhere: then what is selected is copied. */
async function copy(el: HTMLElement): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(el.textContent ?? "");
    return true;
  } catch {
    const s = window.getSelection();
    s?.selectAllChildren(el);
    const done = document.execCommand("copy");
    s?.removeAllRanges();
    return done;
  }
}

// --- typing a task -------------------------------------------------------------
function setGuide(on: boolean) {
  guideMode = on;
  localStorage.setItem("mydive.guide", on ? "1" : "0");
  // Spoken commands follow the toggle too (talk.rs on_heard).
  void api.setGuideMode(on).catch(() => {});
  guideToggle.setAttribute("aria-pressed", String(on));
}
setGuide(guideMode);
guideToggle.onclick = () => {
  setGuide(!guideMode);
  show("idle", t(guideMode ? "ask.stateGuide" : "ask.state"));
  task.focus();
};

function openInput() {
  only(ask);
  fit(true);
  show("idle", t(guideMode ? "ask.stateGuide" : "ask.state"));
  requestAnimationFrame(() => task.focus());
}

/** Notices of a task that did not start whose cure is in the settings. */
const IN_SETTINGS = new Set<string | null>(["no_model", "key_missing", "keychain_read"]);
async function submit() {
  const text = task.value.trim();
  if (!text) return;
  only(null);
  try {
    await api.startTask(text, guideMode);
    task.value = "";
  } catch (e) {
    speak("block", said(e), IN_SETTINGS.has(asNotice(e).code));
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
  if (commanding) api.voiceCancel();
  else if (clickTalk) endTalking();
  // Enlarged, or with words selected, a click is part of reading.
  else if (!running && !large() && window.getSelection()?.isCollapsed !== false) idle();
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
  $("say-sub").textContent = t("voice.opening");
  api.voiceHold(true);
}
function endTalking() {
  clickTalk = false;
  $("say-sub").textContent = t("voice.moment");
  api.voiceHold(false);
}

// --- voice ------------------------------------------------------------------------
/** The words heard so far, in a red bubble while the orb listens. */
function hearing(text: string) {
  stopCountdown();
  $("say-text").textContent = text || t("voice.listening");
  $("say-sub").textContent = clickTalk ? t("voice.again") : "";
  $("say-settings").hidden = true;
  say.className = "bubble say s-listen";
  $("say-tools").hidden = true;
  $("say-actions").hidden = voice !== "hold";
  only(say);
  show("listen", text || t("voice.listeningState"));
}

/** A spoken command waiting to run: it shows, with the seconds left to cancel it. */
let counting: number | undefined;
/** From its first countdown until it runs or is cancelled: more words stop the count, and a click or
 * Esc still cancels it. */
let commanding = false;
function countdown(text: string, ms: number) {
  hearing(text);
  const end = Date.now() + ms;
  const tick = () => {
    const s = Math.max(1, Math.ceil((end - Date.now()) / 1000));
    $("say-sub").textContent = t("voice.countdown", { s });
    show("listen", t("voice.countdownState", { text, s }));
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
  // Usually taken before it gets here (talk.rs escape), unless another app holds the key.
  if (aloud) api.voiceHush();
  else if (commanding) api.voiceCancel();
  else if (!say.hidden && large()) idle();
  else if (orb.classList.contains("s-listen") && voice === "hold") dropTalking();
});

/** The cloud shows a voice status (the speech model downloading) until listening starts. */
let voiceStatus = false;
/** The bubble says the microphone sends only silence (notices.rs MIC_MUTED), until sound comes back:
 * any level above 0 takes it back, whichever listening it comes from (a cancelled one, after a
 * test or a settings change, never says Muted off). */
let mutedShown = false;
/** A conversation (voice/wake.rs FOLLOW_UP): after a spoken command ran, the next one needs no wake
 * word for a while. Said under the answer, or in a listening bubble when nothing shows. */
let following = false;
let subBeforeFollow = "";
const followHint = () => t("voice.follow", { word: wakeName });
function follow(on: boolean) {
  following = on;
  const sub = $("say-sub");
  if (on) {
    if (say.hidden) {
      hearing("");
      subBeforeFollow = "";
      sub.textContent = followHint();
    } else {
      subBeforeFollow = sub.textContent ?? "";
      sub.textContent = subBeforeFollow ? `${subBeforeFollow} · ${followHint()}` : followHint();
    }
    return;
  }
  if (!sub.textContent?.includes(followHint())) return;
  sub.textContent = subBeforeFollow;
  // Over: an answer kept on screen for the conversation goes, like a done one after a while.
  if (large()) return;
  if (say.classList.contains("s-done") || say.classList.contains("s-listen")) idle();
}

/** An answer or a question is being read aloud: any click stops it, and does what it does. */
let aloud = false;
document.addEventListener("pointerdown", () => aloud && api.voiceHush(), true);

/** While a choice waits, what is said answers it: the words show under its ways. */
function heardForChoice(h: Heard) {
  const line = $("choice-heard");
  const tell = (text: string, live = false) => {
    line.textContent = text;
    line.classList.toggle("live", live);
  };
  switch (h.kind) {
    case "words":
      stopCountdown();
      return tell(h.text || t("voice.listening"), true);
    case "countdown": {
      const end = Date.now() + h.ms;
      const tick = () => tell(`${h.text} · ${t("voice.countdown", { s: Math.max(1, Math.ceil((end - Date.now()) / 1000)) })}`, true);
      stopCountdown();
      tick();
      counting = window.setInterval(tick, 250);
      return;
    }
    case "listening":
      if (h.purpose === "hold") return tell(t("voice.listening"), true);
      return tell(t("aloud.answerWake", { word: wakeName }));
    case "follow":
      return tell(h.on ? t("aloud.answer") : t("aloud.answerWake", { word: wakeName }));
    case "off":
      stopCountdown();
      return tell(voice === "hold" ? t("aloud.answerHold") : "");
    case "error":
      stopCountdown();
      return tell(said(h.notice));
  }
}

function unmute() {
  if (mutedShown && orb.classList.contains("s-block")) idle();
  mutedShown = false;
}
onHeard((h) => {
  if (h.kind === "countdown") commanding = true;
  else if (["run", "off", "error"].includes(h.kind)) commanding = false;
  if (h.kind === "aloud") {
    aloud = h.on;
    if (!aloud && fades) fadeDone();
    return;
  }
  if (running) {
    if (choosing !== null) heardForChoice(h);
    return;
  }
  if (h.kind !== "status" && voiceStatus) {
    voiceStatus = false;
    // The cloud goes, but a click-to-talk under way stays one: the next click still runs it.
    if (orb.classList.contains("s-think")) {
      only(null);
      show("idle", idleHint());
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
      // The conversation's command is taken: the run after it opens the next one.
      following = false;
      return countdown(h.text, h.ms);
    case "follow":
      return follow(h.on);
    case "level":
      // The real input level: the orb's bars and the bubble's meter follow it.
      document.body.style.setProperty("--lvl", String(h.level));
      orb.classList.add("metered");
      if (h.level > 0) unmute();
      return;
    case "status":
      voiceStatus = true;
      return think(said(h.notice), t("voice.status"));
    case "run":
      clickTalk = false;
      stopCountdown();
      return think(h.text, t("voice.run"));
    case "off":
      following = false;
      clickTalk = false;
      stopCountdown();
      if (orb.classList.contains("s-listen")) idle();
      return;
    case "muted":
      if (!h.on) return unmute();
      // Not over a result, a question or a task being typed: those stay until the user is done.
      if (talking.some((el) => !el.hidden)) return;
      mutedShown = true;
      return speak("block", said(h.notice), true);
    case "error":
      clickTalk = false;
      mutedShown = h.notice.code === "mic_muted";
      // The microphone is chosen and tested in the settings.
      return speak("block", said(h.notice), h.notice.code?.startsWith("mic_"));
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

// The small disc on the orb's rim moves it; hud.rs remembers where it was put.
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
      commanding = false;
      running = true;
      intent = "";
      return think(t("run.look"));
    case "step":
      if (!e.actions.length) return think(e.message || t("run.doneThink"), t("run.checking"));
      intent = e.message;
      only(null);
      return show("act", e.message || e.actions.join(", "));
    case "verify":
      return think(t("run.verify"), t("run.verifyOf", { round: e.round, of: e.of }));
    case "acted":
      if (e.blocked) {
        only(null);
        return show("block", t("run.blocked"));
      }
      return e.ok ? think(t("run.changed"), intent) : think(t("run.failed"), t("run.retry"));
    case "stock":
      return think(e.summary, t(e.state === "stuck" ? "run.stuck" : "run.stock"));
    case "waiting":
      only(null);
      return show("pause", said(e.why));
    case "guide": {
      guideStep = e.step;
      guide.classList.remove("moved");
      guide.style.top = guide.style.bottom = "";
      $("guide-text").textContent = e.text || e.action;
      $("guide-typed").textContent = e.typed ?? "";
      $("guide-typed-row").hidden = !e.typed;
      only(guide);
      placeGuide();
      return show("act", `${t("guide.state")}: ${e.text || e.action}`);
    }
  }
});
onKillSwitch(() => {
  // With no run going on (it cancelled voice) the orb goes back to rest.
  if (running) show("pause", t("run.stopping"));
  else idle();
});

// Guide mode: where the spot falls in this window (guide.rs), per step; the two messages can come
// in either order. A bubble over the spot moves above it (below, when the HUD opens downward).
let guideStep = -1;
let guideAt: { step: number; at: [number, number] | null } = { step: -2, at: null };
const GUIDE_CLEAR = 40;
function placeGuide() {
  if (guide.hidden || guideAt.step !== guideStep || !guideAt.at) return;
  const [x, y] = guideAt.at;
  const r = [guide.offsetLeft, guide.offsetTop, guide.offsetWidth, guide.offsetHeight];
  const over =
    x > r[0] - GUIDE_CLEAR && x < r[0] + r[2] + GUIDE_CLEAR && y > r[1] - GUIDE_CLEAR && y < r[1] + r[3] + GUIDE_CLEAR;
  if (!over) return;
  const h = window.innerHeight;
  if (document.body.classList.contains("open-down")) {
    if (y + GUIDE_CLEAR + r[3] > h) return;
    guide.style.top = `${y + GUIDE_CLEAR}px`;
  } else {
    if (y - GUIDE_CLEAR - r[3] < 0) return;
    guide.style.bottom = `${h - y + GUIDE_CLEAR}px`;
  }
  guide.classList.add("moved");
  fit();
}
listen<{ step: number; at: [number, number] | null }>("guide-at", (e) => {
  guideAt = e.payload;
  placeGuide();
});

// A pause (the user took the mouse) asks in the same bubble, in its own words: go on or stop.
onConfirmRequest((r) => {
  shownAt = Date.now();
  if (r.kind === "choice") return offer(r);
  pending = r.id;
  const resume = r.kind === "resume";
  const goOn = r.kind === "go_on";
  const question = r.kind === "question" || goOn;
  $("confirm-lead").textContent = question ? said(r.what) : t(resume ? "resume.text" : "confirm.text");
  $("confirm-what").textContent = resume || question ? "" : r.what.text;
  $("confirm-what").hidden = resume || question;
  $("allow").textContent = t(resume ? "resume.go" : goOn ? "limit.go" : "confirm.allow");
  $("deny").textContent = t(resume ? "resume.stop" : goOn ? "limit.stop" : "confirm.deny");
  only(bubble);
  if (resume) show("pause", t("resume.state"));
  else show("ask", question ? said(r.what) : t("confirm.state", { what: r.what.text }));
});
onConfirmDone((r) => {
  pending = choosing = null;
  stopCountdown();
  only(null);
  show(r.allow ? "act" : "pause", t(r.allow ? "confirm.yes" : r.chose ? "choice.none" : "confirm.no"));
});

// --- a choice --------------------------------------------------------------------
/** The choice on screen. Not `pending`: a click on the orb stops the run and answers nothing. */
let choosing: number | null = null;
function offer(r: ConfirmRequest) {
  choosing = r.id;
  $("choice-text").textContent = said(r.what);
  // The model's words: text, never markup.
  $("choice-ways").replaceChildren(
    ...r.options.map((way, i) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "way";
      b.textContent = way;
      b.onclick = () => choose(i, null);
      return b;
    }),
  );
  choiceWords.value = "";
  // Nothing to pick from: the field is there at once, without taking the keys from who is typing.
  const open = !r.options.length;
  otherWords(open, false);
  $("choice-else").hidden = open;
  choiceWords.placeholder = t(open ? "choice.answer" : "choice.placeholder");
  $("choice-heard").textContent = voice === "hold" ? t("aloud.answerHold") : "";
  $("choice-heard").classList.remove("live");
  only(choice);
  show("ask", said(r.what));
}
function choose(option: number | null, words: string | null) {
  if (choosing === null || Date.now() - shownAt < 500) return;
  api.choiceResponse(choosing, option, words);
}
/** The field for another way, in the place of the buttons. */
function otherWords(on: boolean, focus = true) {
  choiceWords.hidden = !on;
  $("choice-ways").hidden = on;
  $("choice-else").textContent = t(on ? "choice.back" : "choice.else");
  if (!on || !focus) return;
  fit(true);
  requestAnimationFrame(() => choiceWords.focus());
}
choiceWords.addEventListener("pointerdown", () => fit(true));
$("choice-else").onclick = () => otherWords(choiceWords.hidden);
$("choice-none").onclick = () => choose(null, null);
choiceWords.addEventListener("keydown", (ev) => {
  if (ev.key === "Enter" && !ev.shiftKey) {
    ev.preventDefault();
    const words = choiceWords.value.trim();
    if (words) choose(null, words);
  } else if (ev.key === "Escape") {
    ev.preventDefault();
    if (!$("choice-else").hidden) otherWords(false);
  }
});

/** How long a finished task's answer stays in always mode before the orb listens again. */
const DONE_SHOWN_MS = 8000;
/** The answer on screen goes by itself after a while, counted again once it has been read aloud. */
let fades = false;
let fading: number | undefined;
function fadeDone() {
  fades = true;
  const shown = $("say-text").textContent;
  window.clearTimeout(fading);
  fading = window.setTimeout(() => {
    if (aloud || $("say-text").textContent !== shown) return;
    fades = false;
    if (!running && !following && !large() && say.classList.contains("s-done")) idle();
  }, DONE_SHOWN_MS);
}

// When the question was shown: a click right after is a click meant for what was there before
// (a double click, or a bubble that appeared under the cursor), not an answer.
let shownAt = 0;

function answer(allow: boolean) {
  if (pending === null || Date.now() - shownAt < 500) return;
  api.confirmResponse(pending, allow);
}
$("allow").onclick = () => answer(true);
$("guide-done").onclick = () => {
  api.guideNext();
  think(t("guide.checking"));
};
$("guide-stop").onclick = () => {
  api.stopTask();
  only(null);
  show("pause", t("run.stopping"));
};
$("deny").onclick = () => answer(false);

onFinished((r) => {
  running = false;
  fades = false;
  pending = choosing = null;
  const state: OrbState = r.status === "done" ? "done" : PAUSED.has(r.status) ? "pause" : "block";
  // Done: the model's own words. Stopped: how, in plain words, and why underneath. Otherwise the
  // message, which says what went wrong.
  if (state === "done") {
    speak(state, r.message.text || statusLabel(r.status));
    // Always listening: the answer goes after a while and the orb shows it listens again, so the
    // next command needs no click on the check (it heard anyway, but it looked finished).
    if (voice === "always") fadeDone();
  }
  // What was asked, to answer it with the next task.
  else if (r.status === "not_chosen") speak(state, said(r.message), false, statusLabel(r.status));
  else if (state === "pause") speak(state, statusLabel(r.status), false, r.status === "denied" ? said(r.message) : "");
  else if (r.message.text) speak(state, said(r.message), false, statusLabel(r.status));
  else speak(state, statusLabel(r.status));
});

orb.onclick = () => {
  if (swallowClick) {
    swallowClick = false;
    return;
  }
  if (commanding) {
    api.voiceCancel();
  } else if (running) {
    answer(false);
    api.stopTask();
    show("pause", t("run.stopping"));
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

applyI18n();
loadLanguage().then(() => {
  if (orb.classList.contains("s-idle")) idle();
});
idle();
