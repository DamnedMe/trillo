// Keeps the app exactly as tall as what the person can see.
//
// When the keyboard comes up, iPhone and Android shrink the visible part
// of the page but not the page itself, and then scroll it: the bar with
// the name would slide away. The app is pinned to the visible part
// instead, so the message field sits on the keyboard and the rest stays.

export function fitToScreen(): void {
  const view = window.visualViewport;
  if (!view) return;
  const root = document.documentElement;
  const fit = () => {
    root.style.setProperty('--app-height', `${view.height}px`);
    root.style.setProperty('--app-top', `${view.offsetTop}px`);
  };
  view.addEventListener('resize', fit);
  view.addEventListener('scroll', fit);
  fit();
}
