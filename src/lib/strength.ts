export interface PasswordStrength {
  score: 0 | 1 | 2 | 3 | 4;
  label: "" | "Weak" | "Fair" | "Good" | "Strong";
}

export function evaluatePasswordStrength(password: string): PasswordStrength {
  if (password.length === 0) {
    return { score: 0, label: "" };
  }

  let points = 0;

  if (password.length >= 8) points += 1;
  if (password.length >= 12) points += 1;
  if (password.length >= 16) points += 1;
  if (password.length >= 20) points += 1;

  const hasLower = /[a-z]/.test(password);
  const hasUpper = /[A-Z]/.test(password);
  const hasDigit = /[0-9]/.test(password);
  const hasSymbol = /[^a-zA-Z0-9]/.test(password);

  const classes = [hasLower, hasUpper, hasDigit, hasSymbol].filter(Boolean).length;
  points += classes;

  // Penalize low unique character ratio or repeated runs.
  const uniqueChars = new Set(password).size;
  if (uniqueChars <= 4 || /(.)\1{3,}/.test(password)) {
    points = Math.max(1, points - 3);
  }

  if (password.length < 8 || points <= 2) {
    return { score: 1, label: "Weak" };
  }
  if (points <= 4) {
    return { score: 2, label: "Fair" };
  }
  if (points <= 6) {
    return { score: 3, label: "Good" };
  }
  return { score: 4, label: "Strong" };
}
