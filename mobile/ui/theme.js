// Runs before the first paint so the saved theme never flashes.
window.applyTheme = (choice) => {
  const dark = matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.dataset.theme = choice === "auto" ? (dark ? "dark" : "light") : choice;
};
applyTheme(localStorage.getItem("theme") ?? "auto");
