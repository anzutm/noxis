import {
  changeMasterPassword,
  parseVaultError,
  setAutoLockTimeout,
  setClipboardClearTimeout,
  setCloseToTray,
} from "../../api/vault";
import { copyToClipboard } from "../../lib/clipboard";
import { getTheme, setTheme, subscribeTheme } from "../../lib/theme";
import type { ThemeMode } from "../../types";
import { createPasswordInput, createStrengthMeter } from "../fields";
import { createIcon } from "../icons";
import { openModal } from "../modal";
import { showToast } from "../toast";

const AUTO_LOCK_PRESETS: Array<{ label: string; seconds: number }> = [
  { label: "1 min", seconds: 60 },
  { label: "5 min", seconds: 300 },
  { label: "15 min", seconds: 900 },
  { label: "30 min", seconds: 1800 },
  { label: "Never", seconds: 0 },
];

const CLIPBOARD_CLEAR_PRESETS: Array<{ label: string; seconds: number }> = [
  { label: "10s", seconds: 10 },
  { label: "20s", seconds: 20 },
  { label: "30s", seconds: 30 },
  { label: "60s", seconds: 60 },
  { label: "Off", seconds: 0 },
];

export interface SettingsModalOptions {
  autoLockSecs: number;
  clipboardClearSecs: number;
  closeToTray: boolean;
  vaultPath: string;
  onAutoLockChanged: (seconds: number) => void;
  onClipboardClearChanged: (seconds: number) => void;
  onCloseToTrayChanged: (enabled: boolean) => void;
  onVaultLocked: () => void;
}

export function openSettingsModal(options: SettingsModalOptions): void {
  let closed = false;
  let currentAutoLock = options.autoLockSecs;
  let currentClipboardClear = options.clipboardClearSecs;
  let currentCloseToTray = options.closeToTray;
  let unsubTheme: (() => void) | null = null;

  const modal = openModal({
    title: "Settings",
    width: 480,
    onClose: () => {
      closed = true;
      unsubTheme?.();
    },
  });

  // --- Section 1: Appearance ---
  const appearanceSection = document.createElement("section");
  appearanceSection.className = "settings-section";

  const appearanceTitle = document.createElement("h3");
  appearanceTitle.className = "settings-heading";
  appearanceTitle.textContent = "Appearance";

  const themeRow = document.createElement("div");
  themeRow.className = "settings-row";

  const themeLabel = document.createElement("span");
  themeLabel.className = "settings-label";
  themeLabel.textContent = "Theme";

  const themeControl = document.createElement("div");
  themeControl.className = "segmented";
  themeControl.setAttribute("role", "group");
  themeControl.setAttribute("aria-label", "Theme mode");

  const themeButtons = new Map<ThemeMode, HTMLButtonElement>();
  for (const mode of ["dark", "light"] as ThemeMode[]) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "segmented-btn";
    btn.textContent = mode === "dark" ? "Dark" : "Light";
    btn.addEventListener("click", () => setTheme(mode));
    themeButtons.set(mode, btn);
    themeControl.appendChild(btn);
  }

  const syncThemeButtons = () => {
    const active = getTheme();
    for (const [mode, btn] of themeButtons.entries()) {
      const isSelected = mode === active;
      btn.classList.toggle("is-active", isSelected);
      btn.setAttribute("aria-pressed", String(isSelected));
    }
  };
  syncThemeButtons();
  unsubTheme = subscribeTheme(syncThemeButtons);

  themeRow.append(themeLabel, themeControl);
  appearanceSection.append(appearanceTitle, themeRow);

  // --- Section 2: Security (Auto-Lock) ---
  const lockSection = document.createElement("section");
  lockSection.className = "settings-section";

  const lockTitle = document.createElement("h3");
  lockTitle.className = "settings-heading";
  lockTitle.textContent = "Auto-Lock";

  const lockDesc = document.createElement("p");
  lockDesc.className = "settings-desc";
  lockDesc.textContent = "Automatically lock the vault and wipe RAM after inactivity.";

  const lockControl = document.createElement("div");
  lockControl.className = "segmented segmented--full";
  lockControl.setAttribute("role", "group");
  lockControl.setAttribute("aria-label", "Auto-lock timeout");

  const lockButtons = new Map<number, HTMLButtonElement>();

  const syncLockButtons = () => {
    for (const [secs, btn] of lockButtons.entries()) {
      const active = secs === currentAutoLock;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-pressed", String(active));
    }
  };

  for (const preset of AUTO_LOCK_PRESETS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "segmented-btn";
    btn.textContent = preset.label;
    btn.addEventListener("click", async () => {
      if (closed || preset.seconds === currentAutoLock) return;
      try {
        await setAutoLockTimeout(preset.seconds);
        if (closed) return;
        currentAutoLock = preset.seconds;
        syncLockButtons();
        options.onAutoLockChanged(preset.seconds);
        showToast(
          preset.seconds === 0
            ? "Auto-lock disabled"
            : `Auto-lock set to ${preset.label}`,
          "success",
        );
      } catch (err) {
        if (closed) return;
        syncLockButtons();
        const parsed = parseVaultError(err);
        if (parsed.code === "VAULT_LOCKED") {
          options.onVaultLocked();
          return;
        }
        showToast(parsed.message, "error");
      }
    });
    lockButtons.set(preset.seconds, btn);
    lockControl.appendChild(btn);
  }
  syncLockButtons();

  lockSection.append(lockTitle, lockDesc, lockControl);

  // --- Section 2b: Clipboard Auto-Clear ---
  const clipSection = document.createElement("section");
  clipSection.className = "settings-section";

  const clipTitle = document.createElement("h3");
  clipTitle.className = "settings-heading";
  clipTitle.textContent = "Clipboard Auto-Clear";

  const clipDesc = document.createElement("p");
  clipDesc.className = "settings-desc";
  clipDesc.textContent =
    "Clear copied passwords and notes from the Wayland clipboard after a delay.";

  const clipControl = document.createElement("div");
  clipControl.className = "segmented segmented--full";
  clipControl.setAttribute("role", "group");
  clipControl.setAttribute("aria-label", "Clipboard auto-clear timeout");

  const clipButtons = new Map<number, HTMLButtonElement>();
  const syncClipButtons = () => {
    for (const [secs, btn] of clipButtons.entries()) {
      const active = secs === currentClipboardClear;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-pressed", String(active));
    }
  };

  for (const preset of CLIPBOARD_CLEAR_PRESETS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "segmented-btn";
    btn.textContent = preset.label;
    btn.addEventListener("click", async () => {
      if (closed || preset.seconds === currentClipboardClear) return;
      try {
        await setClipboardClearTimeout(preset.seconds);
        if (closed) return;
        currentClipboardClear = preset.seconds;
        syncClipButtons();
        options.onClipboardClearChanged(preset.seconds);
        showToast(
          preset.seconds === 0
            ? "Clipboard auto-clear disabled"
            : `Clipboard clears after ${preset.label}`,
          "success",
        );
      } catch (err) {
        if (closed) return;
        syncClipButtons();
        showToast(parseVaultError(err).message, "error");
      }
    });
    clipButtons.set(preset.seconds, btn);
    clipControl.appendChild(btn);
  }
  syncClipButtons();

  clipSection.append(clipTitle, clipDesc, clipControl);

  // --- Section 2c: Desktop (Close to System Tray) ---
  const desktopSection = document.createElement("section");
  desktopSection.className = "settings-section";

  const desktopTitle = document.createElement("h3");
  desktopTitle.className = "settings-heading";
  desktopTitle.textContent = "Desktop";

  const trayRow = document.createElement("div");
  trayRow.className = "settings-row";

  const trayLabel = document.createElement("span");
  trayLabel.className = "settings-label";
  trayLabel.textContent = "Close to system tray";

  const trayControl = document.createElement("div");
  trayControl.className = "segmented";
  trayControl.setAttribute("role", "group");
  trayControl.setAttribute("aria-label", "Close to system tray");

  const trayOnBtn = document.createElement("button");
  trayOnBtn.type = "button";
  trayOnBtn.className = "segmented-btn";
  trayOnBtn.textContent = "On";

  const trayOffBtn = document.createElement("button");
  trayOffBtn.type = "button";
  trayOffBtn.className = "segmented-btn";
  trayOffBtn.textContent = "Off";

  const syncTrayButtons = () => {
    trayOnBtn.classList.toggle("is-active", currentCloseToTray);
    trayOnBtn.setAttribute("aria-pressed", String(currentCloseToTray));
    trayOffBtn.classList.toggle("is-active", !currentCloseToTray);
    trayOffBtn.setAttribute("aria-pressed", String(!currentCloseToTray));
  };

  const applyCloseToTray = async (enabled: boolean) => {
    if (closed || enabled === currentCloseToTray) return;
    try {
      await setCloseToTray(enabled);
      if (closed) return;
      currentCloseToTray = enabled;
      syncTrayButtons();
      options.onCloseToTrayChanged(enabled);
      showToast(
        enabled ? "Close to system tray enabled" : "Close to system tray disabled",
        "success",
      );
    } catch (err) {
      if (closed) return;
      syncTrayButtons();
      showToast(parseVaultError(err).message, "error");
    }
  };

  trayOnBtn.addEventListener("click", () => void applyCloseToTray(true));
  trayOffBtn.addEventListener("click", () => void applyCloseToTray(false));
  syncTrayButtons();

  trayControl.append(trayOnBtn, trayOffBtn);
  trayRow.append(trayLabel, trayControl);
  desktopSection.append(desktopTitle, trayRow);

  // --- Section 2d: Vault (Read-Only Info) ---
  const vaultSection = document.createElement("section");
  vaultSection.className = "settings-section";

  const vaultTitle = document.createElement("h3");
  vaultTitle.className = "settings-heading";
  vaultTitle.textContent = "Vault";

  const vaultCard = document.createElement("div");
  vaultCard.className = "settings-info-card";

  const formatRow = document.createElement("div");
  formatRow.className = "settings-info-row";

  const formatLabel = document.createElement("span");
  formatLabel.className = "settings-info-label";
  formatLabel.textContent = "Format";

  const formatValue = document.createElement("span");
  formatValue.className = "settings-info-value settings-info-value--mono";
  formatValue.textContent = "NOXS v1 · Argon2id + AES-256-GCM";

  formatRow.append(formatLabel, formatValue);

  const locationRow = document.createElement("div");
  locationRow.className = "settings-info-row settings-info-row--location";

  const locationBody = document.createElement("div");
  locationBody.className = "settings-info-body";

  const locationLabel = document.createElement("span");
  locationLabel.className = "settings-info-label";
  locationLabel.textContent = "Location";

  const locationValue = document.createElement("span");
  locationValue.className = "settings-info-path";
  locationValue.textContent = options.vaultPath || "Unavailable";
  locationValue.title = options.vaultPath;

  locationBody.append(locationLabel, locationValue);

  const copyPathBtn = document.createElement("button");
  copyPathBtn.type = "button";
  copyPathBtn.className = "icon-btn";
  copyPathBtn.setAttribute("aria-label", "Copy vault path");
  copyPathBtn.title = "Copy vault path";
  copyPathBtn.disabled = options.vaultPath.length === 0;
  copyPathBtn.appendChild(createIcon("copy", 15));

  copyPathBtn.addEventListener("click", async () => {
    if (closed || options.vaultPath.length === 0) return;
    const res = await copyToClipboard(options.vaultPath, false);
    if (closed) return;
    if (!res.ok) {
      showToast(res.error ?? "Unable to copy vault path to clipboard", "error");
      return;
    }
    showToast("Vault location copied", "success");
    copyPathBtn.replaceChildren(createIcon("check", 15));
    copyPathBtn.classList.add("is-copied");
    window.setTimeout(() => {
      if (!closed && copyPathBtn.isConnected) {
        copyPathBtn.replaceChildren(createIcon("copy", 15));
        copyPathBtn.classList.remove("is-copied");
      }
    }, 1400);
  });

  locationRow.append(locationBody, copyPathBtn);
  vaultCard.append(formatRow, locationRow);
  vaultSection.append(vaultTitle, vaultCard);

  // --- Section 3: Change Master Password ---
  const pwSection = document.createElement("section");
  pwSection.className = "settings-section";

  const pwTitle = document.createElement("h3");
  pwTitle.className = "settings-heading";
  pwTitle.textContent = "Change Master Password";

  const pwForm = document.createElement("form");
  pwForm.className = "settings-form";
  pwForm.noValidate = true;

  const feedbackBanner = document.createElement("div");
  feedbackBanner.className = "banner";
  feedbackBanner.hidden = true;

  const setFeedback = (kind: "danger" | "success" | null, text: string) => {
    if (!kind) {
      feedbackBanner.hidden = true;
      feedbackBanner.textContent = "";
      return;
    }
    feedbackBanner.className = `banner banner--${kind}`;
    feedbackBanner.textContent = text;
    feedbackBanner.hidden = false;
  };

  const currentField = createPasswordInput({
    id: "settings-current-pw",
    placeholder: "Current master password",
    onInput: () => setFeedback(null, ""),
  });

  const strengthMeter = createStrengthMeter();
  const newField = createPasswordInput({
    id: "settings-new-pw",
    placeholder: "New master password",
    onInput: (val) => {
      setFeedback(null, "");
      strengthMeter.update(val);
    },
  });

  const confirmField = createPasswordInput({
    id: "settings-confirm-pw",
    placeholder: "Confirm new master password",
    onInput: () => setFeedback(null, ""),
  });

  const makeField = (labelText: string, forId: string, control: HTMLElement, extra?: HTMLElement) => {
    const group = document.createElement("div");
    group.className = "field";
    const label = document.createElement("label");
    label.className = "field-label";
    label.htmlFor = forId;
    label.textContent = labelText;
    group.append(label, control);
    if (extra) group.appendChild(extra);
    return group;
  };

  const submitBtn = document.createElement("button");
  submitBtn.type = "submit";
  submitBtn.className = "btn btn--primary";
  submitBtn.textContent = "Update Master Password";

  const formFooter = document.createElement("div");
  formFooter.className = "modal-actions";
  formFooter.appendChild(submitBtn);

  pwForm.append(
    makeField("Current password", "settings-current-pw", currentField.wrapper),
    makeField("New password", "settings-new-pw", newField.wrapper, strengthMeter.element),
    makeField("Confirm new password", "settings-confirm-pw", confirmField.wrapper),
    feedbackBanner,
    formFooter,
  );

  let savingPw = false;

  pwForm.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (savingPw || closed) return;

    const currentPw = currentField.input.value;
    const newPw = newField.input.value;
    const confirmPw = confirmField.input.value;

    if (currentPw.length === 0) {
      setFeedback("danger", "Enter your current master password.");
      currentField.input.focus();
      return;
    }
    if (newPw.length < 8) {
      setFeedback("danger", "New master password must be at least 8 characters.");
      newField.input.focus();
      return;
    }
    if (newPw !== confirmPw) {
      setFeedback("danger", "New passwords do not match.");
      confirmField.input.focus();
      return;
    }

    savingPw = true;
    submitBtn.disabled = true;
    submitBtn.textContent = "Re-encrypting vault…";
    currentField.setDisabled(true);
    newField.setDisabled(true);
    confirmField.setDisabled(true);
    setFeedback(null, "");

    try {
      await changeMasterPassword(currentPw, newPw);
      if (closed) return;
      currentField.input.value = "";
      newField.input.value = "";
      confirmField.input.value = "";
      strengthMeter.update("");
      setFeedback("success", "Master password updated and vault re-encrypted.");
      showToast("Master password updated", "success");
    } catch (err) {
      if (closed) return;
      const parsed = parseVaultError(err);
      if (parsed.code === "VAULT_LOCKED") {
        modal.close();
        options.onVaultLocked();
        return;
      }
      setFeedback("danger", parsed.message);
    } finally {
      if (!closed) {
        savingPw = false;
        submitBtn.disabled = false;
        submitBtn.textContent = "Update Master Password";
        currentField.setDisabled(false);
        newField.setDisabled(false);
        confirmField.setDisabled(false);
      }
    }
  });

  pwSection.append(pwTitle, pwForm);

  modal.body.append(
    appearanceSection,
    lockSection,
    clipSection,
    desktopSection,
    vaultSection,
    pwSection,
  );
}
