/** Finds the element the server rendered with this `data-testid`. */
export function byTestId<T extends HTMLElement = HTMLElement>(
  root: HTMLElement,
  id: string,
): T {
  const element = root.querySelector<T>(`[data-testid="${id}"]`);
  if (!element) throw new Error(`no element with data-testid ${id}`);
  return element;
}
