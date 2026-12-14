import { createIcon } from "./icons";

export interface ModalHandle {
  close: () => void;
  body: HTMLElement;
}

const activeModals = new Set<() => void>();

export function isModalOpen(): boolean {
  return activeModals.size > 0;
}

export function closeAllModals(): void {
  const closers = Array.from(activeModals);
  for (const close of closers) {
    close();
  }
}

export function openModal(options: {
  title: string;
  width?: number;
  onClose?: () => void;
}): ModalHandle {
  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop";

  const dialog = document.createElement("div");
  dialog.className = "modal-dialog";
  dialog.setAttribute("role", "dialog");
  dialog.setAttribute("aria-modal", "true");
  dialog.setAttribute("aria-label", options.title);
  if (options.width) {
    dialog.style.maxWidth = `${options.width}px`;
  }

  const header = document.createElement("div");
  header.className = "modal-header";

  const titleEl = document.createElement("h2");
  titleEl.className = "modal-title";
  titleEl.textContent = options.title;

  const closeBtn = document.createElement("button");
  closeBtn.type = "button";
  closeBtn.className = "icon-btn";
  closeBtn.setAttribute("aria-label", "Close dialog");
  closeBtn.appendChild(createIcon("x", 16));

  header.append(titleEl, closeBtn);

  const body = document.createElement("div");
  body.className = "modal-body";

  dialog.append(header, body);
  backdrop.appendChild(dialog);
  document.body.appendChild(backdrop);

  let closed = false;

  const close = () => {
    if (closed) return;
    closed = true;
    activeModals.delete(close);
    window.removeEventListener("keydown", onKeyDown, true);
    // Wipe any inputs inside modal before removal.
    for (const field of backdrop.querySelectorAll("input, textarea")) {
      (field as HTMLInputElement | HTMLTextAreaElement).value = "";
    }
    backdrop.remove();
    options.onClose?.();
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
    }
  };

  closeBtn.addEventListener("click", close);
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) {
      close();
    }
  });
  window.addEventListener("keydown", onKeyDown, true);
  activeModals.add(close);

  return { close, body };
}

export function showConfirmDialog(options: {
  title: string;
  message: string;
  confirmLabel: string;
  danger?: boolean;
}): Promise<boolean> {
  return new Promise<boolean>((resolve) => {
    let resolved = false;
    const finish = (value: boolean) => {
      if (resolved) return;
      resolved = true;
      resolve(value);
    };

    const modal = openModal({
      title: options.title,
      width: 400,
      onClose: () => finish(false),
    });

    const msg = document.createElement("p");
    msg.className = "confirm-message";
    msg.textContent = options.message;

    const actions = document.createElement("div");
    actions.className = "modal-actions";

    const cancelBtn = document.createElement("button");
    cancelBtn.type = "button";
    cancelBtn.className = "btn btn--secondary";
    cancelBtn.textContent = "Cancel";
    cancelBtn.addEventListener("click", () => {
      finish(false);
      modal.close();
    });

    const confirmBtn = document.createElement("button");
    confirmBtn.type = "button";
    confirmBtn.className = options.danger ? "btn btn--danger" : "btn btn--primary";
    confirmBtn.textContent = options.confirmLabel;
    confirmBtn.addEventListener("click", () => {
      finish(true);
      modal.close();
    });

    actions.append(cancelBtn, confirmBtn);
    modal.body.append(msg, actions);
    confirmBtn.focus();
  });
}
