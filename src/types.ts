export type ThemeMode = "dark" | "light";

export type VaultErrorCode =
  | "INVALID_FORMAT"
  | "UNSUPPORTED_VERSION"
  | "CRYPTO_ERROR"
  | "WRONG_PASSWORD_OR_CORRUPTED"
  | "IO_ERROR"
  | "SERIALIZATION_ERROR"
  | "VAULT_ALREADY_EXISTS"
  | "VAULT_NOT_FOUND"
  | "VAULT_LOCKED"
  | "ENTRY_NOT_FOUND"
  | "INVALID_INPUT"
  | "CLIPBOARD_ERROR"
  | "UNKNOWN";

export interface VaultErrorPayload {
  code: VaultErrorCode;
  message: string;
}

export interface VaultStatus {
  exists: boolean;
  unlocked: boolean;
  entry_count: number;
  auto_lock_secs: number;
  clipboard_clear_secs: number;
  close_to_tray: boolean;
  groups: string[];
  vault_path: string;
}

export interface EntrySummary {
  id: string;
  title: string;
  username: string;
  url: string | null;
  tags: string[];
  group: string | null;
  created_at: number;
  updated_at: number;
}

export interface EntryDetail extends EntrySummary {
  password: string;
  notes: string | null;
}

export interface UpsertEntryInput {
  id: string | null;
  title: string;
  username: string;
  password: string;
  url: string | null;
  notes: string | null;
  tags: string[];
  group: string | null;
}

export interface PasswordGenOptions {
  length: number;
  uppercase: boolean;
  lowercase: boolean;
  digits: boolean;
  symbols: boolean;
  exclude_ambiguous: boolean;
}

export interface VaultLockedPayload {
  reason: "auto_lock" | "manual";
}

export interface CopyClipboardResult {
  cleared_in_secs: number | null;
}

export interface ClipboardClearedPayload {
  reason: "timeout" | "vault_locked" | "manual";
}
