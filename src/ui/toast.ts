import { createIcon } from "./icons";

export type ToastKind = "info" | "success" | "error";

let containerEl: HTMLElement | null = null;

function ensureContainer(): HTMLElement {
  if (containerEl && containerEl.isConnected) {
    return containerEl;
  }
  const el = document.createElement("div");
  el.className = "toast-stack";
  el.setAttribute("role", "status");
  el.setAttribute("aria-live", "polite");
  document.body.appendChild(el);
  containerEl = el;
  return el;
}

export function showToast(message: string, kind: ToastKind = "info", durationMs = 2200): void {
  const container = ensureContainer();

  // Keep at most 3 toasts visible at once.
  while (container.childElementCount >= 3) {
    container.firstElementChild?.remove();
  }

  const toast = document.createElement("div");
  toast.className = `toast toast--${kind}`;

  if (kind === "success") {
    toast.appendChild(createIcon("check", 14));
  } else if (kind === "error") {
    toast.appendChild(createIcon("x", 14));
  }

  const text = document.createElement("span");
  text.textContent = message;
  toast.appendChild(text);

  container.appendChild(toast);

  window.setTimeout(() => {
    toast.classList.add("toast--leaving");
    window.setTimeout(() => {
      toast.remove();
    }, 160);
  }, durationMs);
}
