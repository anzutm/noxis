import {
  getVaultStatus,
  onClipboardCleared,
  onVaultLocked,
  touchActivity,
} from "./api/vault";
import { initTheme } from "./lib/theme";
import type { VaultStatus } from "./types";
import { closeAllModals } from "./ui/modal";
import { showToast } from "./ui/toast";
import { mountAuthView, type AuthViewHandle } from "./ui/views/auth";
import {
  mountWorkspaceView,
  type WorkspaceViewHandle,
} from "./ui/views/workspace";

const ACTIVITY_THROTTLE_MS = 20_000;

class NoxisApp {
  private root: HTMLElement;
  private authHandle: AuthViewHandle | null = null;
  private workspaceHandle: WorkspaceViewHandle | null = null;
  private sessionEpoch = 0;
  private isUnlocked = false;
  private lastActivitySentMs = 0;

  constructor(root: HTMLElement) {
    this.root = root;
  }

  async boot(): Promise<void> {
    initTheme();

    await onVaultLocked((payload) => {
      this.transitionToLocked(payload.reason);
    });

    await onClipboardCleared((payload) => {
      if (payload.reason === "timeout") {
        showToast("Clipboard cleared", "info");
      }
    });

    try {
      const status = await getVaultStatus();
      if (status.unlocked) {
        this.mountWorkspace(status);
      } else {
        this.mountAuth(status.exists ? "unlock" : "setup", null);
      }
    } catch {
      this.mountAuth("unlock", null);
      showToast("Unable to read vault status.", "error");
    }
  }

  private readonly handleUserActivity = (): void => {
    if (!this.isUnlocked) return;
    const now = Date.now();
    if (now - this.lastActivitySentMs < ACTIVITY_THROTTLE_MS) return;
    this.lastActivitySentMs = now;
    void touchActivity().catch(() => {
      // Ignore transient heartbeat errors; backend watcher handles authoritative lock.
    });
  };

  private attachActivityHeartbeat(): void {
    this.lastActivitySentMs = Date.now();
    window.addEventListener("pointerdown", this.handleUserActivity, { passive: true });
    window.addEventListener("keydown", this.handleUserActivity, { passive: true });
  }

  private detachActivityHeartbeat(): void {
    window.removeEventListener("pointerdown", this.handleUserActivity);
    window.removeEventListener("keydown", this.handleUserActivity);
  }

  private teardownCurrentView(): void {
    this.detachActivityHeartbeat();
    closeAllModals();
    if (this.workspaceHandle) {
      this.workspaceHandle.wipeAndDestroy();
      this.workspaceHandle = null;
    }
    if (this.authHandle) {
      this.authHandle.destroy();
      this.authHandle = null;
    }
  }

  private mountAuth(
    mode: "setup" | "unlock",
    lockReason: "auto_lock" | "manual" | null,
  ): void {
    this.isUnlocked = false;
    this.teardownCurrentView();
    const epoch = ++this.sessionEpoch;

    this.authHandle = mountAuthView(this.root, {
      mode,
      lockReason,
      onAuthenticated: (status) => {
        if (epoch !== this.sessionEpoch) return;
        this.mountWorkspace(status);
      },
    });
  }

  private mountWorkspace(status: VaultStatus): void {
    this.teardownCurrentView();
    this.isUnlocked = true;
    const epoch = ++this.sessionEpoch;
    this.attachActivityHeartbeat();

    this.workspaceHandle = mountWorkspaceView(this.root, {
      initialStatus: status,
      onVaultLocked: (reason) => {
        if (epoch !== this.sessionEpoch) return;
        this.transitionToLocked(reason);
      },
    });
  }

  private transitionToLocked(reason: "auto_lock" | "manual"): void {
    if (!this.isUnlocked && this.authHandle) {
      return;
    }
    this.mountAuth("unlock", reason);
  }
}

window.addEventListener("DOMContentLoaded", () => {
  const root = document.getElementById("app");
  if (!root) return;
  const app = new NoxisApp(root);
  void app.boot();
});
