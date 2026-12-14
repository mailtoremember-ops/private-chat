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

let chat = null; // { names, messages }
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
  document.querySelectorAll(".writer").forEach((button) => {
    button.textContent = chat.names[Number(button.dataset.sender)];
  });
  setWriter(0);
  render(true);
  $("text").focus();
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

    const meta = element("div", "meta");
    if (message.edited) meta.append(element("span", "edited", "נערך"));
    meta.append(
      iconButton("reply", "תגובה", () => startReply(message)),
      iconButton("edit", "עריכה", () => startEdit(message)),
      iconButton("delete", "מחיקה", () => askDelete(message.id)),
    );

    bubble.append(text, meta);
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
  $("writer-label").textContent = edited
    ? `עריכת הודעה של ${chat.names[edited.sender]}`
    : `כותב: ${chat.names[writer]}`;
  $("send").textContent = editing === null ? "שלח" : "שמור";

  const id = editing ?? replyTo;
  const message = chat.messages.find((m) => m.id === id);
  $("context").hidden = !message;
  if (message) {
    const prefix = editing === null ? `תגובה ל${chat.names[message.sender]}: ` : "";
    $("context-text").textContent = prefix + message.text;
  }
}

function startReply(message) {
  if (editing !== null) $("text").value = "";
  editing = null;
  replyTo = message.id;
  updateContext();
  $("text").focus();
}

function startEdit(message) {
  replyTo = null;
  editing = message.id;
  $("text").value = message.text;
  updateContext();
  $("text").focus();
}

function cancelContext() {
  if (editing !== null) $("text").value = "";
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

// Enter sends, Shift+Enter adds a line.
$("text").addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    submitMessage();
  } else if (event.key === "Escape") {
    cancelContext();
  }
});

$("context-cancel").addEventListener("click", cancelContext);
$("lock-button").addEventListener("click", lockChat);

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
