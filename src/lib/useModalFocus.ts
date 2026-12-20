import { useLayoutEffect, useRef, type RefObject } from "react";

const FOCUSABLE = "button, [href], input, select, textarea, summary, [tabindex]";

interface ModalEntry {
  root: HTMLElement;
  opener: HTMLElement | null;
}

const modals: ModalEntry[] = [];
const isolated = new Set<HTMLElement>();
const deferred = new Set<() => void>();

export function afterDialogsClose(show: () => void) {
  if (!modals.length) {
    show();
    return;
  }
  deferred.add(show);
  return () => { deferred.delete(show); };
}

function isolateTopDialog() {
  for (const element of isolated) element.inert = false;
  isolated.clear();
  let branch = modals.at(-1)?.root;
  while (branch?.parentElement) {
    const parent: HTMLElement = branch.parentElement;
    for (const sibling of parent.children) {
      if (!(sibling instanceof HTMLElement) || sibling === branch || sibling.inert || sibling.hasAttribute("data-modal-exempt")) continue;
      if (sibling.getAttribute("aria-hidden") === "true" || sibling.getAttribute("tabindex") === "-1" && sibling.matches("button")) continue;
      sibling.inert = true;
      isolated.add(sibling);
    }
    if (parent === document.body) break;
    branch = parent;
  }
}

function canFocus(element: HTMLElement) {
  return element.isConnected && !element.matches(":disabled") && !element.closest("[inert], [hidden], [aria-hidden=true]") &&
    element.getClientRects().length > 0 && getComputedStyle(element).visibility !== "hidden";
}

function focusDialog(root: HTMLElement) {
  const preferred = root.querySelector<HTMLElement>("[data-autofocus]");
  const target = preferred && canFocus(preferred) ? preferred :
    Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).find((element) => element.tabIndex >= 0 && canFocus(element));
  (target ?? root).focus();
}

export function useModalFocus(
  open: boolean,
  container: RefObject<HTMLElement | null>,
  onClose?: () => void,
): void {
  const close = useRef(onClose);
  close.current = onClose;

  useLayoutEffect(() => {
    const root = container.current;
    if (!open || !root) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const modal = { root, opener };
    const hadTabIndex = root.hasAttribute("tabindex");
    if (!hadTabIndex) root.tabIndex = -1;
    modals.push(modal);
    isolateTopDialog();
    focusDialog(root);
    const onKeyDown = (event: KeyboardEvent) => {
      if (modals.at(-1) !== modal || event.isComposing || event.defaultPrevented) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!event.repeat) close.current?.();
        return;
      }
      if (event.key !== "Tab") return;
      const controls = Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE))
        .filter((element) => element.tabIndex >= 0 && canFocus(element));
      const active = document.activeElement;
      const edge = event.shiftKey ? controls[0] : controls.at(-1);
      const direction = event.shiftKey ? Node.DOCUMENT_POSITION_PRECEDING : Node.DOCUMENT_POSITION_FOLLOWING;
      if (!edge || !active || !root.contains(active) || !(active.compareDocumentPosition(edge) & direction)) {
        event.preventDefault();
        (event.shiftKey ? controls.at(-1) ?? root : controls[0] ?? root).focus();
      }
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("keydown", onKeyDown, true);
      const index = modals.indexOf(modal);
      const above = modals[index + 1];
      if (above && (!above.opener || root.contains(above.opener))) above.opener = modal.opener;
      modals.splice(index, 1);
      if (!modals.length && deferred.size) queueMicrotask(() => {
        if (modals.length) return;
        for (const show of deferred) show();
        deferred.clear();
      });
      if (!hadTabIndex) root.removeAttribute("tabindex");
      isolateTopDialog();
      if (above) return;
      const previous = modals.at(-1)?.root;
      const target = modal.opener;
      if (previous) {
        if (target && previous.contains(target) && canFocus(target)) target.focus({ preventScroll: true });
        else focusDialog(previous);
        return;
      }
      requestAnimationFrame(() => {
        if (modals.length || (document.activeElement !== document.body && !root.contains(document.activeElement))) return;
        const restore = target && target !== document.body && canFocus(target) && !target.closest('[role="dialog"], [role="alertdialog"]')
          ? target
          : document.querySelector<HTMLElement>('nav[aria-label="Profiles"] [aria-current="page"]');
        restore?.focus({ preventScroll: true });
      });
    };
  }, [container, open]);
}
