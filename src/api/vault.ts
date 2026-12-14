import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ClipboardClearedPayload,
  CopyClipboardResult,
  EntryDetail,
  EntrySummary,
  PasswordGenOptions,
  UpsertEntryInput,
  VaultErrorCode,
  VaultErrorPayload,
  VaultLockedPayload,
  VaultStatus,
} from "../types";

export const VAULT_LOCKED_EVENT = "vault-locked";
export const CLIPBOARD_CLEARED_EVENT = "clipboard-cleared";

export async function getVaultStatus(): Promise<VaultStatus> {
  return invoke<VaultStatus>("vault_status");
}

export async function initVault(masterPassword: string): Promise<VaultStatus> {
  return invoke<VaultStatus>("init_vault", { masterPassword });
}

export async function unlockVault(masterPassword: string): Promise<VaultStatus> {
  return invoke<VaultStatus>("unlock_vault", { masterPassword });
}

export async function lockVault(): Promise<void> {
  return invoke<void>("lock_vault");
}

export async function touchActivity(): Promise<void> {
  return invoke<void>("touch_activity");
}

export async function setAutoLockTimeout(seconds: number): Promise<void> {
  return invoke<void>("set_auto_lock_timeout", { seconds });
}

export async function setCloseToTray(enabled: boolean): Promise<void> {
  return invoke<void>("set_close_to_tray", { enabled });
}

export async function copyToClipboardIpc(
  text: string,
  sensitive: boolean,
): Promise<CopyClipboardResult> {
  return invoke<CopyClipboardResult>("copy_to_clipboard", { text, sensitive });
}

export async function clearClipboardIpc(): Promise<boolean> {
  return invoke<boolean>("clear_clipboard");
}

export async function setClipboardClearTimeout(seconds: number): Promise<void> {
  return invoke<void>("set_clipboard_clear_timeout", { seconds });
}

export async function createGroup(name: string): Promise<string[]> {
  return invoke<string[]>("create_group", { name });
}

export async function renameGroup(oldName: string, newName: string): Promise<string[]> {
  return invoke<string[]>("rename_group", { oldName, newName });
}

export async function deleteGroup(name: string): Promise<string[]> {
  return invoke<string[]>("delete_group", { name });
}

export async function reorderEntries(
  orderedIds: string[],
  movedId: string | null,
  targetGroup: string | null,
): Promise<EntrySummary[]> {
  return invoke<EntrySummary[]>("reorder_entries", {
    orderedIds,
    movedId,
    targetGroup,
  });
}

export async function listEntries(): Promise<EntrySummary[]> {
  return invoke<EntrySummary[]>("list_entries");
}

export async function getEntrySecret(id: string): Promise<EntryDetail> {
  return invoke<EntryDetail>("get_entry_secret", { id });
}

export async function upsertEntry(input: UpsertEntryInput): Promise<EntrySummary> {
  return invoke<EntrySummary>("upsert_entry", { input });
}

export async function deleteEntry(id: string): Promise<void> {
  return invoke<void>("delete_entry", { id });
}

export async function changeMasterPassword(
  currentPassword: string,
  newPassword: string,
): Promise<void> {
  return invoke<void>("change_master_password", { currentPassword, newPassword });
}

export async function generatePassword(
  options: PasswordGenOptions | null = null,
): Promise<string> {
  return invoke<string>("generate_password", { options });
}

export async function onVaultLocked(
  handler: (payload: VaultLockedPayload) => void,
): Promise<UnlistenFn> {
  return listen<VaultLockedPayload>(VAULT_LOCKED_EVENT, (event) => {
    handler(event.payload);
  });
}

export async function onClipboardCleared(
  handler: (payload: ClipboardClearedPayload) => void,
): Promise<UnlistenFn> {
  return listen<ClipboardClearedPayload>(CLIPBOARD_CLEARED_EVENT, (event) => {
    handler(event.payload);
  });
}

function isErrorObject(err: unknown): err is { code?: unknown; message?: unknown } {
  return typeof err === "object" && err !== null;
}

export function parseVaultError(err: unknown): VaultErrorPayload {
  if (isErrorObject(err) && typeof err.code === "string") {
    const code = err.code as VaultErrorCode;
    const rawMessage = typeof err.message === "string" ? err.message : "";
    return {
      code,
      message: friendlyErrorMessage(code, rawMessage),
    };
  }

  if (typeof err === "string" && err.trim().length > 0) {
    return { code: "UNKNOWN", message: err };
  }

  return {
    code: "UNKNOWN",
    message: "An unexpected error occurred.",
  };
}

function friendlyErrorMessage(code: VaultErrorCode, rawMessage: string): string {
  switch (code) {
    case "WRONG_PASSWORD_OR_CORRUPTED":
      return "Incorrect master password or corrupted vault file.";
    case "VAULT_LOCKED":
      return "Vault is locked. Unlock it to continue.";
    case "VAULT_NOT_FOUND":
      return "No vault file found on disk.";
    case "VAULT_ALREADY_EXISTS":
      return "A vault already exists at this location.";
    case "ENTRY_NOT_FOUND":
      return "Entry no longer exists.";
    case "INVALID_FORMAT":
      return "Vault file format is invalid or corrupted.";
    case "UNSUPPORTED_VERSION":
      return "Vault file uses an unsupported format version.";
    case "CRYPTO_ERROR":
      return "A cryptographic error occurred.";
    case "SERIALIZATION_ERROR":
      return "Vault data could not be read or written.";
    case "IO_ERROR":
      return "Unable to read or save the vault file.";
    case "CLIPBOARD_ERROR": {
      const cleaned = rawMessage.replace(/^clipboard error:\s*/i, "").trim();
      return cleaned.length > 0
        ? cleaned.charAt(0).toUpperCase() + cleaned.slice(1) + "."
        : "Clipboard operation failed.";
    }
    case "INVALID_INPUT": {
      const cleaned = rawMessage.replace(/^invalid input:\s*/i, "").trim();
      return cleaned.length > 0
        ? cleaned.charAt(0).toUpperCase() + cleaned.slice(1) + "."
        : "Please check your input.";
    }
    default:
      return "An unexpected error occurred.";
  }
}
