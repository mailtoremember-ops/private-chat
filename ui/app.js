"use strict";

// The UI only displays. Encryption and file access happen in Rust.
const { invoke } = window.__TAURI__.tauri;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);

const ICONS = {
  reply: "M9 14 4 9l5-5 M4 9h10a6 6 0 0 1 6 6v4",
  edit: "M12 20h9 M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z",
  delete: "M3 6h18 M8 6V4h8v2 M19 6l-1 14H6L5 6 M10 11v5 M14 11v5",
};

// Order matters: the file stores the index. Keep COLOR_COUNT in Rust in step.
const COLORS = [
  { label: "כחול", main: "#1F4E79", bubble: "#DCE8F5" },
  { label: "כתום", main: "#9C4A1A", bubble: "#F8E3D3" },
  { label: "ירוק", main: "#2E6B3A", bubble: "#DDEFDF" },
  { label: "סגול", main: "#5B3A8C", bubble: "#EAE2F6" },
  { label: "בורדו", main: "#8C2D3F", bubble: "#F6DEE2" },
  { label: "טורקיז", main: "#12666B", bubble: "#D8EEEF" },
  { label: "חום", main: "#6B4F2A", bubble: "#EFE6D8" },
  { label: "אפור", main: "#44505C", bubble: "#E3E7EB" },
];

let chat = null; // { names, colors, messages }
let pickedColors = [0, 1]; // selection inside the settings window
let writer = 0;
let replyTo = null;
let editing = null;
let busy = false;

function show(screen) {
  for (const id of ["setup", "login", "blocked", "chat"]) {
    $(id).hidden = id !== screen;
  }
}

// Reloading the page throws away everything the webview holds in memory.
function toLockScreen() {
  window.location.reload();
}

async function lockChat() {
  try {
    await invoke("lock");
  } finally {
    toLockScreen();
  }
}

async function call(command, args) {
  try {
    return await invoke(command, args);
  } catch (error) {
    if (error === "LOCKED") toLockScreen();
    throw error;
  }
}

// ---------- Entry screens ----------

function submitGate(form, action) {
  const errorBox = form.querySelector(".error");
  const button = form.querySelector('button[type="submit"]');
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    errorBox.textContent = "";
    button.disabled = true;
    const label = button.textContent;
    button.textContent = "רגע…";
    try {
      openChat(await action());
      form.reset();
    } catch (error) {
      errorBox.textContent = String(error);
    } finally {
      button.disabled = false;
      button.textContent = label;
    }
  });
}

submitGate($("setup-form"), () => {
  const password = $("new-password").value;
  if (password !== $("confirm-password").value) {
    return Promise.reject("הסיסמאות אינן זהות");
  }
  return call("create_vault", {
    password,
    names: [$("name-0").value, $("name-1").value],
  });
});

submitGate($("login-form"), () => call("unlock", { password: $("password").value }));

// ---------- Chat screen ----------

function openChat(view) {
  chat = view;
  show("chat");
  applyProfile();
  setWriter(0);
  render(true);
  $("text").focus();
}

function applyProfile() {
  chat.colors.forEach((index, sender) => {
    const style = document.documentElement.style;
    style.setProperty(`--color-${sender}`, COLORS[index].main);
    style.setProperty(`--bubble-${sender}`, COLORS[index].bubble);
  });
  document.querySelectorAll(".writer").forEach((button) => {
    button.textContent = chat.names[Number(button.dataset.sender)];
  });
}

function setWriter(sender) {
  writer = sender;
  document.querySelectorAll(".writer").forEach((button) => {
    button.setAttribute("aria-pressed", String(Number(button.dataset.sender) === sender));
  });
  updateContext();
}

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function iconButton(kind, label, onClick) {
  const button = element("button", "icon");
  button.type = "button";
  button.title = label;
  button.setAttribute("aria-label", label);
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  const attributes = {
    viewBox: "0 0 24 24", fill: "none", stroke: "currentColor",
    "stroke-width": "2", "stroke-linecap": "round", "stroke-linejoin": "round",
  };
  for (const [name, value] of Object.entries(attributes)) svg.setAttribute(name, value);
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", ICONS[kind]);
  svg.append(path);
  button.append(svg);
  button.addEventListener("click", onClick);
  return button;
}

function quoteFor(message) {
  const original = chat.messages.find((m) => m.id === message.replyTo);
  if (!original) return element("div", "quote gone", "ההודעה המקורית נמחקה");
  const quote = element("button", `quote of-${original.sender}`,
    `${chat.names[original.sender]}: ${original.text}`);
  quote.type = "button";
  quote.addEventListener("click", () => {
    const target = document.querySelector(`[data-id="${original.id}"]`);
    target.scrollIntoView({ block: "center", behavior: "smooth" });
    target.classList.add("flash");
    setTimeout(() => target.classList.remove("flash"), 1200);
  });
  return quote;
}

function render(scrollToEnd) {
  const list = $("messages");
  const previousScroll = list.scrollTop;
  list.replaceChildren();

  if (chat.messages.length === 0) {
    list.append(element("p", "empty", "עדיין אין הודעות"));
  }

  for (const message of chat.messages) {
    const item = element("article", `message sender-${message.sender}`);
    item.dataset.id = message.id;

    const bubble = element("div", "bubble");
    if (message.replyTo !== null) bubble.append(quoteFor(message));
    const text = element("div", "text", message.text);
    text.dir = "auto";

    // The action icons float beside the bubble and appear on hover/focus.
    const meta = element("div", "meta");
    meta.append(
      iconButton("reply", "תגובה", () => startReply(message)),
      iconButton("edit", "עריכה", () => startEdit(message)),
      iconButton("delete", "מחיקה", () => askDelete(message.id)),
    );

    bubble.append(text);
    if (message.edited) bubble.append(element("div", "edited", "נערך"));
    bubble.append(meta);
    item.append(element("div", "name", chat.names[message.sender]), bubble);
    list.append(item);
  }

  list.scrollTop = scrollToEnd ? list.scrollHeight : previousScroll;
}

function updateContext() {
  if (!chat) return;
  // While editing, the colors follow the author of the edited message.
  const edited = chat.messages.find((m) => m.id === editing);
  document.body.dataset.writer = String(edited ? edited.sender : writer);
  const saving = editing !== null;
  $("text").placeholder = saving
    ? "ערכו את ההודעה…"
    : `כתבו הודעה בשם ${chat.names[writer]}…`;
  const sendLabel = saving ? "שמור" : "שלח";
  $("send").setAttribute("aria-label", sendLabel);
  $("send").title = `${sendLabel} (Ctrl+Enter)`;
  $("send").querySelector(".icon-send").toggleAttribute("hidden", saving);
  $("send").querySelector(".icon-save").toggleAttribute("hidden", !saving);

  const id = editing ?? replyTo;
  const message = chat.messages.find((m) => m.id === id);
  $("context").hidden = !message;
  if (message) {
    const prefix = editing === null
      ? `תגובה ל${chat.names[message.sender]}: `
      : `עריכת הודעה של ${chat.names[message.sender]}: `;
    $("context-text").textContent = prefix + message.text;
  }
}

function startReply(message) {
  if (editing !== null) $("text").value = "";
  resizeText();
  editing = null;
  replyTo = message.id;
  updateContext();
  $("text").focus();
}

function startEdit(message) {
  replyTo = null;
  editing = message.id;
  $("text").value = message.text;
  resizeText();
  updateContext();
  $("text").focus();
}

function cancelContext() {
  if (editing !== null) $("text").value = "";
  resizeText();
  editing = null;
  replyTo = null;
  updateContext();
  $("text").focus();
}

async function submitMessage() {
  const text = $("text").value;
  if (busy || !text.trim()) return;
  busy = true;
  $("chat-error").textContent = "";
  try {
    const isEdit = editing !== null;
    chat = isEdit
      ? await call("edit_message", { id: editing, text })
      : await call("send_message", { sender: writer, text, replyTo });
    $("text").value = "";
    resizeText();
    editing = null;
    replyTo = null;
    updateContext();
    render(!isEdit);
  } catch (error) {
    $("chat-error").textContent = String(error);
  } finally {
    busy = false;
    $("text").focus();
  }
}

let deleteId = null;

function askDelete(id) {
  deleteId = id;
  $("confirm-delete").showModal();
  $("delete-no").focus();
}

$("delete-no").addEventListener("click", () => $("confirm-delete").close());

$("delete-yes").addEventListener("click", async () => {
  $("confirm-delete").close();
  $("chat-error").textContent = "";
  try {
    chat = await call("delete_message", { id: deleteId });
    if (editing === deleteId) cancelContext();
    if (replyTo === deleteId) replyTo = null;
    updateContext();
    render(false);
  } catch (error) {
    $("chat-error").textContent = String(error);
  }
});

document.querySelectorAll(".writer").forEach((button) => {
  button.addEventListener("click", () => {
    setWriter(Number(button.dataset.sender));
    $("text").focus();
  });
});

$("composer").addEventListener("submit", (event) => {
  event.preventDefault();
  submitMessage();
});

// The box grows with the text, up to the max-height in the CSS.
function resizeText() {
  const box = $("text");
  box.style.height = "auto";
  if (box.value) box.style.height = `${box.scrollHeight + 2}px`;
}
$("text").addEventListener("input", resizeText);

// Enter adds a line; Ctrl+Enter or the button sends.
$("text").addEventListener("keydown", (event) => {
  if (event.key === "Enter" && event.ctrlKey) {
    event.preventDefault();
    submitMessage();
  } else if (event.key === "Escape") {
    cancelContext();
  }
});

// Ctrl+Tab switches the writer (not while a message is being edited).
document.addEventListener("keydown", (event) => {
  if (event.ctrlKey && event.key === "Tab" && chat && !$("chat").hidden) {
    event.preventDefault();
    if (editing !== null || document.querySelector("dialog[open]")) return;
    setWriter(1 - writer);
    $("text").focus();
  }
});

$("context-cancel").addEventListener("click", cancelContext);
$("lock-button").addEventListener("click", lockChat);

// ---------- Font size ----------

// A display preference, not a secret: kept outside the encrypted file.
const FONT_KEY = "font-size";

function setFontSize(size) {
  const buttons = [...document.querySelectorAll("#font-sizes button")];
  // An unknown or missing value falls back to the regular size.
  if (!buttons.some((button) => Number(button.dataset.size) === size)) size = 16;
  // All text sizes in the CSS are relative to the root.
  document.documentElement.style.fontSize = `${size}px`;
  buttons.forEach((button) => {
    button.setAttribute("aria-pressed", String(Number(button.dataset.size) === size));
  });
}

document.querySelectorAll("#font-sizes button").forEach((button) => {
  button.addEventListener("click", () => {
    const size = Number(button.dataset.size);
    setFontSize(size);
    resizeText();
    try {
      localStorage.setItem(FONT_KEY, String(size));
    } catch {
      // Without storage the choice lasts until the next lock.
    }
  });
});

try {
  setFontSize(Number(localStorage.getItem(FONT_KEY)));
} catch {
  setFontSize(16);
}

// ---------- Settings ----------

function renderSwatches() {
  document.querySelectorAll(".swatches").forEach((group) => {
    const sender = Number(group.dataset.sender);
    group.replaceChildren(...COLORS.map((color, index) => {
      const button = element("button", "swatch");
      button.type = "button";
      button.title = color.label;
      button.setAttribute("aria-label", color.label);
      button.setAttribute("aria-pressed", String(pickedColors[sender] === index));
      button.disabled = pickedColors[1 - sender] === index;
      button.style.background = color.main;
      button.addEventListener("click", () => {
        pickedColors[sender] = index;
        renderSwatches();
      });
      return button;
    }));
  });
}

function clearMessages() {
  $("settings").querySelectorAll(".error, .done").forEach((node) => {
    node.textContent = "";
  });
}

$("settings-button").addEventListener("click", () => {
  clearMessages();
  $("password-form").reset();
  $("set-name-0").value = chat.names[0];
  $("set-name-1").value = chat.names[1];
  pickedColors = [...chat.colors];
  renderSwatches();
  $("settings").showModal();
});

// Typed passwords are not kept in the hidden window.
$("settings").addEventListener("close", () => $("password-form").reset());
$("settings-close").addEventListener("click", () => $("settings").close());

$("clear-button").addEventListener("click", () => {
  $("confirm-clear").showModal();
  $("clear-no").focus();
});

$("clear-no").addEventListener("click", () => $("confirm-clear").close());

$("clear-yes").addEventListener("click", async () => {
  $("confirm-clear").close();
  $("chat-error").textContent = "";
  try {
    chat = await call("clear_chat");
    editing = null;
    replyTo = null;
    $("text").value = "";
    resizeText();
    updateContext();
    render(false);
    $("text").focus();
  } catch (error) {
    $("chat-error").textContent = String(error);
  }
});

function submitSettings(form, done, action) {
  const button = form.querySelector('button[type="submit"]');
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    clearMessages();
    button.disabled = true;
    try {
      chat = await action();
      applyProfile();
      updateContext();
      render(false);
      form.querySelector(".done").textContent = done;
    } catch (error) {
      form.querySelector(".error").textContent = String(error);
    } finally {
      button.disabled = false;
    }
  });
}

submitSettings($("profile-form"), "נשמר", () => call("set_profile", {
  names: [$("set-name-0").value, $("set-name-1").value],
  colors: pickedColors,
}));

submitSettings($("password-form"), "הסיסמה הוחלפה", async () => {
  const newPassword = $("next-password").value;
  if (newPassword !== $("next-confirm").value) {
    throw "הסיסמאות החדשות אינן זהות";
  }
  const view = await call("change_password", {
    current: $("current-password").value,
    newPassword,
  });
  $("password-form").reset();
  return view;
});

// ---------- Inactivity, startup ----------

let lastTouch = 0;
function reportActivity() {
  if ($("chat").hidden || Date.now() - lastTouch < 5000) return;
  lastTouch = Date.now();
  call("touch").catch(() => {});
}
for (const type of ["keydown", "mousedown", "mousemove", "wheel", "touchstart"]) {
  document.addEventListener(type, reportActivity, { passive: true });
}

// No browser menu (reload, back, save as) outside text fields.
document.addEventListener("contextmenu", (event) => {
  if (!event.target.closest("input, textarea")) event.preventDefault();
});

async function start() {
  await listen("locked", toLockScreen);
  const status = await invoke("status");
  if (status.alreadyRunning) {
    $("blocked-text").textContent = "היישום כבר פתוח בחלון אחר.";
    show("blocked");
  } else if (status.exists) {
    show("login");
    $("password").focus();
  } else {
    show("setup");
    $("name-0").focus();
  }
}

start().catch((error) => {
  $("blocked-text").textContent = `שגיאה בהפעלה: ${error}`;
  show("blocked");
});
