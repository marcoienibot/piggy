/** Shows the open one of some tabs that scroll in one line. `scrollIntoView` would move the whole page too. */
export function bringIntoView(list: HTMLElement | null) {
  const tab = list?.querySelector('[aria-selected="true"], [aria-pressed="true"]');
  if (list && tab) {
    const [inner, outer] = [tab.getBoundingClientRect(), list.getBoundingClientRect()];
    list.scrollLeft +=
      Math.min(inner.left - outer.left, 0) + Math.max(inner.right - outer.right, 0);
  }
}
