import {
  changeMasterPassword,
  parseVaultError,
  setAutoLockTimeout,
} from "../../api/vault";
import { getTheme, setTheme, subscribeTheme } from "../../lib/theme";
import type { ThemeMode } from "../../types";
import { createPasswordInput, createStrengthMeter } from "../fields";
import { openModal } from "../modal";
import { showToast } from "../toast";

const AUTO_LOCK_PRESETS: Array<{ label: string; seconds: number }> = [
  { label: "1 min", seconds: 60 },
  { label: "5 min", seconds: 300 },
  { label: "15 min", seconds: 900 },
  { label: "30 min", seconds: 1800 },
  { label: "Never", seconds: 0 },
];

export interface SettingsModalOptions {
  autoLockSecs: number;
  onAutoLockChanged: (seconds: number) => void;
  onVaultLocked: () => void;
}

export function openSettingsModal(options: SettingsModalOptions): void {
  let closed = false;
  let currentAutoLock = options.autoLockSecs;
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

  modal.body.append(appearanceSection, lockSection, pwSection);
}
