import { api, describeEvent, onAgentEvent, onConfirmRequest, onFinished } from "./api";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const line = $<HTMLParagraphElement>("hud-line");
const title = $<HTMLSpanElement>("hud-title");
const confirmBox = $<HTMLDivElement>("confirm");
let pending: number | null = null;

onAgentEvent((e) => {
  if (e.kind === "started") {
    title.textContent = "mydive is working";
    line.textContent = "Looking at the screen…";
    return;
  }
  if (e.kind === "step") title.textContent = `mydive · step ${e.step}`;
  line.textContent = describeEvent(e);
});

onFinished(() => {
  line.textContent = "Starting…";
  confirmBox.hidden = true;
  pending = null;
});

onConfirmRequest((r) => {
  pending = r.id;
  $("confirm-what").textContent = r.what;
  confirmBox.hidden = false;
});

function answer(allow: boolean) {
  if (pending === null) return;
  api.confirmResponse(pending, allow);
  pending = null;
  confirmBox.hidden = true;
}

$("allow").onclick = () => answer(true);
$("deny").onclick = () => answer(false);
$("stop").onclick = () => {
  answer(false);
  api.stopTask();
  line.textContent = "Stopping after the current action…";
};
