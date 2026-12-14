import {
  deleteEntry,
  generatePassword,
  getEntrySecret,
  listEntries,
  lockVault,
  parseVaultError,
  upsertEntry,
} from "../../api/vault";
import { copyToClipboard } from "../../lib/clipboard";
import { getTheme, subscribeTheme, toggleTheme } from "../../lib/theme";
import type {
  EntryDetail,
  EntrySummary,
  PasswordGenOptions,
  UpsertEntryInput,
  VaultStatus,
} from "../../types";
import {
  applySecretInputHygiene,
  createPasswordInput,
  createStrengthMeter,
} from "../fields";
import { createIcon } from "../icons";
import { closeAllModals, isModalOpen, showConfirmDialog } from "../modal";
import { showToast } from "../toast";
import { openSettingsModal } from "./settings";

export interface WorkspaceViewOptions {
  initialStatus: VaultStatus;
  onVaultLocked: (reason: "manual" | "auto_lock") => void;
}

export interface WorkspaceViewHandle {
  wipeAndDestroy: () => void;
}

type PaneMode = "idle" | "view" | "create" | "edit";

function formatTimestamp(unixSecs: number): string {
  if (!unixSecs) return "—";
  const date = new Date(unixSecs * 1000);
  return new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  }).format(date);
}

function getMonogram(title: string): string {
  const trimmed = title.trim();
  if (trimmed.length === 0) return "?";
  return Array.from(trimmed)[0].toUpperCase();
}

function normalizeTags(raw: string): string[] {
  const seen = new Set<string>();
  const result: string[] = [];
  for (const part of raw.split(",")) {
    const trimmed = part.trim();
    if (trimmed.length === 0) continue;
    if (!seen.has(trimmed)) {
      seen.add(trimmed);
      result.push(trimmed);
    }
  }
  return result;
}

function isEditableElement(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

export function mountWorkspaceView(
  root: HTMLElement,
  options: WorkspaceViewOptions,
): WorkspaceViewHandle {
  let destroyed = false;
  let autoLockSecs = options.initialStatus.auto_lock_secs;
  let clipboardClearSecs = options.initialStatus.clipboard_clear_secs;
  let closeToTray = options.initialStatus.close_to_tray;

  let entries: EntrySummary[] = [];
  let searchQuery = "";
  let activeTag: string | null = null;
  let selectedId: string | null = null;
  let selectedDetail: EntryDetail | null = null;
  let paneMode: PaneMode = "idle";
  let loadingDetail = false;
  let detailRequestSeq = 0;
  let listRequestSeq = 0;

  let generatorOptions: PasswordGenOptions = {
    length: 20,
    uppercase: true,
    lowercase: true,
    digits: true,
    symbols: true,
    exclude_ambiguous: false,
  };

  // --- Root Layout ---
  const shell = document.createElement("div");
  shell.className = "workspace";

  // --- Top Utility Bar ---
  const topbar = document.createElement("header");
  topbar.className = "topbar";

  const brand = document.createElement("div");
  brand.className = "topbar-brand";
  brand.appendChild(createIcon("lock", 15));
  const brandName = document.createElement("span");
  brandName.textContent = "Noxis";
  brand.appendChild(brandName);

  const searchWrap = document.createElement("div");
  searchWrap.className = "search-wrap";
  searchWrap.appendChild(createIcon("search", 15));

  const searchInput = document.createElement("input");
  searchInput.type = "search";
  searchInput.className = "search-input";
  searchInput.placeholder = "Search entries…";
  searchInput.setAttribute("aria-label", "Search entries");
  applySecretInputHygiene(searchInput);

  const searchShortcut = document.createElement("kbd");
  searchShortcut.className = "kbd-hint";
  searchShortcut.textContent = "Ctrl K";

  const clearSearchBtn = document.createElement("button");
  clearSearchBtn.type = "button";
  clearSearchBtn.className = "search-clear-btn";
  clearSearchBtn.setAttribute("aria-label", "Clear search");
  clearSearchBtn.hidden = true;
  clearSearchBtn.appendChild(createIcon("x", 14));

  searchWrap.append(searchInput, clearSearchBtn, searchShortcut);

  const topbarActions = document.createElement("div");
  topbarActions.className = "topbar-actions";

  const newBtn = document.createElement("button");
  newBtn.type = "button";
  newBtn.className = "btn btn--primary btn--sm";
  newBtn.append(createIcon("plus", 15), document.createTextNode("New"));
  newBtn.title = "New entry (Ctrl+N)";

  const settingsBtn = document.createElement("button");
  settingsBtn.type = "button";
  settingsBtn.className = "icon-btn";
  settingsBtn.setAttribute("aria-label", "Settings");
  settingsBtn.title = "Settings";
  settingsBtn.appendChild(createIcon("settings", 16));

  const themeBtn = document.createElement("button");
  themeBtn.type = "button";
  themeBtn.className = "icon-btn";
  const syncThemeBtn = () => {
    const dark = getTheme() === "dark";
    themeBtn.replaceChildren(createIcon(dark ? "sun" : "moon", 16));
    const label = dark ? "Switch to light mode" : "Switch to dark mode";
    themeBtn.setAttribute("aria-label", label);
    themeBtn.title = label;
  };
  syncThemeBtn();
  const unsubTheme = subscribeTheme(syncThemeBtn);

  const lockBtn = document.createElement("button");
  lockBtn.type = "button";
  lockBtn.className = "btn btn--secondary btn--sm";
  lockBtn.append(createIcon("lock", 14), document.createTextNode("Lock"));
  lockBtn.title = "Lock vault (Ctrl+L)";

  topbarActions.append(newBtn, settingsBtn, themeBtn, lockBtn);
  topbar.append(brand, searchWrap, topbarActions);

  // --- Body (2-Column Master–Detail) ---
  const body = document.createElement("div");
  body.className = "workspace-body";

  const sidebar = document.createElement("aside");
  sidebar.className = "sidebar";

  const tagBar = document.createElement("div");
  tagBar.className = "tag-filter-bar";
  tagBar.hidden = true;

  const listEl = document.createElement("div");
  listEl.className = "entry-list";
  listEl.setAttribute("role", "listbox");
  listEl.setAttribute("aria-label", "Vault entries");

  sidebar.append(tagBar, listEl);

  const detailPane = document.createElement("main");
  detailPane.className = "detail-pane";

  body.append(sidebar, detailPane);
  shell.append(topbar, body);
  root.replaceChildren(shell);

  // --- Helpers ---
  function handlePotentialLockError(err: unknown): string | null {
    const parsed = parseVaultError(err);
    if (parsed.code === "VAULT_LOCKED") {
      options.onVaultLocked("auto_lock");
      return null;
    }
    return parsed.message;
  }

  function getAllTags(): string[] {
    const set = new Set<string>();
    for (const entry of entries) {
      for (const tag of entry.tags) {
        set.add(tag);
      }
    }
    return Array.from(set).sort((a, b) => a.localeCompare(b));
  }

  function getFilteredEntries(): EntrySummary[] {
    const q = searchQuery.trim().toLowerCase();
    return entries.filter((entry) => {
      if (activeTag && !entry.tags.includes(activeTag)) {
        return false;
      }
      if (q.length === 0) return true;
      return (
        entry.title.toLowerCase().includes(q) ||
        entry.username.toLowerCase().includes(q) ||
        (entry.url?.toLowerCase().includes(q) ?? false) ||
        entry.tags.some((t) => t.toLowerCase().includes(q))
      );
    });
  }

  function wipeDetailPaneInputs(): void {
    for (const field of detailPane.querySelectorAll("input, textarea")) {
      (field as HTMLInputElement | HTMLTextAreaElement).value = "";
    }
    for (const preview of detailPane.querySelectorAll(".generator-preview")) {
      preview.textContent = "";
    }
  }

  async function copyFieldValue(
    value: string,
    label: string,
    sensitive: boolean,
    btn?: HTMLButtonElement,
  ): Promise<void> {
    const res = await copyToClipboard(value, sensitive);
    if (destroyed) return;
    if (!res.ok) {
      showToast(res.error ?? `Unable to copy ${label.toLowerCase()} to clipboard`, "error");
      return;
    }
    const toastMsg =
      sensitive && res.clearedInSecs !== null
        ? `${label} copied · clears in ${res.clearedInSecs}s`
        : `${label} copied`;
    showToast(toastMsg, "success");
    if (btn) {
      btn.replaceChildren(createIcon("check", 15));
      btn.classList.add("is-copied");
      window.setTimeout(() => {
        if (!destroyed && btn.isConnected) {
          btn.replaceChildren(createIcon("copy", 15));
          btn.classList.remove("is-copied");
        }
      }, 1400);
    }
  }

  // --- Render Sidebar ---
  function renderTagBar(): void {
    const allTags = getAllTags();
    if (activeTag && !allTags.includes(activeTag)) {
      activeTag = null;
    }
    if (allTags.length === 0) {
      tagBar.hidden = true;
      tagBar.replaceChildren();
      return;
    }

    tagBar.hidden = false;
    const frag = document.createDocumentFragment();

    const makeChip = (label: string, tagValue: string | null) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "tag-filter-chip";
      if (activeTag === tagValue) btn.classList.add("is-active");
      btn.textContent = label;
      btn.addEventListener("click", () => {
        activeTag = tagValue;
        renderTagBar();
        renderList();
      });
      return btn;
    };

    frag.appendChild(makeChip("All", null));
    for (const tag of allTags) {
      frag.appendChild(makeChip(tag, tag));
    }
    tagBar.replaceChildren(frag);
  }

  function renderList(): void {
    const filtered = getFilteredEntries();
    const frag = document.createDocumentFragment();

    if (entries.length === 0) {
      const empty = document.createElement("div");
      empty.className = "list-empty";

      const p = document.createElement("p");
      p.textContent = "No entries yet";

      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn btn--secondary btn--sm";
      btn.append(createIcon("plus", 14), document.createTextNode("New Entry"));
      btn.addEventListener("click", () => openCreateMode());

      empty.append(p, btn);
      listEl.replaceChildren(empty);
      return;
    }

    if (filtered.length === 0) {
      const empty = document.createElement("div");
      empty.className = "list-empty";
      const p = document.createElement("p");
      p.textContent = "No matching entries";
      empty.appendChild(p);
      listEl.replaceChildren(empty);
      return;
    }

    for (const entry of filtered) {
      const row = document.createElement("button");
      row.type = "button";
      row.className = "entry-row";
      row.setAttribute("role", "option");
      const isActive = entry.id === selectedId && paneMode !== "create";
      row.classList.toggle("is-active", isActive);
      row.setAttribute("aria-selected", String(isActive));
      row.dataset.entryId = entry.id;

      const badge = document.createElement("span");
      badge.className = "entry-monogram";
      badge.textContent = getMonogram(entry.title);

      const meta = document.createElement("div");
      meta.className = "entry-meta";

      const titleEl = document.createElement("div");
      titleEl.className = "entry-title";
      titleEl.textContent = entry.title;

      const subEl = document.createElement("div");
      subEl.className = "entry-username";
      subEl.textContent = entry.username || entry.url || "No username";

      meta.append(titleEl, subEl);

      if (entry.tags.length > 0) {
        const tagsRow = document.createElement("div");
        tagsRow.className = "entry-tags";
        const visibleTags = entry.tags.slice(0, 2);
        for (const tag of visibleTags) {
          const chip = document.createElement("span");
          chip.className = "chip";
          chip.textContent = tag;
          tagsRow.appendChild(chip);
        }
        if (entry.tags.length > 2) {
          const more = document.createElement("span");
          more.className = "chip chip--muted";
          more.textContent = `+${entry.tags.length - 2}`;
          tagsRow.appendChild(more);
        }
        meta.appendChild(tagsRow);
      }

      row.append(badge, meta);
      row.addEventListener("click", () => {
        void selectEntry(entry.id);
      });
      frag.appendChild(row);
    }

    listEl.replaceChildren(frag);
  }

  // --- Detail Pane Rendering ---
  function renderIdlePane(): void {
    wipeDetailPaneInputs();
    const wrap = document.createElement("div");
    wrap.className = "detail-empty";

    const glyph = document.createElement("div");
    glyph.className = "detail-empty-mark";
    glyph.appendChild(createIcon("key", 20));

    const heading = document.createElement("p");
    heading.className = "detail-empty-title";
    heading.textContent =
      entries.length === 0 ? "Your vault is empty" : "Select an entry to inspect";

    const shortcuts = document.createElement("div");
    shortcuts.className = "shortcut-list";

    const addHint = (keys: string, label: string) => {
      const item = document.createElement("div");
      item.className = "shortcut-item";
      const kbd = document.createElement("kbd");
      kbd.textContent = keys;
      const span = document.createElement("span");
      span.textContent = label;
      item.append(kbd, span);
      shortcuts.appendChild(item);
    };

    addHint("Ctrl+N", "New entry");
    addHint("Ctrl+K", "Search");
    addHint("Ctrl+L", "Lock vault");

    wrap.append(glyph, heading, shortcuts);
    detailPane.replaceChildren(wrap);
  }

  function renderViewPane(): void {
    wipeDetailPaneInputs();
    if (loadingDetail) {
      const loading = document.createElement("div");
      loading.className = "detail-empty";
      const p = document.createElement("p");
      p.className = "detail-empty-title";
      p.textContent = "Loading entry…";
      loading.appendChild(p);
      detailPane.replaceChildren(loading);
      return;
    }

    if (!selectedDetail) {
      renderIdlePane();
      return;
    }

    const detail = selectedDetail;
    const container = document.createElement("div");
    container.className = "detail-content";

    // Header
    const header = document.createElement("div");
    header.className = "detail-header";

    const headerLeft = document.createElement("div");
    headerLeft.className = "detail-header-left";

    const monogram = document.createElement("div");
    monogram.className = "detail-monogram";
    monogram.textContent = getMonogram(detail.title);

    const titleBlock = document.createElement("div");
    titleBlock.className = "detail-title-block";

    const titleEl = document.createElement("h2");
    titleEl.className = "detail-title";
    titleEl.textContent = detail.title;
    titleBlock.appendChild(titleEl);

    if (detail.tags.length > 0) {
      const tagRow = document.createElement("div");
      tagRow.className = "detail-tags";
      for (const tag of detail.tags) {
        const chip = document.createElement("span");
        chip.className = "chip";
        chip.textContent = tag;
        tagRow.appendChild(chip);
      }
      titleBlock.appendChild(tagRow);
    }

    headerLeft.append(monogram, titleBlock);

    const headerActions = document.createElement("div");
    headerActions.className = "detail-actions";

    const editBtn = document.createElement("button");
    editBtn.type = "button";
    editBtn.className = "btn btn--secondary btn--sm";
    editBtn.append(createIcon("edit", 14), document.createTextNode("Edit"));
    editBtn.addEventListener("click", () => openEditMode(detail));

    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.className = "btn btn--danger-ghost btn--sm";
    delBtn.append(createIcon("trash", 14), document.createTextNode("Delete"));
    delBtn.addEventListener("click", () => {
      void handleDelete(detail);
    });

    headerActions.append(editBtn, delBtn);
    header.append(headerLeft, headerActions);

    // Fields card
    const card = document.createElement("div");
    card.className = "detail-card";

    // Username row
    card.appendChild(
      createDetailRow({
        label: "Username",
        value: detail.username || "—",
        muted: !detail.username,
        copyValue: detail.username || null,
        copyLabel: "Username",
      }),
    );

    // Password row (masked by default)
    let revealed = false;
    const pwRow = document.createElement("div");
    pwRow.className = "detail-row";

    const pwBody = document.createElement("div");
    pwBody.className = "detail-row-body";

    const pwLabel = document.createElement("div");
    pwLabel.className = "detail-row-label";
    pwLabel.textContent = "Password";

    const pwValue = document.createElement("div");
    pwValue.className = "detail-row-value detail-row-value--mono";
    pwValue.textContent = detail.password ? "••••••••••••" : "—";
    if (!detail.password) pwValue.classList.add("is-muted");

    pwBody.append(pwLabel, pwValue);

    const pwActions = document.createElement("div");
    pwActions.className = "detail-row-actions";

    if (detail.password) {
      const revealBtn = document.createElement("button");
      revealBtn.type = "button";
      revealBtn.className = "icon-btn";
      revealBtn.setAttribute("aria-label", "Reveal password");
      revealBtn.title = "Reveal password";
      revealBtn.appendChild(createIcon("eye", 15));
      revealBtn.addEventListener("click", () => {
        revealed = !revealed;
        pwValue.textContent = revealed ? detail.password : "••••••••••••";
        revealBtn.replaceChildren(createIcon(revealed ? "eyeOff" : "eye", 15));
        const label = revealed ? "Hide password" : "Reveal password";
        revealBtn.setAttribute("aria-label", label);
        revealBtn.title = label;
      });

      const copyPwBtn = document.createElement("button");
      copyPwBtn.type = "button";
      copyPwBtn.className = "icon-btn";
      copyPwBtn.setAttribute("aria-label", "Copy password");
      copyPwBtn.title = "Copy password";
      copyPwBtn.appendChild(createIcon("copy", 15));
      copyPwBtn.addEventListener("click", () => {
        void copyFieldValue(detail.password, "Password", true, copyPwBtn);
      });

      pwActions.append(revealBtn, copyPwBtn);
    }

    pwRow.append(pwBody, pwActions);
    card.appendChild(pwRow);

    // URL row (optional)
    if (detail.url) {
      card.appendChild(
        createDetailRow({
          label: "Website",
          value: detail.url,
          muted: false,
          copyValue: detail.url,
          copyLabel: "URL",
        }),
      );
    }

    // Notes section (optional)
    let notesCard: HTMLElement | null = null;
    if (detail.notes) {
      notesCard = document.createElement("div");
      notesCard.className = "detail-card detail-notes-card";

      const notesHeader = document.createElement("div");
      notesHeader.className = "detail-notes-header";

      const notesLabel = document.createElement("span");
      notesLabel.className = "detail-row-label";
      notesLabel.textContent = "Notes";

      const copyNotesBtn = document.createElement("button");
      copyNotesBtn.type = "button";
      copyNotesBtn.className = "icon-btn";
      copyNotesBtn.setAttribute("aria-label", "Copy notes");
      copyNotesBtn.title = "Copy notes";
      copyNotesBtn.appendChild(createIcon("copy", 15));
      copyNotesBtn.addEventListener("click", () => {
        if (detail.notes) {
          void copyFieldValue(detail.notes, "Notes", true, copyNotesBtn);
        }
      });

      notesHeader.append(notesLabel, copyNotesBtn);

      const notesPre = document.createElement("pre");
      notesPre.className = "detail-notes-body";
      notesPre.textContent = detail.notes;

      notesCard.append(notesHeader, notesPre);
    }

    // Timestamps footer
    const timestamps = document.createElement("div");
    timestamps.className = "detail-timestamps";

    const createdEl = document.createElement("span");
    createdEl.textContent = `Created ${formatTimestamp(detail.created_at)}`;

    const updatedEl = document.createElement("span");
    updatedEl.textContent = `Updated ${formatTimestamp(detail.updated_at)}`;

    timestamps.append(createdEl, updatedEl);

    container.append(header, card);
    if (notesCard) container.appendChild(notesCard);
    container.appendChild(timestamps);

    detailPane.replaceChildren(container);
  }

  function createDetailRow(cfg: {
    label: string;
    value: string;
    muted: boolean;
    copyValue: string | null;
    copyLabel: string;
  }): HTMLElement {
    const row = document.createElement("div");
    row.className = "detail-row";

    const body = document.createElement("div");
    body.className = "detail-row-body";

    const labelEl = document.createElement("div");
    labelEl.className = "detail-row-label";
    labelEl.textContent = cfg.label;

    const valEl = document.createElement("div");
    valEl.className = "detail-row-value";
    if (cfg.muted) valEl.classList.add("is-muted");
    valEl.textContent = cfg.value;

    body.append(labelEl, valEl);

    const actions = document.createElement("div");
    actions.className = "detail-row-actions";

    if (cfg.copyValue) {
      const copyVal = cfg.copyValue;
      const copyBtn = document.createElement("button");
      copyBtn.type = "button";
      copyBtn.className = "icon-btn";
      copyBtn.setAttribute("aria-label", `Copy ${cfg.copyLabel.toLowerCase()}`);
      copyBtn.title = `Copy ${cfg.copyLabel.toLowerCase()}`;
      copyBtn.appendChild(createIcon("copy", 15));
      copyBtn.addEventListener("click", () => {
        void copyFieldValue(copyVal, cfg.copyLabel, false, copyBtn);
      });
      actions.appendChild(copyBtn);
    }

    row.append(body, actions);
    return row;
  }

  function renderEditorPane(initial: EntryDetail | null): void {
    wipeDetailPaneInputs();
    const isEdit = initial !== null;

    const container = document.createElement("div");
    container.className = "detail-content";

    const header = document.createElement("div");
    header.className = "detail-header";
    const heading = document.createElement("h2");
    heading.className = "detail-title";
    heading.textContent = isEdit ? "Edit Entry" : "New Entry";
    header.appendChild(heading);

    const form = document.createElement("form");
    form.className = "editor-form";
    form.noValidate = true;

    const errorBanner = document.createElement("div");
    errorBanner.className = "banner banner--danger";
    errorBanner.setAttribute("role", "alert");
    errorBanner.hidden = true;

    const setError = (msg: string | null) => {
      errorBanner.hidden = !msg;
      errorBanner.textContent = msg ?? "";
    };

    // Title
    const titleInput = document.createElement("input");
    titleInput.id = "entry-title";
    titleInput.type = "text";
    titleInput.className = "input";
    titleInput.placeholder = "e.g., GitHub";
    titleInput.value = initial?.title ?? "";
    applySecretInputHygiene(titleInput);
    titleInput.addEventListener("input", () => setError(null));

    // Username
    const usernameInput = document.createElement("input");
    usernameInput.id = "entry-username";
    usernameInput.type = "text";
    usernameInput.className = "input";
    usernameInput.placeholder = "e.g., alice@example.com";
    usernameInput.value = initial?.username ?? "";
    applySecretInputHygiene(usernameInput);

    // Password + strength + generator toggle
    const strengthMeter = createStrengthMeter();
    const pwField = createPasswordInput({
      id: "entry-password",
      placeholder: "Password",
      onInput: (val) => strengthMeter.update(val),
    });
    pwField.input.value = initial?.password ?? "";
    strengthMeter.update(pwField.input.value);

    const pwHeaderRow = document.createElement("div");
    pwHeaderRow.className = "field-label-row";
    const pwLabel = document.createElement("label");
    pwLabel.className = "field-label";
    pwLabel.htmlFor = "entry-password";
    pwLabel.textContent = "Password";

    const genToggleBtn = document.createElement("button");
    genToggleBtn.type = "button";
    genToggleBtn.className = "link-btn";
    genToggleBtn.append(createIcon("sliders", 13), document.createTextNode("Generate"));

    pwHeaderRow.append(pwLabel, genToggleBtn);

    // Inline collapsible generator panel
    const genPanel = document.createElement("div");
    genPanel.className = "generator-panel";
    genPanel.hidden = true;

    const genPreviewRow = document.createElement("div");
    genPreviewRow.className = "generator-preview-row";

    const genPreview = document.createElement("code");
    genPreview.className = "generator-preview";
    genPreview.textContent = "";

    const genRefreshBtn = document.createElement("button");
    genRefreshBtn.type = "button";
    genRefreshBtn.className = "icon-btn";
    genRefreshBtn.setAttribute("aria-label", "Regenerate password");
    genRefreshBtn.title = "Regenerate";
    genRefreshBtn.appendChild(createIcon("refresh", 14));

    const genApplyBtn = document.createElement("button");
    genApplyBtn.type = "button";
    genApplyBtn.className = "btn btn--primary btn--xs";
    genApplyBtn.textContent = "Use";

    genPreviewRow.append(genPreview, genRefreshBtn, genApplyBtn);

    const sliderRow = document.createElement("div");
    sliderRow.className = "generator-slider-row";

    const sliderLabel = document.createElement("label");
    sliderLabel.className = "generator-label";
    sliderLabel.htmlFor = "gen-length";
    sliderLabel.textContent = "Length";

    const slider = document.createElement("input");
    slider.id = "gen-length";
    slider.type = "range";
    slider.className = "range-slider";
    slider.min = "8";
    slider.max = "64";
    slider.value = String(Math.min(64, Math.max(8, generatorOptions.length)));

    const sliderVal = document.createElement("span");
    sliderVal.className = "generator-length-val";
    sliderVal.textContent = slider.value;

    sliderRow.append(sliderLabel, slider, sliderVal);

    const togglesGrid = document.createElement("div");
    togglesGrid.className = "generator-toggles";

    let genReqSeq = 0;
    let currentPreview = "";

    const runGenerator = async () => {
      const seq = ++genReqSeq;
      if (!currentPreview) {
        genPreview.textContent = "Generating…";
        genPreview.classList.add("is-loading");
      }
      try {
        const pw = await generatePassword({ ...generatorOptions });
        if (destroyed || seq !== genReqSeq || !genPanel.isConnected || genPanel.hidden) return;
        currentPreview = pw;
        genPreview.classList.remove("is-loading");
        genPreview.textContent = pw;
      } catch (err) {
        if (destroyed || seq !== genReqSeq) return;
        genPreview.classList.remove("is-loading");
        if (!currentPreview) {
          genPreview.textContent = "";
        }
        const msg = handlePotentialLockError(err);
        if (msg) showToast(msg, "error");
      }
    };

    const charsetCheckboxes: HTMLInputElement[] = [];

    const makeToggle = (
      label: string,
      key: keyof Omit<PasswordGenOptions, "length">,
      isCharset: boolean,
    ) => {
      const lbl = document.createElement("label");
      lbl.className = "toggle-chip";
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = generatorOptions[key];
      if (isCharset) charsetCheckboxes.push(cb);

      cb.addEventListener("change", () => {
        if (isCharset && !cb.checked) {
          const remaining = charsetCheckboxes.filter((c) => c.checked).length;
          if (remaining === 0) {
            cb.checked = true;
            showToast("Keep at least one character set enabled", "info");
            return;
          }
        }
        generatorOptions = { ...generatorOptions, [key]: cb.checked };
        void runGenerator();
      });

      const span = document.createElement("span");
      span.textContent = label;
      lbl.append(cb, span);
      return lbl;
    };

    togglesGrid.append(
      makeToggle("A–Z", "uppercase", true),
      makeToggle("a–z", "lowercase", true),
      makeToggle("0–9", "digits", true),
      makeToggle("!@#", "symbols", true),
      makeToggle("No ambiguous", "exclude_ambiguous", false),
    );

    slider.addEventListener("input", () => {
      const len = Number(slider.value);
      sliderVal.textContent = String(len);
      generatorOptions = { ...generatorOptions, length: len };
      void runGenerator();
    });

    genRefreshBtn.addEventListener("click", () => {
      void runGenerator();
    });

    genApplyBtn.addEventListener("click", () => {
      if (!currentPreview) return;
      pwField.input.value = currentPreview;
      strengthMeter.update(currentPreview);
      pwField.setVisible(true);
      genPanel.hidden = true;
      genPreview.textContent = "";
      currentPreview = "";
      showToast("Generated password applied", "success");
    });

    genToggleBtn.addEventListener("click", () => {
      const opening = genPanel.hidden;
      genPanel.hidden = !opening;
      genToggleBtn.setAttribute("aria-expanded", String(opening));
      if (opening) {
        void runGenerator();
      } else {
        genReqSeq += 1;
        genPreview.textContent = "";
        currentPreview = "";
      }
    });

    genPanel.append(genPreviewRow, sliderRow, togglesGrid);

    const pwGroup = document.createElement("div");
    pwGroup.className = "field";
    pwGroup.append(pwHeaderRow, pwField.wrapper, strengthMeter.element, genPanel);

    // URL
    const urlInput = document.createElement("input");
    urlInput.id = "entry-url";
    urlInput.type = "text";
    urlInput.className = "input";
    urlInput.placeholder = "https://example.com";
    urlInput.value = initial?.url ?? "";
    applySecretInputHygiene(urlInput);

    // Tags
    const tagsInput = document.createElement("input");
    tagsInput.id = "entry-tags";
    tagsInput.type = "text";
    tagsInput.className = "input";
    tagsInput.placeholder = "work, dev, finance (comma-separated)";
    tagsInput.value = initial ? initial.tags.join(", ") : "";
    applySecretInputHygiene(tagsInput);

    // Notes
    const notesInput = document.createElement("textarea");
    notesInput.id = "entry-notes";
    notesInput.className = "textarea";
    notesInput.rows = 4;
    notesInput.placeholder = "Optional recovery codes or notes…";
    notesInput.value = initial?.notes ?? "";
    applySecretInputHygiene(notesInput);

    const wrapField = (labelText: string, forId: string, inputEl: HTMLElement) => {
      const field = document.createElement("div");
      field.className = "field";
      const label = document.createElement("label");
      label.className = "field-label";
      label.htmlFor = forId;
      label.textContent = labelText;
      field.append(label, inputEl);
      return field;
    };

    // Actions
    const actions = document.createElement("div");
    actions.className = "editor-actions";

    const cancelBtn = document.createElement("button");
    cancelBtn.type = "button";
    cancelBtn.className = "btn btn--secondary";
    cancelBtn.textContent = "Cancel";
    cancelBtn.addEventListener("click", () => {
      currentPreview = "";
      if (isEdit && selectedDetail) {
        paneMode = "view";
        renderList();
        renderViewPane();
      } else if (selectedId) {
        void selectEntry(selectedId);
      } else {
        paneMode = "idle";
        renderList();
        renderIdlePane();
      }
    });

    const saveBtn = document.createElement("button");
    saveBtn.type = "submit";
    saveBtn.className = "btn btn--primary";
    saveBtn.textContent = isEdit ? "Save Changes" : "Save Entry";

    actions.append(cancelBtn, saveBtn);

    form.append(
      wrapField("Title", "entry-title", titleInput),
      wrapField("Username", "entry-username", usernameInput),
      pwGroup,
      wrapField("Website URL", "entry-url", urlInput),
      wrapField("Tags", "entry-tags", tagsInput),
      wrapField("Notes", "entry-notes", notesInput),
      errorBanner,
      actions,
    );

    let saving = false;

    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      if (saving || destroyed) return;

      const trimmedTitle = titleInput.value.trim();
      if (trimmedTitle.length === 0) {
        setError("Entry title cannot be empty.");
        titleInput.focus();
        return;
      }

      const trimmedUrl = urlInput.value.trim();
      const rawNotes = notesInput.value;
      const normalizedInput: UpsertEntryInput = {
        id: initial ? initial.id : null,
        title: trimmedTitle,
        username: usernameInput.value.trim(),
        password: pwField.input.value,
        url: trimmedUrl.length > 0 ? trimmedUrl : null,
        notes: rawNotes.trim().length > 0 ? rawNotes : null,
        tags: normalizeTags(tagsInput.value),
      };

      saving = true;
      saveBtn.disabled = true;
      cancelBtn.disabled = true;
      saveBtn.textContent = "Saving…";
      setError(null);

      try {
        const savedSummary = await upsertEntry(normalizedInput);
        if (destroyed) return;
        currentPreview = "";
        showToast(isEdit ? "Entry updated" : "Entry saved", "success");
        await refreshEntries(savedSummary.id);
      } catch (err) {
        if (destroyed) return;
        const msg = handlePotentialLockError(err);
        if (msg) {
          setError(msg);
          saving = false;
          saveBtn.disabled = false;
          cancelBtn.disabled = false;
          saveBtn.textContent = isEdit ? "Save Changes" : "Save Entry";
        }
      }
    });

    container.append(header, form);
    detailPane.replaceChildren(container);

    window.requestAnimationFrame(() => {
      if (!destroyed) titleInput.focus();
    });
  }

  // --- Actions ---
  async function refreshEntries(selectIdAfter?: string | null): Promise<void> {
    const seq = ++listRequestSeq;
    try {
      const next = await listEntries();
      if (destroyed || seq !== listRequestSeq) return;
      entries = next;
      renderTagBar();

      if (selectIdAfter !== undefined) {
        if (selectIdAfter) {
          await selectEntry(selectIdAfter);
        } else {
          selectedId = null;
          selectedDetail = null;
          paneMode = "idle";
          renderList();
          renderIdlePane();
        }
      } else {
        renderList();
        if (paneMode === "idle") {
          renderIdlePane();
        }
      }
    } catch (err) {
      if (destroyed || seq !== listRequestSeq) return;
      const msg = handlePotentialLockError(err);
      if (msg) showToast(msg, "error");
    }
  }

  async function selectEntry(id: string): Promise<void> {
    const seq = ++detailRequestSeq;
    selectedId = id;
    selectedDetail = null;
    paneMode = "view";
    loadingDetail = true;
    renderList();
    renderViewPane();

    try {
      const detail = await getEntrySecret(id);
      if (destroyed || seq !== detailRequestSeq) return;
      selectedDetail = detail;
      loadingDetail = false;
      renderViewPane();
    } catch (err) {
      if (destroyed || seq !== detailRequestSeq) return;
      loadingDetail = false;
      const msg = handlePotentialLockError(err);
      if (msg) {
        showToast(msg, "error");
        paneMode = "idle";
        selectedId = null;
        renderList();
        renderIdlePane();
      }
    }
  }

  function openCreateMode(): void {
    detailRequestSeq += 1;
    selectedDetail = null;
    paneMode = "create";
    renderList();
    renderEditorPane(null);
  }

  function openEditMode(detail: EntryDetail): void {
    detailRequestSeq += 1;
    paneMode = "edit";
    renderList();
    renderEditorPane(detail);
  }

  async function handleDelete(detail: EntryDetail): Promise<void> {
    const confirmed = await showConfirmDialog({
      title: "Delete Entry",
      message: `Delete "${detail.title}"? This action cannot be undone.`,
      confirmLabel: "Delete",
      danger: true,
    });
    if (!confirmed || destroyed) return;

    try {
      await deleteEntry(detail.id);
      if (destroyed) return;
      showToast("Entry deleted", "success");
      await refreshEntries(null);
    } catch (err) {
      if (destroyed) return;
      const msg = handlePotentialLockError(err);
      if (msg) showToast(msg, "error");
    }
  }

  async function triggerManualLock(): Promise<void> {
    if (destroyed) return;
    try {
      await lockVault();
    } catch {
      // Fall through to local lock handler regardless.
    }
    if (!destroyed) {
      options.onVaultLocked("manual");
    }
  }

  // --- Event Listeners ---
  searchInput.addEventListener("input", () => {
    searchQuery = searchInput.value;
    clearSearchBtn.hidden = searchQuery.length === 0;
    searchShortcut.hidden = searchQuery.length > 0;
    renderList();
  });

  clearSearchBtn.addEventListener("click", () => {
    searchInput.value = "";
    searchQuery = "";
    clearSearchBtn.hidden = true;
    searchShortcut.hidden = false;
    renderList();
    searchInput.focus();
  });

  newBtn.addEventListener("click", () => openCreateMode());
  themeBtn.addEventListener("click", () => toggleTheme());
  lockBtn.addEventListener("click", () => {
    void triggerManualLock();
  });
  settingsBtn.addEventListener("click", () => {
    openSettingsModal({
      autoLockSecs,
      clipboardClearSecs,
      closeToTray,
      onAutoLockChanged: (secs) => {
        autoLockSecs = secs;
      },
      onClipboardClearChanged: (secs) => {
        clipboardClearSecs = secs;
      },
      onCloseToTrayChanged: (enabled) => {
        closeToTray = enabled;
      },
      onVaultLocked: () => options.onVaultLocked("auto_lock"),
    });
  });

  const onKeyDown = (e: KeyboardEvent) => {
    if (destroyed) return;

    const mod = e.ctrlKey || e.metaKey;

    if (mod && e.key.toLowerCase() === "k") {
      e.preventDefault();
      if (!isModalOpen()) {
        searchInput.focus();
        searchInput.select();
      }
      return;
    }

    if (mod && e.key.toLowerCase() === "n") {
      e.preventDefault();
      if (!isModalOpen()) {
        openCreateMode();
      }
      return;
    }

    if (mod && e.key.toLowerCase() === "l") {
      e.preventDefault();
      void triggerManualLock();
      return;
    }

    if (isModalOpen() || isEditableElement(e.target)) {
      return;
    }

    if (e.key === "/") {
      e.preventDefault();
      searchInput.focus();
      searchInput.select();
      return;
    }

    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const filtered = getFilteredEntries();
      if (filtered.length === 0) return;
      e.preventDefault();
      const idx = filtered.findIndex((item) => item.id === selectedId);
      const nextIdx =
        e.key === "ArrowDown"
          ? idx < 0
            ? 0
            : Math.min(filtered.length - 1, idx + 1)
          : idx <= 0
            ? 0
            : idx - 1;
      const nextEntry = filtered[nextIdx];
      if (nextEntry && nextEntry.id !== selectedId) {
        void selectEntry(nextEntry.id);
        const rowEl = listEl.querySelector<HTMLElement>(`[data-entry-id="${CSS.escape(nextEntry.id)}"]`);
        rowEl?.scrollIntoView({ block: "nearest" });
      }
    }
  };

  window.addEventListener("keydown", onKeyDown);

  // Initial load.
  renderIdlePane();
  void refreshEntries();

  return {
    wipeAndDestroy: () => {
      if (destroyed) return;
      destroyed = true;
      detailRequestSeq += 1;
      listRequestSeq += 1;

      window.removeEventListener("keydown", onKeyDown);
      unsubTheme();
      closeAllModals();

      entries = [];
      selectedId = null;
      selectedDetail = null;
      searchQuery = "";
      activeTag = null;

      for (const field of root.querySelectorAll("input, textarea")) {
        (field as HTMLInputElement | HTMLTextAreaElement).value = "";
      }
      root.replaceChildren();
    },
  };
}
