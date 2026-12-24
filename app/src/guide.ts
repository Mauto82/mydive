import { listen } from "@tauri-apps/api/event";

// Guide mode's mark. guide.rs moves the window onto the spot and sends what kind of action it is,
// as Action::describe gives it (left_click(…), double_click(…), right_click(…), drag(…) …).
const mark = document.getElementById("mark") as HTMLDivElement;
listen<string>("guide-kind", (e) => {
  const a = e.payload;
  mark.className = "mark";
  if (a.startsWith("double_click") || a.startsWith("triple_click")) mark.classList.add("double");
  if (a.startsWith("right_click")) mark.classList.add("right");
  if (a.startsWith("drag")) mark.classList.add("drag");
});
