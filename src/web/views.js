"use strict";

const pageInfo = {
  help: [
    "Help",
    "Guides and examples for managing engines in the web panel and at the command line.",
  ],
  license: ["License", "Sentra Up is distributed under version 3 of the GNU General Public License."],
  home: ["System overview", "Host resource usage, engine status and recent operations."],
  operations: [
    "Operations",
    "Start an operation, answer prompts and review execution history.",
  ],
  services: ["Services", "Monitor the systemd state of engines and supporting units."],
  packages: [
    "Packages",
    "Inspect built and downloaded engine packages and select one to install.",
  ],
  audit: [
    "Activity log",
    "Review user input and system events or export them to a file.",
  ],
};
const labels = {
  active: "Running",
  inactive: "Inactive",
  failed: "Failed",
  activating: "Starting",
  deactivating: "Stopping",
  "not-found": "Not installed",
  unknown: "Unknown",
  running: "In progress",
  done: "Completed",
  interrupted: "Interrupted",
  cancelled: "Cancelled",
  delegated: "Handed off to engine",
  enabled: "Enabled",
  disabled: "Disabled",
  static: "Static",
  user: "User",
  system: "System",
  request: "Operation request",
  started: "Started",
  answer: "Answer",
  prompt: "Prompt",
  step: "System step",
  cancel: "Cancellation request",
  exit: "Process result",
};
const nf = new Intl.NumberFormat("en-US", { maximumFractionDigits: 1 });
const dateFormat = new Intl.DateTimeFormat("en-US", { dateStyle: "short", timeStyle: "medium" });
const stamp = (time) => (time ? dateFormat.format(time) : "—");
const bytes = (size) => (size == null ? "—" : nf.format(size / 2 ** 30) + " GiB");
const titleOf = (id) => model?.guides.find((g) => g.id === id)?.title || id;
const targetOf = (target) => names[target] || target || "—";
const uptime = (s) =>
  s == null ? "—" : Math.floor(s / 86400) + " d " + Math.floor((s % 86400) / 3600) + " h";
const label = (id) => labels[id] || id || "—";
function icon(id) {
  const ns = "http://www.w3.org/2000/svg",
    svg = document.createElementNS(ns, "svg"),
    use = document.createElementNS(ns, "use");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  use.setAttribute("href", "#i-" + id);
  svg.append(use);
  return svg;
}
function badge(id) {
  const node = el("span", label(id));
  const colors = {
    active: "good",
    done: "good",
    failed: "bad",
    cancelled: "warn",
    interrupted: "warn",
    running: "info",
    activating: "info",
    user: "info",
  };
  node.className = "badge " + (colors[id] || "");
  return node;
}
function button(text, fn, cls = "") {
  const b = el("button", text);
  b.type = "button";
  b.className = cls;
  b.onclick = handle(fn);
  return b;
}
function display(node, value) {
  node.append(value instanceof Node ? value : document.createTextNode(String(value ?? "—")));
}
function table(headers, rows, metadata = false) {
  const wrap = el("div"),
    t = el("table"),
    body = el("tbody");
  wrap.className = "table-wrap";
  wrap.tabIndex = 0;
  if (metadata) t.className = "meta";
  if (headers.length) {
    const h = t.createTHead().insertRow();
    for (const title of headers) {
      const th = el("th", title);
      th.scope = "col";
      h.append(th);
    }
  }
  for (const row of rows) {
    const tr = body.insertRow();
    row.forEach((v, n) => {
      const c = el(metadata && n === 0 ? "th" : "td");
      if (metadata && !n) c.scope = "row";
      display(c, v);
      tr.append(c);
    });
  }
  t.append(body);
  wrap.append(t);
  return wrap;
}
function empty(text) {
  const p = el("p", text);
  p.className = "empty";
  return p;
}
function panel(title, symbol, extra) {
  const box = el("article"),
    head = el("header"),
    h = el("h2");
  box.className = "panel";
  h.append(icon(symbol), document.createTextNode(title));
  head.append(h);
  if (extra) head.append(extra);
  box.append(head);
  return box;
}
function controls(actions) {
  const row = el("div");
  row.className = "actions";
  row.append(...actions);
  return row;
}
function unitState(unit) {
  const p = unit.properties;
  return p?.LoadState === "not-found" ? "not-found" : p?.ActiveState || "unknown";
}
function selectAction(id, engine, path) {
  navigate("operations");
  $("op").value = id;
  fields();
  if (engine) $("engine").value = engine;
  if (path) $("operation").elements.package.value = path;
  $("op").focus();
}
function drawMetrics(m) {
  const usage = (v) => (v?.total ? (100 * v.used) / v.total : null);
  const load = m.load || [];
  const cards = [
    [
      "cpu",
      "CPU usage",
      m.cpu_percent == null ? "—" : nf.format(m.cpu_percent) + "%",
      (m.cpus ?? "—") + " logical CPUs",
      m.cpu_percent,
    ],
    [
      "ram",
      "Memory usage",
      bytes(m.memory?.used),
      bytes(m.memory?.total) + " total",
      usage(m.memory),
    ],
    [
      "disk",
      "Disk usage",
      bytes(m.disk?.used),
      bytes(m.disk?.total) + " total · /",
      usage(m.disk),
    ],
    [
      "pulse",
      "System load",
      load.length ? nf.format(load[0]) : "—",
      "1 / 5 / 15 min · " + load.map((n) => nf.format(n)).join(" / "),
      null,
    ],
  ];
  $("metrics").replaceChildren(
    ...cards.map(([symbol, title, value, desc, percent]) => {
      const card = el("article"),
        h = el("h3");
      card.className = "metric";
      h.append(icon(symbol), title);
      card.append(h, el("strong", value), el("small", desc));
      if (percent != null) {
        const bar = el("progress");
        bar.max = 100;
        bar.value = percent;
        bar.setAttribute("aria-label", title);
        card.append(bar);
      }
      return card;
    }),
  );
}
function shortTarget(target) {
  if (!target || !target.includes("/") || target === "/") return targetOf(target);
  const node = el("code", target.split("/").filter(Boolean).at(-1));
  node.title = target;
  return node;
}
function drawHome(data) {
  const { metrics, services, operations: ops } = data;
  $("subtitle").textContent = [metrics.host, "Uptime " + uptime(metrics.uptime)]
    .filter(Boolean)
    .join(" · ");
  drawMetrics(metrics);
  const engines = new Map(model.engines.map((e) => [e.id, e]));
  $("engine-table").replaceChildren(
    table(
      ["Engine", "Status", "systemd unit", "At boot", "Source repository"],
      services.units
        .filter((u) => u.primary)
        .map((u) => [
          el("strong", names[u.owner]),
          badge(unitState(u)),
          el("code", u.unit),
          label(u.properties?.UnitFileState),
          engines.get(u.owner)?.local ? "Available" : "Not downloaded",
        ]),
    ),
  );
  if (services.error) $("engine-table").append(empty(services.error));
  $("recent").replaceChildren(
    ops.length
      ? table(
          ["Started", "Operation", "Target", "Requested by", "Result"],
          ops
            .slice(0, 6)
            .map((o) => [
              stamp(o.started),
              titleOf(o.operation),
              shortTarget(o.target),
              o.user + " · " + o.channel.toUpperCase(),
              badge(o.status),
            ]),
        )
      : empty("No operations recorded yet."),
  );
}
let serviceSignature = "",
  packageSignature = "";
function drawServices(data) {
  const sig = JSON.stringify([data.units, data.error]);
  if (serviceSignature === sig) return;
  serviceSignature = sig;
  const cards = data.units.map((u) => {
    const s = u.properties || {},
      state = unitState(u);
    const box = panel(u.unit, "services", badge(state));
    const current = Number(s.MemoryCurrent),
      rss =
        s.MemoryCurrent && Number.isFinite(current) && current < 2 ** 63
          ? nf.format(current / 2 ** 20) + " MiB"
          : "—";
    box.append(
      table(
        [],
        [
          [
            "Role",
            u.owner
              ? names[u.owner] + (u.primary ? " · Primary unit" : " · Supporting unit")
              : "System infrastructure",
          ],
          [
            "systemd state",
            [s.LoadState, s.ActiveState, s.SubState].filter(Boolean).join(" / ") || "—",
          ],
          ["Boot / activation", label(s.UnitFileState) + " · " + (s.ActiveEnterTimestamp || "—")],
          [
            "Main PID / memory / restarts",
            [Number(s.MainPID) || "—", rss, s.NRestarts ?? "—"].join(" · "),
          ],
        ],
        true,
      ),
    );
    if (u.primary) {
      const actions =
        state === "not-found"
          ? [["get", "Get engine"]]
          : [
              ["status", "Query status"],
              ["start", "Start"],
              ["stop", "Stop"],
              ["enable", "Enable at boot"],
              ["disable", "Disable at boot"],
            ];
      box.append(controls(actions.map(([id, t]) => button(t, () => selectAction(id, u.owner)))));
    } else if (u.owner)
      box.append(
        controls([
          button("Manage " + names[u.owner], () => selectAction("status", u.owner)),
        ]),
      );
    else if (u.unit.startsWith("sentra-up."))
      box.append(
        controls([button("Install or upgrade management service", () => selectAction("setup"))]),
      );
    else box.append(controls([button("Install policy", () => selectAction("install-policy"))]));
    return box;
  });
  $("service-list").replaceChildren(...(data.error ? [empty(data.error)] : []), ...cards);
}
function inventory() {
  $("identity").textContent = "Sentra Up v" + model.version;
  $("user").textContent = model.user;
  const sig = JSON.stringify([model.output, model.inventory, model.inventory_error]);
  if (sig === packageSignature) return;
  packageSignature = sig;
  $("package-options").replaceChildren(...model.packages.map((p) => option(p, p)));
  $("output-root").textContent = "Prepared package directory · " + model.output + "/releases";
  const cards = model.inventory.map((p) => {
    const box = panel(p.id, "packages");
    box.append(
      table(
        [],
        [
          ["Engine / version", targetOf(p.component) + " · " + (p.version || "—")],
          [
            "Package source",
            { build: "Local build", release: "GitHub release", legacy: "Legacy package format" }[
              p.kind
            ],
          ],
          ["Record file", p.record],
          ["Directory", el("code", p.path)],
          ["Source commit", el("code", p.commit || "—")],
          ["Repository / tag", [p.repository, p.tag].filter(Boolean).join(" · ") || "—"],
          ["File count", p.artifacts],
          ["Plan", p.plan],
          ["Record status", p.error || p.state || "Inventory record available"],
        ],
        true,
      ),
      controls([
        button("Verify", () => selectAction("verify", null, p.path), "primary"),
        button("Install", () => selectAction("install", null, p.path)),
        button("Create archive", () => selectAction("pack", null, p.path)),
        ...(!p.error ? [button("Remove", () => selectAction("remove-package", null, p.id))] : []),
      ]),
    );
    if (Object.keys(p.files || {}).length) {
      const files = el("details");
      files.append(
        el("summary", "Files and recorded SHA-256 digests"),
        table(
          ["Path inside package", "SHA-256"],
          Object.entries(p.files).map(([path, digest]) => [el("code", path), el("code", digest)]),
        ),
      );
      box.insertBefore(files, box.lastElementChild);
    }
    return box;
  });
  $("package-list").replaceChildren(
    ...(cards.length
      ? cards
      : [empty(model.inventory_error || "The output directory contains no package records yet.")]),
  );
}
const cursors = { operations: [null], audit: [null] };
let historySignature = "",
  eventSignature = "",
  viewEpoch = 0;
function pager(id, page, rows, limit) {
  const stack = cursors[page],
    buttons = [];
  if (stack.length > 1)
    buttons.push(
      button("‹ Newer", () => {
        stack.pop();
        return refreshPage();
      }),
    );
  if (rows.length === limit)
    buttons.push(
      button("Older ›", () => {
        stack.push(rows.at(-1).id);
        return refreshPage();
      }),
    );
  $(id).replaceChildren(...buttons);
}
async function fillDetail(node, id) {
  const data = await api("operations", { id });
  if (!node.open) return;
  const o = data.operation,
    body = node.lastElementChild;
  const inputs = Object.entries(o.inputs)
    .filter(([, v]) => v != null && v !== "")
    .map(([k, v]) => [k, String(v)]);
  body.replaceChildren(
    table(
      [],
      [
        ["Target", targetOf(o.target)],
        ["Requested by", o.user + " · " + o.channel.toUpperCase()],
        ["Started", stamp(o.started)],
        ["Finished", stamp(o.ended)],
        ...inputs,
      ],
      true,
    ),
    table(
      ["Time", "Source", "Step", "Details"],
      data.events
        .slice()
        .reverse()
        .map((e) => [stamp(e.time), label(e.actor), label(e.kind), eventDetail(e)]),
    ),
  );
  const journal = el("div");
  const showLogs = async (admin=false) => {
    node.dataset.logs = "open";
    try {
      const log = await api("logs", {id,admin});
      journal.replaceChildren(table(["Time","Service","Message"],log.entries.map(r=>[stamp(Number(r.time_us)/1000),r.unit || "systemd",r.message])));
      if (log.note) journal.append(el("p",log.note));
      if (log.restricted) journal.append(button("Read with administrator access",()=>showLogs(true)));
    } catch (err) { journal.textContent = err.message; }
  };
  body.append(button("Service logs",()=>showLogs()),journal);
  if(o.status === "failed" || node.dataset.logs === "open") await showLogs();
}
function eventDetail(e) {
  if (e.kind === "request") {
    try {
      return (
        Object.entries(JSON.parse(e.detail))
          .filter(([, v]) => v != null && v !== "")
          .map(([k, v]) => k + "=" + v)
          .join(" · ") || "—"
      );
    } catch {}
  }
  if (e.kind === "answer" && !e.detail) return "Default (Enter)";
  return e.detail || "—";
}
async function drawHistory(rows) {
  const signature = JSON.stringify(rows);
  if (historySignature === signature) {
    for (const n of $("history").querySelectorAll('details[open][data-status="running"]'))
      await fillDetail(n, Number(n.dataset.id));
    return;
  }
  const opened = new Set(
    [...$("history").querySelectorAll("details[open]")].map((n) => n.dataset.id),
  );
  historySignature = signature;
  const list = rows.map((o) => {
    const d = el("details"),
      s = el("summary");
    d.dataset.id = o.id;
    d.dataset.status = o.status;
    s.append(
      el("strong", "#" + o.id + " · " + titleOf(o.operation)),
      el("time", stamp(o.started)),
      badge(o.status),
    );
    d.append(s, el("div"));
    d.ontoggle = handle(() => d.open && fillDetail(d, o.id));
    d.open = opened.has(String(o.id));
    return d;
  });
  $("history").replaceChildren(...(list.length ? list : [empty("No operations recorded yet.")]));
  pager("op-pager", "operations", rows, 50);
}
function drawAudit(rows) {
  const signature = JSON.stringify(rows);
  if (eventSignature === signature) return;
  eventSignature = signature;
  $("event-table").replaceChildren(
    rows.length
      ? table(
          ["Timestamp", "Source", "Event", "Operation", "User / channel", "Details"],
          rows.map((e) => [
            stamp(e.time),
            badge(e.actor),
            label(e.kind),
            "#" + e.operation_id + " · " + titleOf(e.operation),
            e.user + " · " + e.channel.toUpperCase(),
            eventDetail(e),
          ]),
        )
      : empty("No events match this filter."),
  );
  pager("audit-pager", "audit", rows, 100);
}
async function refreshPage() {
  const seq = ++viewEpoch,
    g = generation,
    page = tab;
  let data;
  switch (page) {
    case "home":
    case "services":
      data = await api("overview");
      break;
    case "operations":
      data = await api("operations", { before: cursors.operations.at(-1) });
      break;
    case "audit":
      data = await api("activity", { actor: $("actor").value, before: cursors.audit.at(-1) });
      break;
    case "packages":
      data = await api("state");
      break;
    default:
      return;
  }
  if (seq !== viewEpoch || g !== generation || page !== tab || !token) return;
  if (page === "home") drawHome(data);
  if (page === "services") drawServices(data.services);
  if (page === "operations") await drawHistory(data);
  if (page === "audit") drawAudit(data);
  if (page === "packages") {
    model = data;
    inventory();
  }
  $("sample").textContent =
    "Last updated · " + new Date(data.metrics?.sampled || Date.now()).toLocaleTimeString("en-US");
}
function downloadFile(data, name, type) {
  const url = URL.createObjectURL(new Blob([data], { type })),
    a = el("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
let licenseText = "",
  licenseRequest;
function renderLicense(text) {
  // The file supplies both the English text and its table of contents.
  const blocks = text.trim().split(/\r?\n[ \t]*\r?\n/);
  const parts = {
    Preamble: "preamble",
    "TERMS AND CONDITIONS": "terms",
    "How to Apply These Terms to Your New Programs": "application",
  };
  const body = document.createDocumentFragment(),
    links = document.createDocumentFragment();
  let appendix = false;
  for (const [i, block] of blocks.entries()) {
    const words = block.trim();
    const clause = /^(\d+)\. [^\n]+\.$/.exec(words);
    const section = parts[words] || clause?.[1];
    if (section) {
      const h = el(clause ? "h4" : "h3", words);
      h.id = "license/" + section;
      h.tabIndex = -1;
      body.append(h);
      if (clause) $("license-jump").append(option(section, words));
      else {
        const link = el("a", words);
        link.href = "#" + h.id;
        links.append(link);
        appendix = section === "application";
      }
    } else if (i === 0) {
      // The first block is the original title and version line.
      const [name, version] = words.split(/\r?\n/);
      $("license-name").textContent = name.trim();
      $("license-version").textContent = version.trim();
    } else {
      const formatted = appendix && /^ {4}/.test(block);
      const p = el(formatted ? "pre" : "p", formatted ? block : words);
      if (/^ {4}[a-z]\)/.test(block)) p.className = "license-clause";
      body.append(p);
    }
  }
  $("license-text").replaceChildren(body);
  $("license-links").replaceChildren(links);
  $("license-index").hidden = false;
  $("license-download").disabled = false;
}
async function openLicense(section) {
  const session = generation,
    route = location.hash;
  if (!licenseText) {
    $("license-loading").hidden = false;
    $("license-retry").hidden = true;
    $("license-loading").textContent = "Loading license text…";
    try {
      licenseRequest ??= api("license").finally(() => {
        licenseRequest = null;
      });
      const text = await licenseRequest;
      if (session !== generation || route !== location.hash) return;
      if (!licenseText) {
        renderLicense(text);
        licenseText = text;
      }
      $("license-loading").hidden = true;
    } catch (e) {
      if (session === generation && route === location.hash) {
        $("license-loading").textContent = "Could not load the license. " + e.message;
        $("license-retry").hidden = false;
      }
      return;
    }
  }
  $("license-jump").value = /^\d+$/.test(section) ? section : "";
  const heading = section && $("license/" + section);
  if (heading) {
    heading.focus({ preventScroll: true });
    heading.scrollIntoView({ block: "start" });
  }
}
let pickerTarget,
  pickerDir,
  pickerEpoch = 0;
async function loadDir(path, offset = 0, initial = false) {
  const epoch = ++pickerEpoch;
  const typed = $("picker-path").value;
  try {
    const data = await api("browse", { path, offset });
    if (epoch !== pickerEpoch || !$("picker").open) return;
    pickerDir = data.path;
    if ($("picker-path").value === typed) $("picker-path").value = data.path;
    $("picker-error").textContent = "";
    const list = [];
    if (data.parent) list.push(button("↑ Parent directory", () => loadDir(data.parent)));
    for (const item of data.entries) {
      const b = button(item.name, () =>
        item.directory ? loadDir(item.path) : selectPath(item.path),
      );
      b.prepend(icon(item.directory ? "folder" : "audit"));
      b.disabled = !item.directory && pickerTarget.dataset.kind !== "file";
      list.push(b);
    }
    $("picker-list").replaceChildren(...(list.length ? list : [empty("Empty directory.")]));
    const pages = [];
    if (offset) pages.push(button("‹ Previous", () => loadDir(data.path, Math.max(0, offset - 200))));
    if (offset + 200 < data.total)
      pages.push(button("Next ›", () => loadDir(data.path, offset + 200)));
    $("picker-pager").replaceChildren(...pages);
    $("picker-select").disabled = false;
  } catch (e) {
    if (epoch !== pickerEpoch) return;
    if (initial && path.startsWith("/") && path !== "/") {
      return loadDir(path.replace(/\/+$/, "").slice(0, path.lastIndexOf("/")) || "/", 0, true);
    }
    pickerDir = null;
    $("picker-select").disabled = true;
    $("picker-list").replaceChildren();
    $("picker-pager").replaceChildren();
    $("picker-error").textContent = e.message;
  }
}
function selectPath(path) {
  pickerTarget.value = path;
  $("picker").close();
  pickerTarget.focus();
}
function openPicker(input) {
  pickerTarget = input;
  pickerDir = null;
  const value = input.value.trim(),
    path =
      value.includes("/") && input.dataset.kind === "file"
        ? value.slice(0, value.lastIndexOf("/")) || "/"
        : value;
  const newDir = input.name === "output" && $("op").value === "export-v2";
  $("picker-leaf").hidden = !newDir;
  $("leaf").value = "";
  const defaultPath =
    input.id === "external-path" || input.name === "package"
      ? model.output + "/releases"
      : model.source;
  $("picker-path").value = path || defaultPath;
  $("picker-select").hidden = input.dataset.kind === "file";
  $("picker-select").disabled = true;
  $("picker-list").replaceChildren();
  $("picker-pager").replaceChildren();
  $("picker-error").textContent = "";
  $("picker").showModal();
  return loadDir($("picker-path").value, 0, true);
}
