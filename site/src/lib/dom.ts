export function required<T extends Element = HTMLElement>(selector: string, root: ParentNode = document): T {
  const element = root.querySelector<T>(selector);
  if (!element) throw new Error(`Missing element: ${selector}`);
  return element;
}

export const all = <T extends Element = HTMLElement>(selector: string, root: ParentNode = document) =>
  Array.from(root.querySelectorAll<T>(selector));

export const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

export const wait = (milliseconds: number) => new Promise<void>((resolve) => setTimeout(resolve, milliseconds));

export function whileVisible(element: Element, start: () => () => void) {
  let stop: (() => void) | undefined;
  new IntersectionObserver(([entry]) => {
    if (entry?.isIntersecting) stop ??= start();
    else {
      stop?.();
      stop = undefined;
    }
  }).observe(element);
}
