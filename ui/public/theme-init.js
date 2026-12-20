// Apply the saved appearance before first paint to avoid a light flash.
// This is an external same-origin script so the production CSP can stay strict.
(function () {
  try {
    ["theme", "demo.v1", "history.v1"].forEach(function (suffix) {
      var key = "duru-vpn." + suffix;
      var legacy = "torbor." + suffix;
      var value = localStorage.getItem(legacy);
      if (value !== null && localStorage.getItem(key) === null) {
        localStorage.setItem(key, value);
        localStorage.removeItem(legacy);
      }
    });
    var mode = localStorage.getItem("duru-vpn.theme") || "system";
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
