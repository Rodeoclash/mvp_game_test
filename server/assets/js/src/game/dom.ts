/** Finds the element the server rendered with this `data-testid`. */
export function byTestId<T extends HTMLElement = HTMLElement>(
  root: HTMLElement,
  id: string,
): T {
  const element = root.querySelector<T>(`[data-testid="${id}"]`);
  if (!element) throw new Error(`no element with data-testid ${id}`);
  return element;
}

/** Sets the text of `element`, touching the page only if it changes. */
export function setText(element: HTMLElement, text: string): void {
  if (element.textContent !== text) element.textContent = text;
}
