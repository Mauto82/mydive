// History: the latest runs.
import { api, onFinished } from "../api";
import { statusLabel, t, when } from "../i18n";
import { $ } from "./page";

export async function loadHistory() {
  const list = $("history");
  list.innerHTML = "";
  for (const r of await api.recentRuns()) {
    const li = document.createElement("li");
    li.className = r.status === "done" ? "ok" : "bad";
    const task = document.createElement("span");
    task.textContent = r.task;
    const meta = document.createElement("span");
    meta.className = "muted";
    meta.textContent = `${statusLabel(r.status)} · ${t("set.steps_n", { n: r.steps })} · ${r.wall_s.toFixed(0)} s · ${when(r.started_at)}`;
    li.title = r.message;
    li.append(task, meta);
    list.append(li);
  }
  if (!list.children.length) {
    const empty = document.createElement("li");
    empty.className = "empty";
    empty.textContent = t("set.noRuns");
    list.append(empty);
  }
}

// Runs start from the HUD; the history here follows them.
onFinished(() => loadHistory());
