// Chooses the theme before the first paint: the person's choice, or else
// what the phone prefers. A file of its own, outside the app's bundle, so
// that the page is never drawn in the wrong colours first.
(function () {
  var theme;
  try {
    theme = localStorage.getItem('trillo-tema');
  } catch (e) {
    // No storage (private browsing): the phone's preference decides.
  }
  if (theme !== 'chiaro' && theme !== 'scuro') {
    theme = matchMedia('(prefers-color-scheme: dark)').matches ? 'scuro' : 'chiaro';
  }
  document.documentElement.dataset.tema = theme;
})();
