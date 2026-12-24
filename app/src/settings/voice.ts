// Voice: the microphones and their test. The other rows of the pane are plain fields of the form.
import { api, onMicTest, type Settings } from "../api";
import { said, t } from "../i18n";
import { field, loaded, settings } from "./form";
import { $ } from "./page";

let micsLoaded = false;
let micsFailed = false;
/** The system's inputs in the select; the saved one stays chosen, marked when unplugged. */
export async function loadMics() {
  const select = field("mic") as HTMLSelectElement;
  let mics: Awaited<ReturnType<typeof api.listMics>> = [];
  try {
    mics = await api.listMics();
  } catch (e) {
    // Shown where the test reports, so a stuck audio service is not silent.
    const said_ = $("mic-said");
    said_.className = "bad";
    said_.textContent = said(e);
    micsFailed = true;
    return;
  }
  // It answers again: the message goes, unless a test has put its own there since.
  if (micsFailed && !testing) {
    $("mic-said").className = "";
    $("mic-said").textContent = t("set.micTestWhy");
  }
  micsFailed = false;
  const chosen = chosenMic();
  const system = mics.find((m) => m.default);
  $("mic-system").textContent = system ? t("set.micSystemNamed", { name: system.name }) : t("set.micSystem");
  select.querySelectorAll("option:not(#mic-system)").forEach((o) => o.remove());
  for (const m of mics) select.add(new Option(m.name, m.uid));
  if (chosen && !mics.some((m) => m.uid === chosen)) select.add(new Option(t("set.micGone"), chosen));
  select.value = chosen;
  micsLoaded = true;
}
/** Until the list has come, the select holds only "the system's": the saved choice stands. */
export const chosenMic = () => (micsLoaded ? field("mic").value : settings.mic);

export const gainValue = () => ($("mic-gain-value").textContent = `${field("mic_gain").value}%`);
field("mic_gain").addEventListener("input", gainValue);
window.addEventListener("focus", () => loaded && loadMics());

let testing = false;
function testEnded() {
  testing = false;
  $("mic-test").textContent = t("set.micTestStart");
  $("mic-level").style.width = "0";
}
$("mic-test").onclick = async () => {
  if (testing) return api.micTestStop();
  const said_ = $("mic-said");
  said_.className = "";
  said_.textContent = t("set.micTestSpeak");
  try {
    await api.micTestStart(
      chosenMic(),
      Number(field("mic_gain").value),
      field("voice_locale").value,
      field("wake_word").value as Settings["wake_word"],
    );
    testing = true;
    $("mic-test").textContent = t("set.micTestStop");
  } catch (e) {
    said_.className = "bad";
    said_.textContent = said(e);
  }
};
onMicTest((m) => {
  const said_ = $("mic-said");
  switch (m.kind) {
    case "level":
      $("mic-level").style.width = `${Math.round(m.level * 100)}%`;
      return;
    case "words":
      said_.className = m.wake ? "wake" : "heard";
      said_.textContent = m.wake ? `✓ ${m.text}` : `“${m.text}”`;
      said_.title = m.wake ? t("set.micWake") : t("set.micNoWake");
      return;
    case "note":
      // A null note takes the last one back (the input sends sound again).
      if (said_.className !== "heard" && said_.className !== "wake") {
        said_.className = "";
        said_.textContent = m.notice ? said(m.notice) : "";
      }
      return;
    case "error":
      said_.className = "bad";
      said_.textContent = said(m.notice);
      return;
    case "end":
      return testEnded();
  }
});
