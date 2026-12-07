/* Settings and reminder follow config.theme the same way as the main window:
   body.theme-dark when theme === 'dark' (light is the default, with no class).
   The inline boot in each page reads localStorage before first paint.
   config.get() and CONFIG_UPDATED call applyPageTheme and are authoritative. */
(function () {
  function applyPageTheme(theme) {
    if (theme !== 'light' && theme !== 'dark') return;
    document.body.classList.toggle('theme-dark', theme === 'dark');
    try { localStorage.setItem('theme', theme); } catch (e) {}
  }
  window.applyPageTheme = applyPageTheme;
})();
