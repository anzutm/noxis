import { copyToClipboardIpc, parseVaultError } from "../api/vault";

export interface ClipboardCopyOutcome {
  ok: boolean;
  clearedInSecs: number | null;
  error?: string;
}

/**
 * Copy text via the Rust Wayland (`wl-copy`) smart clipboard IPC.
 * Sensitive copies (passwords, notes) arm the backend auto-clear timer.
 */
export async function copyToClipboard(
  text: string,
  sensitive = false,
): Promise<ClipboardCopyOutcome> {
  try {
    const res = await copyToClipboardIpc(text, sensitive);
    return {
      ok: true,
      clearedInSecs: res.cleared_in_secs,
    };
  } catch (err) {
    const parsed = parseVaultError(err);
    return {
      ok: false,
      clearedInSecs: null,
      error: parsed.message,
    };
  }
}
