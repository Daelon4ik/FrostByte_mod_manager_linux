/**
 * Svelte action for popups (menus, the profile list): calls `onClose` on a
 * pointer press outside `node` or on Escape. Usage:
 * `<div use:dismiss={() => (open = false)}>`.
 */
export function dismiss(node: HTMLElement, onClose: () => void) {
  let close = onClose;
  const onPointer = (e: PointerEvent) => {
    if (!node.contains(e.target as Node)) close();
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") close();
  };
  // Capture phase, so the press that opened the popup has already passed.
  window.addEventListener("pointerdown", onPointer, true);
  window.addEventListener("keydown", onKey);
  return {
    update(next: () => void) {
      close = next;
    },
    destroy() {
      window.removeEventListener("pointerdown", onPointer, true);
      window.removeEventListener("keydown", onKey);
    },
  };
}
