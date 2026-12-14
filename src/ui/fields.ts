import { evaluatePasswordStrength } from "../lib/strength";
import { createIcon } from "./icons";

export function applySecretInputHygiene(
  el: HTMLInputElement | HTMLTextAreaElement,
): void {
  el.setAttribute("autocomplete", "off");
  el.setAttribute("autocorrect", "off");
  el.setAttribute("autocapitalize", "off");
  el.spellcheck = false;
}

export interface PasswordFieldHandle {
  wrapper: HTMLElement;
  input: HTMLInputElement;
  setVisible: (visible: boolean) => void;
  setDisabled: (disabled: boolean) => void;
}

export function createPasswordInput(options: {
  id: string;
  placeholder?: string;
  ariaLabel?: string;
  onInput?: (value: string) => void;
}): PasswordFieldHandle {
  const wrapper = document.createElement("div");
  wrapper.className = "input-group";

  const input = document.createElement("input");
  input.id = options.id;
  input.type = "password";
  input.className = "input input--mono input--has-action";
  if (options.placeholder) input.placeholder = options.placeholder;
  if (options.ariaLabel) input.setAttribute("aria-label", options.ariaLabel);
  applySecretInputHygiene(input);

  const toggleBtn = document.createElement("button");
  toggleBtn.type = "button";
  toggleBtn.className = "input-action-btn";
  toggleBtn.setAttribute("aria-label", "Show password");
  toggleBtn.title = "Show password";
  toggleBtn.appendChild(createIcon("eye", 15));

  let visible = false;

  const setVisible = (next: boolean) => {
    visible = next;
    input.type = visible ? "text" : "password";
    toggleBtn.replaceChildren(createIcon(visible ? "eyeOff" : "eye", 15));
    const label = visible ? "Hide password" : "Show password";
    toggleBtn.setAttribute("aria-label", label);
    toggleBtn.title = label;
  };

  toggleBtn.addEventListener("click", () => {
    setVisible(!visible);
    input.focus();
  });

  if (options.onInput) {
    const cb = options.onInput;
    input.addEventListener("input", () => cb(input.value));
  }

  wrapper.append(input, toggleBtn);

  return {
    wrapper,
    input,
    setVisible,
    setDisabled: (disabled: boolean) => {
      input.disabled = disabled;
      toggleBtn.disabled = disabled;
    },
  };
}

export interface StrengthMeterHandle {
  element: HTMLElement;
  update: (password: string) => void;
}

export function createStrengthMeter(): StrengthMeterHandle {
  const container = document.createElement("div");
  container.className = "strength-meter";
  container.dataset.score = "0";

  const bars = document.createElement("div");
  bars.className = "strength-bars";
  for (let i = 0; i < 4; i++) {
    const bar = document.createElement("span");
    bar.className = "strength-bar";
    bars.appendChild(bar);
  }

  const label = document.createElement("span");
  label.className = "strength-label";
  label.textContent = "";

  container.append(bars, label);

  return {
    element: container,
    update: (password: string) => {
      const result = evaluatePasswordStrength(password);
      container.dataset.score = String(result.score);
      label.textContent = result.label;
    },
  };
}
