/**
 * Swappable clipboard helper.
 * Stage 4 (m3) replaces this implementation with Rust `wl-copy` + auto-clear IPC.
 */
export async function copyToClipboard(text: string): Promise<boolean> {
  try {
    if (!navigator.clipboard || typeof navigator.clipboard.writeText !== "function") {
      return false;
    }
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
