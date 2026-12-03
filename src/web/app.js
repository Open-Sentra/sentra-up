"use strict";
const $ = (id) => document.getElementById(id);
const el = (tag, text) => {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
};
const names = {
  "control-plane": "Control Plane",
  physics: "Physics",
  tap: "TAP",
  cartograph: "Cartograph",
  web: "Sentra Web",
  all: "All engines",
};
let token = sessionStorage.getItem("sentra.session") || "",
  model = null,
  job = null,
  tab = "home",
  timer,
  lastView = 0,
  generation = 0,
  promptKey = "",
  confirmation = null;

function message(text = "") {
  $("notice").textContent = text;
  $("notice").hidden = !text;
}
function signedOut(closed = false, disconnected = false) {
  document.title = "Sentra Up · Management panel";
  $("guide-paths").replaceChildren();
  $("stopped").querySelector("h1").textContent = disconnected
    ? "Web panel unreachable"
    : "Web panel closed";
  generation++;
  clearTimeout(timer);
  sessionStorage.removeItem("sentra.session");
  token = "";
  model = null;
  job = null;
  promptKey = "";
  $("dialog").close();
  $("workspace").hidden = $("toggle").hidden = $("account").hidden = true;
  $("picker").close();
  document.body.classList.remove("mobile-open");
  historySignature = eventSignature = serviceSignature = packageSignature = "";
  cursors.operations = [null];
  cursors.audit = [null];
  for (const id of [
    "history",
    "event-table",
    "metrics",
    "engine-table",
    "service-list",
    "recent",
    "package-list",
  ])
    $(id).replaceChildren();
  $("signin").hidden = closed;
  $("stopped").hidden = !closed;
  $("login").reset();
  $("operation").reset();
  $("log").textContent = $("source-label").textContent = "";
  delete $("source-log").dataset.job;
  $("answer").value = "";
  if (!closed) $("username").focus();
}
async function api(path, body) {
  const headers = {};
  if (token) headers.Authorization = "Bearer " + token;
  const options = { headers, cache: "no-store" };
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    options.method = "POST";
    options.body = JSON.stringify(body);
  }
  const r = await fetch("/api/" + path, options);
  if (!r.ok) {
    const err = await r.json().catch(() => ({}));
    if (r.status === 401 && path !== "login") signedOut();
    throw Error(err.error || "Operation failed (" + r.status + ").");
  }
  if (r.status === 204 || r.status === 202) return;
  return (r.headers.get("content-type") || "").includes("application/json") ? r.json() : r.text();
}
const handle = (fn) => async (event) => {
  try {
    message();
    await fn(event);
  } catch (e) {
    message(e.message);
  }
};
function option(value, text) {
  const opt = el("option", text);
  opt.value = value;
  return opt;
}
function showDialog(title, content, action = null) {
  $("dialog-title").textContent = title;
  $("dialog-body").replaceChildren(content);
  $("confirm").hidden = !action;
  confirmation = action;
  $("dismiss").textContent = action ? "Cancel" : "Close";
  $("dialog").showModal();
}
$("dismiss").onclick = () => $("dialog").close();
$("confirm").onclick = handle(async () => {
  const action = confirmation;
  $("dialog").close();
  if (action) await action();
});
function details(items) {
  const dl = el("dl");
  for (const [key, value] of items) {
    dl.append(el("dt", key), el("dd", value));
  }
  return dl;
}
function navigate(next, replace = false) {
  const [page, section] = next.split("/");
  tab = Object.hasOwn(pageInfo, page) ? page : "home";
  const cliGuide = tab === "help" && section === "cli";
  const licenseSection =
    tab === "license" && /^(preamble|terms|application|\d{1,2})$/.test(section) ? section : "";
  const route = cliGuide ? "help/cli" : licenseSection ? "license/" + licenseSection : tab;
  if (location.hash.slice(1) !== route) {
    if (replace) history.replaceState(null, "", "#" + route);
    else history.pushState(null, "", "#" + route);
  }
  [$("title").textContent, $("subtitle").textContent] = pageInfo[tab];
  document.title = $("title").textContent + " · Sentra Up";
  for (const key of Object.keys(pageInfo)) $("page-" + key).hidden = key !== tab;
  for (const b of $("tabs").children)
    b.setAttribute("aria-current", b.dataset.tab === tab ? "page" : "false");
  for (const key of ["help", "license"])
    $(key + "-link").setAttribute("aria-current", key === tab ? "page" : "false");
  $("page-tools").hidden = tab === "help" || tab === "license";
  document.body.classList.remove("mobile-open");
  syncMenu();
  $("title").focus({ preventScroll: true });
  window.scrollTo(0, 0);
  $("sample").textContent = "";
  lastView = Date.now();
  if (tab === "help") {
    $("web-guide").hidden = cliGuide;
    $("cli-guide").hidden = !cliGuide;
    $("web-guide-link").setAttribute("aria-current", cliGuide ? "false" : "page");
    $("cli-guide-link").setAttribute("aria-current", cliGuide ? "page" : "false");
    return;
  }
  if (tab === "license") {
    openLicense(licenseSection);
    return;
  }
  refreshPage().catch((e) => message(e.message));
}
window.addEventListener("hashchange", () => {
  if (model) navigate(location.hash.slice(1), true);
});
$("workspace").addEventListener("click", (e) => {
  const link = e.target.closest('a[href^="#"]');
  if (!link || e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
  e.preventDefault();
  message();
  navigate(link.hash.slice(1));
});
function field(
  name,
  label,
  { type = "text", value = "", choices, hint, required = false, list, file = false } = {},
) {
  const row = el("div"),
    wrap = el("div"),
    lab = el("label", label);
  row.className = "row";
  lab.htmlFor = "f-" + name;
  const input = el(choices ? "select" : type === "textarea" ? "textarea" : "input");
  input.id = lab.htmlFor;
  input.name = name;
  input.required = required;
  if (choices) input.append(...choices.map(([k, v]) => option(k, v)));
  else if (type !== "textarea") input.type = type;
  if (type !== "checkbox") input.value = value;
  if (list) input.setAttribute("list", list);
  if (!choices && ["root", "prefix", "package", "config", "output", "set", "kit"].includes(name)) {
    input.dataset.kind = file || ["config","kit","set"].includes(name) ? "file" : "dir";
    const group = el("div");
    group.className = "path-input";
    group.append(
      input,
      button("Browse", () => openPicker(input)),
    );
    wrap.append(group);
  } else wrap.append(input);
  if (hint) {
    const small = el("small", hint);
    small.className = "hint";
    small.id = input.id + "-hint";
    input.setAttribute("aria-describedby", small.id);
    wrap.append(small);
  }
  row.append(lab, wrap);
  $("fields").append(row);
}
function fields() {
  const op = $("op").value,
    p = model.packages;
  $("fields").replaceChildren();
  $("guide").textContent = model.guides.find((g) => g.id === op)?.description || "";
  const useEngine = [
    "get",
    "plan",
    "inspect",
    "build",
    "start",
    "stop",
    "status",
    "enable",
    "disable",
  ].includes(op);
  $("engine-row").hidden = !useEngine;
  $("engine").disabled = !useEngine;
  if (op === "doctor") {
    field("admin", "Check protected endpoints as service accounts", {type: "checkbox"});
    return;
  }
  if (["configure", "configure-plan"].includes(op)) {
    for (const e of model.engines) {
      const rows = model.inventory.filter(p => !p.error && p.component === e.id && p.kind !== "legacy");
      field("select-" + e.id, names[e.id], {choices: [["", "Select automatically if unique"], ...rows.map(p => [p.path,p.version + " · " + p.id])]});
    }
    return;
  }
  if (["release-set", "configure-set", "offline-create", "offline-install"].includes(op)) {
    if (["configure-set","offline-create"].includes(op)) field("set","Verified release set",{required:true,value:model.output + "/ready-set.json"});
    if (["release-set","offline-create"].includes(op)) field("output","New output file",{file:true,required:true,value:model.output + (op==="release-set"?"/ready-set.json":"/sentra-offline.tar")});
    if (op==="offline-install") {
      field("kit","Offline kit",{required:true});
      field("sha256","Expected SHA-256",{required:true,hint:"Use the checksum supplied by the kit producer."});
    }
    return;
  }
  if (op === "remove-package")
    field("package", "Prepared release", {
      choices: [["", "Select a package"], ...model.inventory.filter((p) => !p.error).map((p) => [p.id, p.version + " · " + p.id]), ["all", "All prepared packages in this workspace"]],
      required: true,
      hint: "Confirm the workspace copies to remove. Installed engines keep running.",
    });
  else if (!useEngine && !["setup", "configure"].includes(op))
    field("package", "Package directory", {
      list: "package-options",
      value: p[0] || "",
      required: true,
      hint: "Choose from the list or enter the package directory on this machine.",
    });
  if (op === "get")
    field("source", "Package source", {
      value: "release",
      choices: model.platform === "macos" ? [["release", "GitHub Releases"]] : [
        ["release", "GitHub Releases"],
        ["source", "Source repository"],
      ],
    });
  if (op === "build") {
    field("version", "Package version", { value: model.version, required: true });
    field("service", "Build as a user service", { type: "checkbox" });
  }
  if (["get", "setup", "install", "install-policy"].includes(op))
    field("root", "Installation target", {
      value: "/",
      hint: "Use / for this machine. For a staged installation, enter an existing directory.",
    });
  if (op === "install") {
    field("config", "Configuration file");
    field("prefix", "Copy to directory only", {
      hint: "To copy a package, leave the installation target blank and enter the destination directory here.",
    });
  }
  if (op === "setup") field("upgrade", "Upgrade existing installation", { type: "checkbox" });
  if (["pack", "export-v2"].includes(op))
    field("output", "Output directory", {
      value: op === "pack" ? model.output + "/dist" : "",
      required: true,
    });
  if (op === "export-v2") field("key", "Signing key ID", { required: true });
  if (op === "manager-config")
    field("uid", "Local user ID", {
      value: String(model.uid),
      required: true,
      type: "number",
    });
  if (op === "run")
    field("arguments", "Engine arguments", {
      type: "textarea",
      hint: "Enter one argument per line if needed.",
    });
}
function renderJob() {
  $("live-job").hidden = !job?.id;
  if (!job) return;
  const busy = job.status === "running",
    q = job.prompt,
    phase = job.source_progress;
  const live = $("live-job"),
    stateKey = job.id + "/" + job.status;
  if (live.dataset.state !== stateKey || (q && promptKey !== job.id + "/" + q.number)) {
    live.open = busy || !!phase || job.status === "failed" || ["doctor", "configure-plan"].includes(job.operation);
    live.dataset.state = stateKey;
  }
  $("start").disabled = busy;
  $("cancel").hidden = !busy;
  $("job-state").textContent = job.id
    ? titleOf(job.operation) +
      " · " +
      ({
        running: q ? "Waiting for an answer" : "Running",
        done: "Completed",
        failed: "Failed",
        cancelled: "Cancelled",
      }[job.status] || job.status)
    : "No operations have started yet.";
  if (job.truncated) $("job-state").textContent += " · Showing the most recent output.";
  let label = phase?.label || "";
  if (phase && job.status === "failed")
    label = job.log ? "Source operation failed. See the operation log." : "Source operation failed.";
  else if (job.status === "cancelled") label = "";
  if (phase && job.operation === "build" && job.status === "done") label = "Build complete";
  $("source-phase").dataset.state = q ? "waiting" : job.status;
  $("source-phase").hidden = !label;
  if ($("source-label").textContent !== label) $("source-label").textContent = label;
  $("source-bar").hidden = !(phase?.active && busy && !q);

  const output = $("source-log"),
    log = $("log");
  if (phase) {
    if (output.dataset.job !== String(job.id)) {
      output.open = false;
      output.dataset.job = String(job.id);
    }
    if (log.parentNode !== output) output.append(log);
  } else if (log.parentNode === output) output.after(log);
  output.hidden = !phase || !job.log;
  if (log.textContent !== job.log) log.textContent = job.log;
  $("save").hidden = busy || !job.log;
  log.hidden = !job.log;
  $("prompt").hidden = !q;
  if (q) {
    const key = job.id + "/" + q.number;
    if (promptKey !== key) {
      $("answer").value = "";
      promptKey = key;
    }
    $("question").textContent = q.text;
    const binary = q.text.includes("[y/N]");
    $("yes-no").hidden = !binary;
    $("free-answer").hidden = binary;
    $("answer-browse").hidden = !(/configuration file|public key path|device session file|prepared .* package/i).test(q.text);
  } else promptKey = "";
  const result = $("result");
  result.replaceChildren();
  if (job.status === "done" && ["plan", "verify", "inspect", "doctor", "configure-plan"].includes(job.operation)) {
    try {
      const parsed = JSON.parse(job.log);
      if (job.operation === "doctor") {
        $("log").hidden = true;
        const checks = table(["Check", "Status", "Result", "Next step"],
          parsed.checks.map(c => [c.name, c.status, c.detail, c.next]));
        checks.classList.add("health-checks");
        result.append(checks);
      } else if (job.operation === "configure-plan") {
        $("log").hidden = true;
        result.append(table(["Engine","Installed","Selected","Action"],parsed.engines.map(e => [names[e.id],e.installed ? (e.installed.version || "") + " " + e.installed.release : "No record", e.release ? e.version + " " + e.release : "Choose a package",e.change])));
        for (const note of [...parsed.blockers,...parsed.required_inputs]) result.append(el("p",note));
      } else if (job.operation === "verify")
        result.append(el("p", names[parsed.component] + " · Package files verified."));
      else
        for (const item of parsed) {
          const engine = item.engine || item;
          result.append(
            details([
              ["Engine", names[engine.id]],
              ["Service", engine.unit],
              [
                item.source_commit ? "Source commit" : "Executable",
                item.source_commit || engine.executable,
              ],
            ]),
          );
        }
    } catch {
      /* Log also holds native diagnostics. */
    }
  }
}
async function refreshJob() {
  const g = generation,
    data = await api("job");
  if (g !== generation) return;
  const finished = job?.status === "running" && data.status !== "running";
  job = data;
  renderJob();
  if (finished) {
    const updated = await api("state");
    if (g === generation) {
      model = updated;
      inventory();
      await refreshPage();
    }
  }
}
async function poll(g) {
  if (g !== generation || !token) return;
  try {
    await refreshJob();
    if (g === generation && Date.now() - lastView >= 5000 && !document.hidden) {
      lastView = Date.now();
      await refreshPage();
    }
  } catch (e) {
    if (g === generation) {
      if (e instanceof TypeError) signedOut(true, true);
      else message(e.message);
    }
  }
  if (g === generation) timer = setTimeout(() => poll(g), job?.status === "running" ? 450 : 1800);
}
async function enter() {
  model = await api("state");
  $("signin").hidden = $("stopped").hidden = true;
  $("workspace").hidden = $("toggle").hidden = $("account").hidden = false;
  $("engine").replaceChildren(
    ...model.engines.map((e) => option(e.id, names[e.id])),
    option("all", names.all),
  );
  const groups = new Map();
  for (const guide of model.guides) {
    if (model.platform === "macos" && ["build", "start", "stop", "status", "enable", "disable", "run",
      "configure", "configure-plan", "configure-set", "doctor", "offline-create", "offline-install",
      "release-set", "logs"].includes(guide.id)) continue;
    if (!groups.has(guide.group)) {
      const group = el("optgroup");
      group.label = guide.group;
      groups.set(guide.group, group);
    }
    groups.get(guide.group).append(option(guide.id, guide.title));
  }
  $("op").replaceChildren(...groups.values());
  fields();
  inventory();
  generation++;
  $("guide-paths").replaceChildren(
    details([
      ["Source directory", model.source],
      ["Output directory", model.output],
    ]),
  );
  navigate(location.hash.slice(1), true);
  await poll(generation);
}
$("login").onsubmit = handle(async (e) => {
  e.preventDefault();
  const btn = e.submitter;
  btn.disabled = true;
  try {
    const data = await api("login", {
      username: $("username").value,
      password: $("password").value,
    });
    token = data.token;
    sessionStorage.setItem("sentra.session", token);
    await enter();
  } finally {
    $("password").value = "";
    btn.disabled = false;
  }
});
for (const button of $("tabs").children)
  button.onclick = () => {
    message();
    navigate(button.dataset.tab);
  };
$("op").onchange = fields;
$("operation").onsubmit = handle(async (e) => {
  e.preventDefault();
  const form = e.currentTarget,
    body = { operation: $("op").value };
  for (const node of form.elements) {
    if (!node.name || node.disabled) continue;
    if (node.name.startsWith("select-")) {
      if (node.value) (body.packages ||= []).push(node.value);
      continue;
    }
    body[node.name] =
      node.type === "checkbox"
        ? node.checked
        : node.name === "arguments"
          ? node.value.split("\n").filter(Boolean)
          : node.value;
  }
  const send = async () => {
    await api("job", body);
    cursors.operations = [null];
    await Promise.all([refreshJob(), refreshPage()]);
  };
  if (
    !(body.operation === "start" && body.engine === "all") && ["install", "install-policy", "setup", "stop", "start", "enable", "disable", "run", "offline-install"].includes(
      body.operation,
    )
  ) {
    const subject = body.operation === "setup" ? "Sentra Up" : body.package || names[body.engine];
    showDialog(
      titleOf(body.operation),
      el(
        "p",
        "Apply this operation to " + subject + "?" +
          (body.root ? " Installation target: " + body.root : ""),
      ),
      send,
    );
  } else await send();
});
async function reply(value) {
  if (!job?.prompt) return;
  await api("answer", { id: job.id, number: job.prompt.number, answer: value });
  await refreshJob();
}
$("yes").onclick = handle(() => reply("y"));
$("no").onclick = handle(() => reply("n"));
$("prompt").onsubmit = handle((e) => {
  e.preventDefault();
  return reply($("answer").value);
});
$("save").onclick = () => {
  const file = new Blob([job.log], { type: "text/plain;charset=utf-8" });
  const link = el("a");
  link.href = URL.createObjectURL(file);
  link.download =
    job.operation === "manager-config" && job.status === "done"
      ? "sentra-manager.toml"
      : "sentra-" + job.operation + ".txt";
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
};
$("cancel").onclick = handle(() => {
  const id = job.id;
  showDialog("Cancel operation", el("p", "Stop the running operation?"), async () => {
    await api("cancel", { id });
    await refreshJob();
  });
});
$("logout").onclick = handle(async () => {
  await api("logout", {});
  signedOut();
});
$("shutdown").onclick = handle(() =>
  showDialog(
    "Close web panel",
    el("p", "Web access will close and the active panel operation will be cancelled."),
    async () => {
      await api("close", {});
      signedOut(true);
    },
  ),
);
for (const figure of document.querySelectorAll(".command-example")) {
  const copy = el("button", "Copy");
  copy.type = "button";
  copy.onclick = handle(async () => {
    const code = figure.querySelector("code");
    try {
      await navigator.clipboard.writeText(code.textContent);
      copy.textContent = "Copied";
    } catch {
      const range = document.createRange();
      range.selectNodeContents(code);
      const selection = window.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      copy.textContent = "Text selected";
    }
    setTimeout(() => {
      copy.textContent = "Copy";
    }, 1800);
  });
  figure.querySelector("figcaption").append(copy);
}
$("license-download").onclick = () =>
  downloadFile(licenseText, "LICENSE", "application/octet-stream");
$("license-retry").onclick = () => navigate(location.hash.slice(1));
$("license-jump").onchange = (e) => {
  if (e.target.value) navigate("license/" + e.target.value);
};
const narrow = matchMedia("(max-width:52rem)");
function syncMenu() {
  $("toggle").setAttribute(
    "aria-expanded",
    String(
      narrow.matches
        ? document.body.classList.contains("mobile-open")
        : !document.body.classList.contains("collapsed"),
    ),
  );
}
function theme(value) {
  document.documentElement.dataset.theme = value;
  $("light").setAttribute("aria-pressed", String(value === "light"));
  $("dark").setAttribute("aria-pressed", String(value === "dark"));
}
const preferred = matchMedia("(prefers-color-scheme:dark)");
theme(localStorage.getItem("sentra.theme") || (preferred.matches ? "dark" : "light"));
preferred.onchange = () => {
  if (!localStorage.getItem("sentra.theme")) theme(preferred.matches ? "dark" : "light");
};
for (const t of ["light", "dark"])
  $(t).onclick = () => {
    localStorage.setItem("sentra.theme", t);
    theme(t);
  };
document.body.classList.toggle("collapsed", localStorage.getItem("sentra.collapsed") === "true");
$("toggle").onclick = () => {
  if (narrow.matches) document.body.classList.toggle("mobile-open");
  else localStorage.setItem("sentra.collapsed", document.body.classList.toggle("collapsed"));
  syncMenu();
};
$("shade").onclick = () => {
  document.body.classList.remove("mobile-open");
  syncMenu();
};
narrow.onchange = () => {
  document.body.classList.remove("mobile-open");
  syncMenu();
};
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && document.body.classList.contains("mobile-open")) {
    $("shade").click();
    $("toggle").focus();
  }
});
for (const b of document.querySelectorAll("[data-go]")) b.onclick = () => navigate(b.dataset.go);
$("refresh").onclick = handle(refreshPage);
$("actor").onchange = handle(() => {
  cursors.audit = [null];
  eventSignature = "";
  return refreshPage();
});
for (const fmt of ["csv", "json"])
  $(fmt).onclick = handle(async () => {
    const data = await api("export", { actor: $("actor").value, format: fmt });
    downloadFile(
      data,
      "sentra-activity-log." + fmt,
      fmt === "csv" ? "text/csv;charset=utf-8" : "application/json",
    );
  });
$("external-browse").onclick = handle(() => openPicker($("external-path")));
$("external-use").onclick = handle(() => {
  if (!$("external-path").value.trim()) throw Error("Select or enter a package path.");
  selectAction("verify", null, $("external-path").value.trim());
});
$("picker-go").onsubmit = handle((e) => {
  e.preventDefault();
  return loadDir($("picker-path").value);
});
$("picker-close").onclick = () => $("picker").close();
$("picker-select").onclick = () => {
  if (!pickerDir) return;
  if ($("picker-leaf").hidden) {
    selectPath(pickerDir);
    return;
  }
  const name = $("leaf").value.trim();
  if (!name || name === "." || name === ".." || name.includes("/")) {
    $("picker-error").textContent = "Enter a single name for the new output directory.";
    $("leaf").focus();
    return;
  }
  selectPath(pickerDir.replace(/\/$/, "") + "/" + name);
};
$("answer-browse").onclick = handle(() => openPicker($("answer")));
if (token)
  enter().catch((e) => {
    signedOut();
    message(e.message);
  });
else $("username").focus();
