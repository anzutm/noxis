import { initVault, parseVaultError, unlockVault } from "../../api/vault";
import { getTheme, subscribeTheme, toggleTheme } from "../../lib/theme";
import type { VaultStatus } from "../../types";
import { createPasswordInput, createStrengthMeter } from "../fields";
import { createIcon } from "../icons";

export interface AuthViewOptions {
  mode: "setup" | "unlock";
  lockReason: "auto_lock" | "manual" | null;
  onAuthenticated: (status: VaultStatus) => void;
}

export interface AuthViewHandle {
  destroy: () => void;
}

export function mountAuthView(
  root: HTMLElement,
  options: AuthViewOptions,
): AuthViewHandle {
  let destroyed = false;
  let submitting = false;

  const shell = document.createElement("div");
  shell.className = "auth-shell";

  // Top-right theme toggle.
  const themeBtn = document.createElement("button");
  themeBtn.type = "button";
  themeBtn.className = "icon-btn auth-theme-btn";
  const renderThemeBtn = () => {
    const dark = getTheme() === "dark";
    themeBtn.replaceChildren(createIcon(dark ? "sun" : "moon", 16));
    const label = dark ? "Switch to light mode" : "Switch to dark mode";
    themeBtn.setAttribute("aria-label", label);
    themeBtn.title = label;
  };
  renderThemeBtn();
  themeBtn.addEventListener("click", () => toggleTheme());
  const unsubTheme = subscribeTheme(renderThemeBtn);

  const card = document.createElement("section");
  card.className = "auth-card";

  // Brand header.
  const brand = document.createElement("div");
  brand.className = "auth-brand";

  const brandIcon = document.createElement("div");
  brandIcon.className = "auth-brand-mark";
  brandIcon.appendChild(createIcon("lock", 18));

  const brandText = document.createElement("div");
  const title = document.createElement("h1");
  title.className = "auth-title";
  title.textContent = "Noxis";

  const subtitle = document.createElement("p");
  subtitle.className = "auth-subtitle";
  subtitle.textContent =
    options.mode === "setup"
      ? "Create a master password to initialize your encrypted vault."
      : "Enter your master password to unlock the vault.";

  brandText.append(title, subtitle);
  brand.append(brandIcon, brandText);
  card.appendChild(brand);

  // Subtle notice when locked by inactivity.
  if (options.mode === "unlock" && options.lockReason === "auto_lock") {
    const notice = document.createElement("div");
    notice.className = "banner banner--warning";
    notice.setAttribute("role", "status");
    notice.textContent = "Vault locked automatically due to inactivity.";
    card.appendChild(notice);
  }

  const form = document.createElement("form");
  form.className = "auth-form";
  form.noValidate = true;

  const errorBanner = document.createElement("div");
  errorBanner.className = "banner banner--danger";
  errorBanner.setAttribute("role", "alert");
  errorBanner.hidden = true;

  const setError = (msg: string | null) => {
    if (!msg) {
      errorBanner.hidden = true;
      errorBanner.textContent = "";
    } else {
      errorBanner.hidden = false;
      errorBanner.textContent = msg;
    }
  };

  // Primary password field.
  const pwGroup = document.createElement("div");
  pwGroup.className = "field";

  const pwLabel = document.createElement("label");
  pwLabel.className = "field-label";
  pwLabel.htmlFor = "auth-master-password";
  pwLabel.textContent = "Master password";

  const strengthMeter = options.mode === "setup" ? createStrengthMeter() : null;

  const pwField = createPasswordInput({
    id: "auth-master-password",
    placeholder:
      options.mode === "setup" ? "Choose a strong master password" : "Enter master password",
    onInput: (val) => {
      setError(null);
      strengthMeter?.update(val);
    },
  });

  pwGroup.append(pwLabel, pwField.wrapper);
  if (strengthMeter) {
    pwGroup.appendChild(strengthMeter.element);
  }
  form.appendChild(pwGroup);

  // Confirm password field in setup mode.
  let confirmField: ReturnType<typeof createPasswordInput> | null = null;
  if (options.mode === "setup") {
    const confirmGroup = document.createElement("div");
    confirmGroup.className = "field";

    const confirmLabel = document.createElement("label");
    confirmLabel.className = "field-label";
    confirmLabel.htmlFor = "auth-confirm-password";
    confirmLabel.textContent = "Confirm master password";

    confirmField = createPasswordInput({
      id: "auth-confirm-password",
      placeholder: "Re-enter master password",
      onInput: () => setError(null),
    });

    confirmGroup.append(confirmLabel, confirmField.wrapper);
    form.appendChild(confirmGroup);
  }

  form.appendChild(errorBanner);

  const submitBtn = document.createElement("button");
  submitBtn.type = "submit";
  submitBtn.className = "btn btn--primary btn--full";
  const idleLabel = options.mode === "setup" ? "Create Vault" : "Unlock Vault";
  const busyLabel = options.mode === "setup" ? "Creating vault…" : "Unlocking…";
  submitBtn.textContent = idleLabel;

  form.appendChild(submitBtn);
  card.appendChild(form);

  if (options.mode === "setup") {
    const hint = document.createElement("p");
    hint.className = "auth-footnote";
    hint.textContent =
      "Your master password encrypts the local vault and cannot be recovered if lost.";
    card.appendChild(hint);
  }

  shell.append(themeBtn, card);
  root.replaceChildren(shell);

  const setBusy = (busy: boolean) => {
    submitting = busy;
    submitBtn.disabled = busy;
    submitBtn.textContent = busy ? busyLabel : idleLabel;
    pwField.setDisabled(busy);
    confirmField?.setDisabled(busy);
  };

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (submitting || destroyed) return;

    const password = pwField.input.value;
    if (password.length === 0) {
      setError("Please enter a master password.");
      pwField.input.focus();
      return;
    }

    if (options.mode === "setup") {
      if (password.length < 8) {
        setError("Master password should be at least 8 characters.");
        pwField.input.focus();
        return;
      }
      if (confirmField && password !== confirmField.input.value) {
        setError("Passwords do not match.");
        confirmField.input.focus();
        return;
      }
    }

    setError(null);
    setBusy(true);

    try {
      const status =
        options.mode === "setup"
          ? await initVault(password)
          : await unlockVault(password);

      if (destroyed) return;
      pwField.input.value = "";
      if (confirmField) confirmField.input.value = "";
      options.onAuthenticated(status);
    } catch (err) {
      if (destroyed) return;
      const parsed = parseVaultError(err);
      setError(parsed.message);
      setBusy(false);
      pwField.input.select();
      pwField.input.focus();
    }
  });

  // Focus master password immediately on mount.
  window.requestAnimationFrame(() => {
    if (!destroyed) {
      pwField.input.focus();
    }
  });

  return {
    destroy: () => {
      if (destroyed) return;
      destroyed = true;
      unsubTheme();
      pwField.input.value = "";
      if (confirmField) confirmField.input.value = "";
      root.replaceChildren();
    },
  };
}
