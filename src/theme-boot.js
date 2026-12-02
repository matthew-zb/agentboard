// Runs before style.css paints (classic script; CSP script-src 'self'): the saved theme first, no
// dark→light flash. Key = ui-prefs-logic.js THEME_KEY (a test checks they match).
(function () {
  try {
    if (localStorage.getItem('agentboard.ui.theme') === 'light') document.documentElement.dataset.theme = 'light';
  } catch (_) {}
})();
