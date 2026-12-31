// Sets the colours of a light theme before the page is drawn. A file of its own: the page allows no script inside it.
try {
  var b = JSON.parse(window.localStorage.getItem("meridian_boot_theme") || "null");
  if (b && b.mode === "light") {
    document.documentElement.dataset.mode = "light";
    if (typeof b.bgBase === "string" && /^#[0-9a-fA-F]{6}$/.test(b.bgBase)) {
      document.documentElement.style.setProperty("--bg-base", b.bgBase);
    }
  }
} catch (_) {}
