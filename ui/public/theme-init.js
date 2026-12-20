// Apply the saved appearance before first paint to avoid a light flash.
// This is an external same-origin script so the production CSP can stay strict.
(function () {
  try {
    var mode = localStorage.getItem("torbor.theme") || "system";
    var dark =
      mode === "dark" ||
      (mode === "system" &&
        window.matchMedia &&
        window.matchMedia("(prefers-color-scheme: dark)").matches);
    var root = document.documentElement;
    root.dataset.theme = dark ? "dark" : "light";
    root.dataset.themeMode = mode;
    root.style.colorScheme = dark ? "dark" : "light";
    var meta = document.querySelector('meta[name="theme-color"]');
    if (meta) meta.setAttribute("content", dark ? "#06162a" : "#edf4fc");
  } catch (e) {}
})();
