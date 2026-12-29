// The native layer (Receiver.kt) owns video and touch; this page shows state and sends commands.
const native = window.ZendenNative;
const $ = (id) => document.getElementById(id);
const all = (selector) => document.querySelectorAll(selector);
let mode = "USB";
let hinted = false;

// Views
function showSettings(open) {
  $("ready").hidden = open;
  $("settings").hidden = !open;
  $("back").hidden = !open;
  $("settings-button").hidden = open;
  $("title").textContent = open ? "Ajustes" : "Zenden";
}
$("settings-button").onclick = () => showSettings(true);
$("back").onclick = () => showSettings(false);

// Theme
function markTheme(choice) {
  all("[data-theme-choice]").forEach((b) => b.setAttribute("aria-checked", b.dataset.themeChoice === choice));
}
all("[data-theme-choice]").forEach((button) => button.addEventListener("click", () => {
  const choice = button.dataset.themeChoice;
  localStorage.setItem("theme", choice);
  applyTheme(choice);
  markTheme(choice);
}));
markTheme(localStorage.getItem("theme") ?? "auto");
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () =>
  applyTheme(localStorage.getItem("theme") ?? "auto"));

// Commands
all("[data-listen]").forEach((button) => button.addEventListener("click", () => {
  native?.listen(button.dataset.listen);
  showSettings(false);
}));
$("stop").onclick = () => native?.stop();
$("accept").onclick = () => native?.answer(true);
$("decline").onclick = () => native?.answer(false);
$("resume").onclick = () => native?.resume();
$("end").onclick = () => native?.endVideo();
$("quality").onchange = (event) => native?.resolution(Number(event.target.value));
all("[data-fill]").forEach((button) => button.addEventListener("click", () => {
  all("[data-fill]").forEach((b) => b.setAttribute("aria-checked", b === button));
  native?.fill(button.dataset.fill === "true");
}));

// A double tap, or a tap on the video around the sheet, returns to the stream.
document.addEventListener("dblclick", () => { if (!$("options").hidden) native?.resume(); });
document.addEventListener("click", (event) => {
  if (!$("options").hidden && !$("options").contains(event.target)) native?.resume();
});

function markListening(active) {
  all(".chip").forEach((chip) => chip.setAttribute("aria-pressed", chip.dataset.listen === active));
}

window.zendenEvent = (event) => {
  switch (event.type) {
    case "status":
      $("status").textContent = event.text;
      break;
    case "pairing":
      $("pairing").textContent = event.code ? `Código manual: ${event.code}` : "";
      $("pairing").hidden = !event.code;
      break;
    case "listening":
      mode = event.mode;
      markListening(mode);
      break;
    case "idle":
      if (!event.listening) markListening(null);
      break;
    case "request":
      $("request-code").textContent = event.code ?? "";
      $("request").hidden = !event.code;
      if (event.code) $("accept").focus({ focusVisible: false });
      break;
    case "video": {
      const link = mode === "WIFI" ? "Wi-Fi" : "USB";
      $("options-title").textContent = `Extendiendo · ${link}`;
      $("stats").textContent = `${event.height}p · H.264 · ${link}`;
      $("quality-field").hidden = !event.interactive;
      $("quality").querySelector('[value="1080"]').hidden = !event.full;
      $("quality").value = String(event.height);
      break;
    }
    case "streaming":
      document.body.classList.toggle("streaming", event.on);
      $("options").hidden = true;
      if (event.on && !hinted) {
        hinted = true;
        $("hint").hidden = false;
        setTimeout(() => ($("hint").hidden = true), 3000);
      }
      break;
    case "options":
      $("options").hidden = !event.open;
      if (event.open) $("resume").focus({ focusVisible: false });
      break;
  }
};
