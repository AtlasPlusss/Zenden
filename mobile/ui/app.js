// The native layer (Receiver.kt) owns video and touch; this page shows state and sends commands.
const native = window.ZendenNative;
const $ = (id) => document.getElementById(id);
let fill = false;
let hinted = false;

document.querySelectorAll("[data-listen]").forEach((button) =>
  button.addEventListener("click", () => native?.listen(button.dataset.listen)));
$("stop").onclick = () => native?.stop();
$("resume").onclick = () => native?.resume();
$("end").onclick = () => native?.endVideo();
$("resolution").onclick = () => native?.resolution();
$("fill").onclick = () => {
  fill = !fill;
  $("fill").textContent = fill ? "Ajustar imagen" : "Rellenar pantalla";
  native?.fill(fill);
};

window.zendenEvent = (event) => {
  switch (event.type) {
    case "status":
      $("status").textContent = event.text;
      break;
    case "pairing":
      $("pairing").textContent = event.code ?? "";
      $("pairing").hidden = !event.code;
      break;
    case "video":
      $("video-info").textContent = `Vídeo · ${event.width} × ${event.height}`;
      $("resolution").hidden = !event.interactive;
      $("resolution").textContent = `Cambiar a ${event.next}p`;
      break;
    case "streaming":
      document.body.classList.toggle("streaming", event.on);
      $("options").hidden = true;
      if (event.on && !hinted) {
        hinted = true;
        $("hint").hidden = false;
        setTimeout(() => ($("hint").hidden = true), 2500);
      }
      break;
    case "options":
      $("options").hidden = !event.open;
      if (event.open) $("resume").focus();
      break;
  }
};

// A tap on the video around the open sheet returns to the stream.
document.addEventListener("click", (event) => {
  if (!$("options").hidden && !$("options").contains(event.target)) native?.resume();
});
