---
type: dashboard
source: __TOKENCHECK_SNAPSHOT_PATH__
tags:
  - token-check
  - hanlife02
---

# Token Usage Dashboard

## Summary

```dataviewjs
const snapshotPath = "__TOKENCHECK_SNAPSHOT_PATH__";
const configuredHomePath = "__TOKENCHECK_HOME_PATH__";
const number = new Intl.NumberFormat("en-US");

function inferHomePath() {
  const basePath = app?.vault?.adapter?.basePath;
  if (typeof basePath !== "string") return "";
  const normalized = basePath.replace(/\\/g, "/");
  return normalized.match(/^\/Users\/[^/]+/)?.[0] ?? normalized.match(/^[A-Za-z]:\/Users\/[^/]+/)?.[0] ?? "";
}

const homePath = (configuredHomePath || inferHomePath()).replace(/\\/g, "/").replace(/\/+$/, "");

function isLegacyCodexEvent(event = {}) {
  return String(event.source ?? "").toLowerCase() === "codex"
    && Boolean(event.session_id)
    && event.event_id === event.session_id;
}

function usagePromptParts(event = {}) {
  const u = event.usage ?? {};
  const cached = u.cached_input ?? 0;
  const cacheWrite = u.cache_creation_input ?? 0;
  const rawInput = u.input ?? 0;
  const uncachedInput = isLegacyCodexEvent(event) ? Math.max(0, rawInput - cached) : rawInput;
  const promptTotal = uncachedInput + cached + cacheWrite;
  return { uncachedInput, cached, cacheWrite, promptTotal };
}

function tokenTotal(usage = {}, event = null) {
  if (usage.total) return usage.total;
  const { promptTotal } = event
    ? usagePromptParts(event)
    : { promptTotal: (usage.input ?? 0) + (usage.cached_input ?? 0) + (usage.cache_creation_input ?? 0) };
  return promptTotal + (usage.output ?? 0) + (usage.reasoning_output ?? 0);
}

async function loadSnapshotBundle(basePath) {
  const normBase = String(basePath ?? "").replace(/\\/g, "/");
  const slash = normBase.lastIndexOf("/");
  const dir = slash === -1 ? "" : normBase.slice(0, slash);
  const baseName = slash === -1 ? normBase : normBase.slice(slash + 1);
  const dot = baseName.lastIndexOf(".");
  const stem = dot === -1 ? baseName : baseName.slice(0, dot);
  const ext = dot === -1 ? "" : baseName.slice(dot);

  let discovered = [];
  let hasBase = false;
  try {
    if (typeof app?.vault?.adapter?.list === "function") {
      const listed = await app.vault.adapter.list(dir);
      for (const rawFile of listed?.files ?? []) {
        const f = String(rawFile).replace(/\\/g, "/").replace(/^\.\//, "");
        const inDir = slash === -1
          ? !f.includes("/")
          : f.startsWith(`${dir}/`) && !f.slice(dir.length + 1).includes("/");
        if (!inDir) continue;
        const name = slash === -1 ? f : f.slice(dir.length + 1);
        if (name === baseName) {
          hasBase = true;
        } else if (name.startsWith(`${stem}.`) && (!ext || name.endsWith(ext))) {
          const shard = ext ? name.slice(stem.length + 1, name.length - ext.length) : name.slice(stem.length + 1);
          if (shard && !shard.includes(".") && shard !== "tmp") {
            discovered.push({ path: f, machine: shard });
          }
        }
      }
    }
  } catch (_) {}

  discovered.sort((a, b) => a.machine.localeCompare(b.machine));
  const files = [];
  if (hasBase || discovered.length === 0) {
    files.push({
      path: normBase,
      machine: discovered.length > 0 ? "Legacy" : "Local",
    });
  }
  files.push(...discovered);

  const cacheKey = `${normBase}|${files.map((f) => f.path).join(",")}`;
  const g = typeof window !== "undefined" ? window : globalThis;
  const cache = (g.__tkcSnapshotCache = g.__tkcSnapshotCache ?? new Map());
  const cached = cache.get(normBase);
  if (cached && cached.key === cacheKey && Date.now() - cached.ts < 3000) {
    return cached.promise;
  }

  const promise = (async () => {
    const computedTotal = (u = {}) =>
      u.total || ((u.input ?? 0) + (u.cached_input ?? 0) + (u.cache_creation_input ?? 0) + (u.output ?? 0) + (u.reasoning_output ?? 0));
    const unattrWrite = (u = {}) =>
      Math.max(0, (u.cache_creation_input ?? 0) - ((u.cache_creation_input_5m ?? 0) + (u.cache_creation_input_1h ?? 0)));
    const shouldUpgrade = (existing, incoming) => {
      const et = computedTotal(existing.usage);
      const it = computedTotal(incoming.usage);
      if (it !== et) return it > et;
      const eu = existing.usage ?? {};
      const iu = incoming.usage ?? {};
      const eUn = unattrWrite(eu);
      const iUn = unattrWrite(iu);
      return (eUn > 0 && iUn < eUn)
        || (iu.cache_creation_input_1h ?? 0) > (eu.cache_creation_input_1h ?? 0)
        || (iu.cached_input ?? 0) > (eu.cached_input ?? 0)
        || (iu.cache_creation_input ?? 0) > (eu.cache_creation_input ?? 0);
    };
    const isSplitCodex = (e = {}) =>
      String(e.source ?? "").toLowerCase() === "codex"
      && Boolean(e.session_id)
      && String(e.event_id ?? "").startsWith(`${e.session_id}:token_count:`);
    const usageFallbackId = (e = {}) =>
      `${e.source}:${e.session_id}:${e.date}:${e.project}:${e.model}:${computedTotal(e.usage)}`;
    const toolFallbackId = (e = {}) =>
      `${e.source}:${e.date}:${e.project}:${e.tool}`;

    const sessionMap = new Map();
    const usageMap = new Map();
    const toolMap = new Map();
    const byMachine = new Map();
    const machines = [];
    let loadedCount = 0;
    let firstErr = null;

    for (const entry of files) {
      let parsed;
      try {
        const raw = await app.vault.adapter.read(entry.path);
        parsed = JSON.parse(raw);
      } catch (err) {
        if (!firstErr) firstErr = err;
        continue;
      }
      loadedCount += 1;
      const machineData = {
        sessions: parsed.sessions ?? [],
        usage_events: parsed.usage_events ?? [],
        tool_events: parsed.tool_events ?? [],
      };
      byMachine.set(entry.machine, machineData);
      machines.push(entry.machine);

      for (const s of machineData.sessions) {
        const k = `${s.source}:${s.session_id}`;
        if (!sessionMap.has(k)) sessionMap.set(k, s);
      }

      const splitSessions = new Set();
      for (const e of machineData.usage_events) {
        if (isSplitCodex(e)) splitSessions.add(e.session_id);
      }
      if (splitSessions.size > 0) {
        for (const [k, existing] of usageMap.entries()) {
          if (isLegacyCodexEvent(existing) && splitSessions.has(existing.session_id)) {
            usageMap.delete(k);
          }
        }
      }

      for (const e of machineData.usage_events) {
        const eid = e.event_id || usageFallbackId(e);
        const k = `${e.source}:${eid}`;
        const existing = usageMap.get(k);
        if (!existing || shouldUpgrade(existing, e)) {
          usageMap.set(k, e);
        }
      }

      for (const e of machineData.tool_events) {
        const eid = e.event_id || toolFallbackId(e);
        const k = `${e.source}:${eid}`;
        if (!toolMap.has(k)) toolMap.set(k, e);
      }
    }

    if (loadedCount === 0) {
      throw firstErr ?? new Error(`No snapshot files found for ${basePath}`);
    }

    return {
      merged: {
        sessions: [...sessionMap.values()],
        usage_events: [...usageMap.values()],
        tool_events: [...toolMap.values()],
      },
      byMachine,
      machines,
      shardCount: discovered.length,
      fileCount: loadedCount,
    };
  })();

  promise.catch(() => cache.delete(normBase));
  cache.set(normBase, { key: cacheKey, ts: Date.now(), promise });
  return promise;
}

function currentMachine(bundle, basePath) {
  const g = typeof window !== "undefined" ? window : globalThis;
  const map = (g.__tkcSelectedMachines = g.__tkcSelectedMachines ?? {});
  const selected = map[basePath] ?? "all";
  return selected !== "all" && bundle.byMachine.has(selected) ? selected : "all";
}

function selectBundleData(bundle, selected) {
  return selected === "all" ? bundle.merged : (bundle.byMachine.get(selected) ?? bundle.merged);
}

function mountMachineView(bundle, basePath, renderFn) {
  const g = typeof window !== "undefined" ? window : globalThis;
  if (dv.container.__tkcMachineListener && typeof g.removeEventListener === "function") {
    g.removeEventListener("tkc-machine-change", dv.container.__tkcMachineListener);
  }
  const listener = (ev) => {
    if (dv.container.isConnected === false) {
      if (typeof g.removeEventListener === "function") {
        g.removeEventListener("tkc-machine-change", listener);
      }
      return;
    }
    if (ev?.detail?.snapshotPath === basePath) {
      renderFn(currentMachine(bundle, basePath));
    }
  };
  dv.container.__tkcMachineListener = listener;
  if (typeof g.addEventListener === "function") {
    g.addEventListener("tkc-machine-change", listener);
  }
  renderFn(currentMachine(bundle, basePath));
}

function compact(value) {
  const n = value || 0;
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`;
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return number.format(n);
}

function percentage(value, total) {
  if (!total || !value) return "0%";
  const share = (value / total) * 100;
  return share < 0.1 ? "<0.1%" : `${share.toFixed(1)}%`;
}

function appendElement(parent, tag, text = "", options = {}) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  for (const [name, value] of Object.entries(options.attrs ?? {})) element.setAttribute(name, value);
  Object.assign(element.style, options.style ?? {});
  parent.appendChild(element);
  return element;
}

function displayPath(value) {
  const text = String(value ?? "");
  if (!text) return text;
  const normalized = text.replace(/\\/g, "/");
  if (homePath && (normalized === homePath || normalized.startsWith(`${homePath}/`))) {
    return `~${normalized.slice(homePath.length)}`;
  }
  return normalized;
}

function modelName(model = "") {
  const normalized = String(model).trim();
  if (!normalized || normalized === "unknown") return normalized;
  const parts = normalized.split("/").map((part) => part.trim()).filter(Boolean);
  return parts[parts.length - 1] ?? normalized;
}

function modelKey(item = {}) {
  const source = String(item.source ?? "").trim();
  const model = modelName(item.model);
  if (!source || !model || model.includes("unknown")) return "";
  return `${source}/${model}`;
}

function localDateString(date) {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

function addDays(date, amount) {
  const next = new Date(date);
  next.setDate(next.getDate() + amount);
  return next;
}

function smoothPath(points) {
  if (points.length < 2) return "";
  let d = `M ${points[0][0].toFixed(1)} ${points[0][1].toFixed(1)}`;
  for (let i = 0; i < points.length - 1; i++) {
    const p0 = points[Math.max(0, i - 1)];
    const p1 = points[i];
    const p2 = points[i + 1];
    const p3 = points[Math.min(points.length - 1, i + 2)];
    const cp1x = p1[0] + (p2[0] - p0[0]) / 6;
    const cp1y = p1[1] + (p2[1] - p0[1]) / 6;
    const cp2x = p2[0] - (p3[0] - p1[0]) / 6;
    const cp2y = p2[1] - (p3[1] - p1[1]) / 6;
    d += ` C ${cp1x.toFixed(1)} ${cp1y.toFixed(1)}, ${cp2x.toFixed(1)} ${cp2y.toFixed(1)}, ${p2[0].toFixed(1)} ${p2[1].toFixed(1)}`;
  }
  return d;
}

function sparklineSvg(values, color, gradId) {
  const w = 160;
  const h = 36;
  const pad = 4;
  const max = Math.max(...values, 1);
  const pts = values.map((v, i) => [
    pad + (i / Math.max(values.length - 1, 1)) * (w - pad * 2),
    h - pad - (v / max) * (h - pad * 2),
  ]);
  const line = smoothPath(pts);
  const area = `${line} L ${pts[pts.length - 1][0].toFixed(1)} ${h} L ${pts[0][0].toFixed(1)} ${h} Z`;
  const last = pts[pts.length - 1];
  return `<svg viewBox="0 0 ${w} ${h}" style="width:100%;height:36px;display:block;overflow:visible">
    <defs>
      <linearGradient id="${gradId}" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0%" stop-color="${color}" stop-opacity="0.28" />
        <stop offset="100%" stop-color="${color}" stop-opacity="0" />
      </linearGradient>
    </defs>
    <path d="${area}" fill="url(#${gradId})" />
    <path d="${line}" fill="none" stroke="${color}" stroke-width="2" stroke-linecap="round" />
    <circle cx="${last[0].toFixed(1)}" cy="${last[1].toFixed(1)}" r="2.8" fill="${color}" />
  </svg>`;
}

const SOURCE_META = {
  claude: { label: "Claude Code", dark: "#f0a060", light: "#d97736" },
  codex: { label: "Codex", dark: "#58a6ff", light: "#2563eb" },
  opencode: { label: "OpenCode", dark: "#56d364", light: "#16a34a" },
  pi: { label: "Pi", dark: "#f2cc60", light: "#ca8a04" },
  kimi: { label: "Kimi Code", dark: "#39c5cf", light: "#0891b2" },
  antigravity: { label: "Antigravity", dark: "#c084fc", light: "#9333ea" },
};

(typeof window !== "undefined" ? window : globalThis).__tkcHelpers = { loadSnapshotBundle };

try {
  const bundle = await loadSnapshotBundle(snapshotPath);
  const g = typeof window !== "undefined" ? window : globalThis;
  const dark = document.body.classList.contains("theme-dark");

  const renderSummary = (selectedMachine) => {
    dv.container.innerHTML = "";
    const data = selectBundleData(bundle, selectedMachine);
    const sessions = data.sessions ?? [];
    const usageEvents = data.usage_events ?? [];
    const toolEvents = data.tool_events ?? [];

    const today = new Date();
    today.setHours(0, 0, 0, 0);
    const recent14Keys = [];
    for (let i = 13; i >= 0; i--) recent14Keys.push(localDateString(addDays(today, -i)));

    const modelCacheStats = new Map();
    for (const event of usageEvents) {
      const src = String(event.source ?? "unknown").toLowerCase();
      const mName = modelName(event.model) || "unknown";
      const mKey = `${src}::${mName}`;
      const { cached, cacheWrite, promptTotal } = usagePromptParts(event);
      const stat = modelCacheStats.get(mKey) ?? { cached: 0, write: 0, prompt: 0 };
      stat.cached += cached;
      stat.write += cacheWrite;
      stat.prompt += promptTotal;
      modelCacheStats.set(mKey, stat);
    }

    let totalTokens = 0;
    let cachedTokens = 0;
    let promptTokens = 0;
    let reportedPromptTokens = 0;
    let reportedCachedTokens = 0;
    let unreportedPromptTokens = 0;
    const unreportedModels = new Set();

    const activeDates = new Set();
    const agentMap = new Map();

    for (const event of usageEvents) {
      const t = tokenTotal(event.usage, event);
      const { cached, promptTotal } = usagePromptParts(event);
      totalTokens += t;
      cachedTokens += cached;
      promptTokens += promptTotal;
      if (event.date && event.date !== "unknown") activeDates.add(event.date);

      const src = String(event.source ?? "unknown").toLowerCase();
      const mName = modelName(event.model) || "unknown";
      const mKey = `${src}::${mName}`;
      const mStat = modelCacheStats.get(mKey);
      const hasCacheTelemetry = Boolean(mStat && (mStat.cached > 0 || mStat.write > 0));
      if (hasCacheTelemetry) {
        reportedPromptTokens += promptTotal;
        reportedCachedTokens += cached;
      } else if (promptTotal > 0) {
        unreportedPromptTokens += promptTotal;
        unreportedModels.add(mKey);
      }

      const entry = agentMap.get(src) ?? {
        tokens: 0,
        cached: 0,
        prompt: 0,
        reportedCached: 0,
        reportedPrompt: 0,
        unreportedPrompt: 0,
        sessions: new Set(),
        byDay: new Map(),
      };
      entry.tokens += t;
      entry.cached += cached;
      entry.prompt += promptTotal;
      if (hasCacheTelemetry) {
        entry.reportedCached += cached;
        entry.reportedPrompt += promptTotal;
      } else {
        entry.unreportedPrompt += promptTotal;
      }
      if (event.session_id) entry.sessions.add(event.session_id);
      if (event.date && event.date !== "unknown") {
        entry.byDay.set(event.date, (entry.byDay.get(event.date) ?? 0) + t);
      }
      agentMap.set(src, entry);
    }

    for (const session of sessions) {
      const src = String(session.source ?? "unknown").toLowerCase();
      if (agentMap.has(src) && session.session_id) {
        agentMap.get(src).sessions.add(session.session_id);
      }
    }

    const sortedDates = [...activeDates].sort();
    const dateSpan = sortedDates.length > 0
      ? `${sortedDates[0]} – ${sortedDates[sortedDates.length - 1]}`
      : "No active dates";

    const projectCount = new Set(
      [...sessions, ...usageEvents].map((item) => item.project).filter((value) => value && value !== "unknown")
    ).size;
    const modelCount = new Set(
      [...sessions, ...usageEvents].map(modelKey).filter(Boolean)
    ).size;

    const cacheHitRate = promptTokens > 0 ? (cachedTokens / promptTokens) * 100 : 0;
    const reportedHitRate = reportedPromptTokens > 0 ? (reportedCachedTokens / reportedPromptTokens) * 100 : 0;
    const unreportedShare = promptTokens > 0 ? (unreportedPromptTokens / promptTokens) * 100 : 0;

    const border = dark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
    const surface = dark
      ? "linear-gradient(135deg, rgba(88, 166, 255, 0.07) 0%, rgba(192, 132, 252, 0.05) 55%, var(--background-secondary) 100%)"
      : "linear-gradient(135deg, rgba(37, 99, 235, 0.05) 0%, rgba(147, 51, 234, 0.04) 55%, var(--background-secondary) 100%)";

    const summary = appendElement(dv.container, "div", "", {
      attrs: { "aria-label": "Token usage summary" },
      style: {
        display: "flex",
        flexDirection: "column",
        gap: "0.9rem",
        margin: "0.5rem 0 1.5rem",
      },
    });

    if (bundle.machines.length > 1) {
      const machineRow = appendElement(summary, "div", "", {
        attrs: { role: "tablist", "aria-label": "Machine filter" },
        style: {
          display: "flex",
          flexWrap: "wrap",
          alignItems: "center",
          gap: "0.35rem",
        },
      });
      const options = [["all", "All"], ...bundle.machines.map((m) => [m, m])];
      for (const [id, label] of options) {
        const isActive = selectedMachine === id;
        const btn = appendElement(machineRow, "button", label, {
          attrs: { role: "tab", "aria-selected": String(isActive) },
          style: {
            border: `1px solid ${isActive ? (dark ? "#58a6ff" : "#2563eb") : border}`,
            padding: "0.2rem 0.62rem",
            borderRadius: "999px",
            fontSize: "0.7rem",
            fontFamily: "var(--font-monospace)",
            fontWeight: "650",
            cursor: "pointer",
            background: isActive ? (dark ? "rgba(88, 166, 255, 0.18)" : "rgba(37, 99, 235, 0.12)") : "var(--background-secondary)",
            color: isActive ? (dark ? "#93c5fd" : "#1d4ed8") : "var(--text-muted)",
            transition: "background 120ms ease, color 120ms ease, border-color 120ms ease",
          },
        });
        btn.addEventListener("click", () => {
          const map = (g.__tkcSelectedMachines = g.__tkcSelectedMachines ?? {});
          map[snapshotPath] = id;
          if (typeof g.dispatchEvent === "function" && typeof CustomEvent === "function") {
            g.dispatchEvent(new CustomEvent("tkc-machine-change", { detail: { snapshotPath, machine: id } }));
          } else {
            renderSummary(id);
          }
        });
      }
    }

    // Hero Card
    const hero = appendElement(summary, "div", "", {
      style: {
        padding: "1.25rem 1.35rem 1.15rem",
        borderRadius: "12px",
        border: `1px solid ${border}`,
        background: surface,
      },
    });

    const heroTop = appendElement(hero, "div", "", {
      style: {
        display: "flex",
        flexWrap: "wrap",
        alignItems: "center",
        justifyContent: "space-between",
        gap: "0.5rem",
      },
    });
    appendElement(heroTop, "div", "TOTAL TOKENS CONSUMED", {
      style: {
        color: "var(--text-muted)",
        fontSize: "0.7rem",
        fontWeight: "700",
        letterSpacing: "0.08em",
      },
    });

    const badges = appendElement(heroTop, "div", "", {
      style: { display: "flex", flexWrap: "wrap", gap: "0.4rem", alignItems: "center" },
    });
    if (promptTokens > 0) {
      const positiveHit = cacheHitRate > 0;
      appendElement(badges, "span", `Cache Hit ${cacheHitRate.toFixed(1)}%`, {
        attrs: {
          "aria-label": `${compact(cachedTokens)} cached / ${compact(promptTokens)} prompt tokens`,
        },
        style: {
          padding: "0.18rem 0.55rem",
          borderRadius: "999px",
          fontSize: "0.7rem",
          fontWeight: "600",
          fontVariantNumeric: "tabular-nums",
          color: positiveHit ? (dark ? "#7ee787" : "#15803d") : "var(--text-muted)",
          background: positiveHit
            ? (dark ? "rgba(46, 160, 67, 0.16)" : "rgba(22, 163, 74, 0.12)")
            : (dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)"),
        },
      });
    }
    if (unreportedPromptTokens > 0 && reportedPromptTokens > 0) {
      appendElement(
        badges,
        "span",
        `Reported ${reportedHitRate.toFixed(1)}% · ${unreportedShare.toFixed(1)}% no-cache`,
        {
          attrs: {
            "aria-label": `${compact(unreportedPromptTokens)} prompt tokens across ${unreportedModels.size} models without cache telemetry`,
          },
          style: {
            padding: "0.18rem 0.55rem",
            borderRadius: "999px",
            fontSize: "0.7rem",
            fontWeight: "600",
            fontVariantNumeric: "tabular-nums",
            color: dark ? "#f2cc60" : "#b45309",
            background: dark ? "rgba(242, 204, 96, 0.14)" : "rgba(217, 119, 6, 0.10)",
          },
        }
      );
    }
    appendElement(badges, "span", dateSpan, {
      style: {
        padding: "0.18rem 0.55rem",
        borderRadius: "999px",
        fontSize: "0.7rem",
        fontWeight: "500",
        fontVariantNumeric: "tabular-nums",
        color: "var(--text-muted)",
        background: dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)",
      },
    });

    const heroValueRow = appendElement(hero, "div", "", {
      style: {
        display: "flex",
        flexWrap: "wrap",
        alignItems: "baseline",
        gap: "0.65rem",
        marginTop: "0.45rem",
      },
    });
    appendElement(heroValueRow, "div", compact(totalTokens), {
      attrs: { "aria-label": `${number.format(totalTokens)} tokens` },
      style: {
        color: "var(--text-normal)",
        fontSize: "2.45rem",
        fontWeight: "750",
        letterSpacing: "-0.03em",
        fontVariantNumeric: "tabular-nums",
        lineHeight: "1.08",
      },
    });
    appendElement(heroValueRow, "div", `${number.format(totalTokens)} tokens`, {
      style: {
        color: "var(--text-faint)",
        fontSize: "0.8rem",
        fontFamily: "var(--font-monospace)",
        fontVariantNumeric: "tabular-nums",
      },
    });

    // KPI Grid
    const summaryGrid = appendElement(summary, "div", "", {
      style: {
        display: "grid",
        gridTemplateColumns: "repeat(auto-fit, minmax(124px, 1fr))",
        gap: "0.6rem",
      },
    });
    const avgPerDay = activeDates.size > 0 ? Math.round(totalTokens / activeDates.size) : 0;
    [
      ["Sessions", number.format(sessions.length), `${activeDates.size} active days`],
      ["Usage Events", number.format(usageEvents.length), `${compact(avgPerDay)} / day`],
      ["Tool Calls", number.format(toolEvents.length), "recorded calls"],
      ["Projects", number.format(projectCount), "tracked paths"],
      ["Models", number.format(modelCount), "distinct models"],
    ].forEach(([label, value, sub]) => {
      const metric = appendElement(summaryGrid, "div", "", {
        style: {
          minWidth: "0",
          padding: "0.8rem 0.9rem",
          borderRadius: "10px",
          border: `1px solid ${border}`,
          background: "var(--background-secondary)",
        },
      });
      appendElement(metric, "div", label, {
        style: {
          color: "var(--text-muted)",
          fontSize: "0.72rem",
          fontWeight: "600",
          lineHeight: "1.3",
        },
      });
      appendElement(metric, "div", value, {
        style: {
          marginTop: "0.3rem",
          color: "var(--text-normal)",
          fontSize: "1.22rem",
          fontWeight: "700",
          fontVariantNumeric: "tabular-nums",
          lineHeight: "1.2",
        },
      });
      appendElement(metric, "div", sub, {
        style: {
          marginTop: "0.2rem",
          color: "var(--text-faint)",
          fontSize: "0.68rem",
          fontVariantNumeric: "tabular-nums",
        },
      });
    });

    // S1: Agent Sparkline Bento Cards
    const rankedAgents = [...agentMap.entries()]
      .filter(([, info]) => info.tokens > 0)
      .sort((a, b) => b[1].tokens - a[1].tokens);

    if (rankedAgents.length > 0) {
      const agentWrap = appendElement(summary, "div", "", {
        style: { display: "flex", flexDirection: "column", gap: "0.55rem" },
      });
      appendElement(agentWrap, "div", "BY AGENT · 14D SPARKLINE", {
        style: {
          color: "var(--text-muted)",
          fontSize: "0.7rem",
          fontWeight: "700",
          letterSpacing: "0.08em",
        },
      });
      const agentGrid = appendElement(agentWrap, "div", "", {
        style: {
          display: "grid",
          gridTemplateColumns: "repeat(auto-fit, minmax(185px, 1fr))",
          gap: "0.65rem",
        },
      });

      rankedAgents.forEach(([source, info], idx) => {
        const meta = SOURCE_META[source] ?? { label: source, dark: "#8b949e", light: "#64748b" };
        const accent = dark ? meta.dark : meta.light;
        const sparkVals = recent14Keys.map((k) => info.byDay.get(k) ?? 0);

        const card = appendElement(agentGrid, "div", "", {
          style: {
            padding: "0.9rem 1rem 0.75rem",
            borderRadius: "12px",
            border: `1px solid ${border}`,
            background: "var(--background-primary)",
            display: "flex",
            flexDirection: "column",
            gap: "0.45rem",
          },
        });
        const head = appendElement(card, "div", "", {
          style: { display: "flex", justifyContent: "space-between", alignItems: "center", gap: "0.5rem" },
        });
        const nameWrap = appendElement(head, "div", "", {
          style: { display: "inline-flex", alignItems: "center", gap: "0.4rem", minWidth: "0" },
        });
        appendElement(nameWrap, "span", "", {
          style: { width: "9px", height: "9px", borderRadius: "3px", background: accent, flexShrink: "0" },
        });
        appendElement(nameWrap, "span", meta.label, {
          style: { color: "var(--text-normal)", fontSize: "0.84rem", fontWeight: "650" },
        });
        appendElement(head, "span", percentage(info.tokens, totalTokens), {
          style: {
            color: "var(--text-muted)",
            fontSize: "0.72rem",
            fontFamily: "var(--font-monospace)",
            fontVariantNumeric: "tabular-nums",
          },
        });

        const mid = appendElement(card, "div", "", {
          style: { display: "flex", justifyContent: "space-between", alignItems: "baseline", gap: "0.5rem" },
        });
        appendElement(mid, "span", compact(info.tokens), {
          style: {
            color: "var(--text-normal)",
            fontSize: "1.18rem",
            fontWeight: "750",
            fontVariantNumeric: "tabular-nums",
          },
        });
        let agentHitLabel = `${number.format(info.sessions.size)} sessions`;
        if (info.prompt > 0) {
          const agentHit = (info.cached / info.prompt) * 100;
          if (info.reportedPrompt > 0 && info.unreportedPrompt > 0) {
            const repHit = (info.reportedCached / info.reportedPrompt) * 100;
            agentHitLabel = `${number.format(info.sessions.size)} sess · ${agentHit.toFixed(1)}% hit (${repHit.toFixed(1)}% rep)`;
          } else {
            agentHitLabel = `${number.format(info.sessions.size)} sess · ${agentHit.toFixed(1)}% hit`;
          }
        }
        appendElement(mid, "span", agentHitLabel, {
          style: {
            color: "var(--text-faint)",
            fontSize: "0.7rem",
            fontVariantNumeric: "tabular-nums",
          },
        });

        const sparkBox = appendElement(card, "div", "", { style: { marginTop: "0.15rem" } });
        sparkBox.innerHTML = sparklineSvg(sparkVals, accent, `tkc-ag-sp-${idx}`);
      });
    }

    const shardSuffix = bundle.shardCount > 0
      ? ` (+${bundle.shardCount} shard${bundle.shardCount === 1 ? "" : "s"} · ${selectedMachine === "all" ? "All machines" : selectedMachine})`
      : "";
    appendElement(summary, "div", `Snapshot · ${displayPath(snapshotPath)}${shardSuffix}`, {
      style: {
        overflow: "hidden",
        color: "var(--text-faint)",
        fontSize: "0.72rem",
        lineHeight: "1.4",
        textOverflow: "ellipsis",
        whiteSpace: "nowrap",
      },
    });
  };

  mountMachineView(bundle, snapshotPath, renderSummary);
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```

## Recent Days

```dataviewjs
const snapshotPath = "__TOKENCHECK_SNAPSHOT_PATH__";
const number = new Intl.NumberFormat("en-US");
const compactNumber = new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 });

function isLegacyCodexEvent(event = {}) {
  return String(event.source ?? "").toLowerCase() === "codex"
    && Boolean(event.session_id)
    && event.event_id === event.session_id;
}

function usagePromptParts(event = {}) {
  const u = event.usage ?? {};
  const cached = u.cached_input || 0;
  const cacheWrite = u.cache_creation_input || 0;
  const rawInput = u.input || 0;
  const uncachedInput = isLegacyCodexEvent(event) ? Math.max(0, rawInput - cached) : rawInput;
  const promptTotal = uncachedInput + cached + cacheWrite;
  return { uncachedInput, cached, cacheWrite, promptTotal };
}

function tokenTotal(usage = {}, event = null) {
  if (usage.total) return usage.total;
  const { promptTotal } = event
    ? usagePromptParts(event)
    : { promptTotal: (usage.input || 0) + (usage.cached_input || 0) + (usage.cache_creation_input || 0) };
  return promptTotal + (usage.output || 0) + (usage.reasoning_output || 0);
}

async function loadSnapshotBundle(basePath) {
  const g = typeof window !== "undefined" ? window : globalThis;
  if (g.__tkcHelpers?.loadSnapshotBundle) return g.__tkcHelpers.loadSnapshotBundle(basePath);
  const raw = await app.vault.adapter.read(basePath);
  const parsed = JSON.parse(raw);
  const machineData = {
    sessions: parsed.sessions ?? [],
    usage_events: parsed.usage_events ?? [],
    tool_events: parsed.tool_events ?? [],
  };
  return { merged: machineData, byMachine: new Map([["Local", machineData]]), machines: ["Local"], shardCount: 0, fileCount: 1 };
}

function selectBundleData(bundle, selected) {
  return selected === "all" ? bundle.merged : (bundle.byMachine.get(selected) ?? bundle.merged);
}

function mountMachineView(bundle, basePath, renderFn) {
  const g = typeof window !== "undefined" ? window : globalThis;
  const current = () => {
    const selected = g.__tkcSelectedMachines?.[basePath] ?? "all";
    return selected !== "all" && bundle.byMachine.has(selected) ? selected : "all";
  };
  if (dv.container.__tkcMachineListener && typeof g.removeEventListener === "function") {
    g.removeEventListener("tkc-machine-change", dv.container.__tkcMachineListener);
  }
  const listener = (ev) => {
    if (dv.container.isConnected === false) {
      if (typeof g.removeEventListener === "function") g.removeEventListener("tkc-machine-change", listener);
      return;
    }
    if (ev?.detail?.snapshotPath === basePath) renderFn(current());
  };
  dv.container.__tkcMachineListener = listener;
  if (typeof g.addEventListener === "function") g.addEventListener("tkc-machine-change", listener);
  renderFn(current());
}

function compact(value) {
  return compactNumber.format(value || 0);
}

function appendElement(parent, tag, text = "", options = {}) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  for (const [name, value] of Object.entries(options.attrs ?? {})) element.setAttribute(name, value);
  Object.assign(element.style, options.style ?? {});
  parent.appendChild(element);
  return element;
}

function localDateString(date) {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

function addDays(date, amount) {
  const next = new Date(date);
  next.setDate(next.getDate() + amount);
  return next;
}

function percentile(sortedValues, ratio) {
  if (sortedValues.length === 0) return 0;
  return sortedValues[Math.min(sortedValues.length - 1, Math.floor((sortedValues.length - 1) * ratio))];
}

function smoothPath(points) {
  if (points.length < 2) return "";
  let d = `M ${points[0][0].toFixed(1)} ${points[0][1].toFixed(1)}`;
  for (let i = 0; i < points.length - 1; i++) {
    const p0 = points[Math.max(0, i - 1)];
    const p1 = points[i];
    const p2 = points[i + 1];
    const p3 = points[Math.min(points.length - 1, i + 2)];
    const cp1x = p1[0] + (p2[0] - p0[0]) / 6;
    const cp1y = p1[1] + (p2[1] - p0[1]) / 6;
    const cp2x = p2[0] - (p3[0] - p1[0]) / 6;
    const cp2y = p2[1] - (p3[1] - p1[1]) / 6;
    d += ` C ${cp1x.toFixed(1)} ${cp1y.toFixed(1)}, ${cp2x.toFixed(1)} ${cp2y.toFixed(1)}, ${p2[0].toFixed(1)} ${p2[1].toFixed(1)}`;
  }
  return d;
}

try {
  const bundle = await loadSnapshotBundle(snapshotPath);

  const renderRecentDays = (selectedMachine) => {
    dv.container.innerHTML = "";
    const data = selectBundleData(bundle, selectedMachine);
    const dailyTokens = new Map();
    const dailyCached = new Map();
    const dailyPrompt = new Map();
    const dailySessions = new Map();

    for (const event of data.usage_events ?? []) {
      if (!event.date || event.date === "unknown") continue;
      const { cached, promptTotal } = usagePromptParts(event);
      dailyTokens.set(event.date, (dailyTokens.get(event.date) ?? 0) + tokenTotal(event.usage, event));
      dailyCached.set(event.date, (dailyCached.get(event.date) ?? 0) + cached);
      dailyPrompt.set(event.date, (dailyPrompt.get(event.date) ?? 0) + promptTotal);
    }

    for (const session of data.sessions ?? []) {
      if (!session.date || session.date === "unknown") continue;
      const ids = dailySessions.get(session.date) ?? new Set();
      ids.add(`${session.source}:${session.session_id}`);
      dailySessions.set(session.date, ids);
    }

    if (dailyTokens.size === 0) {
      dv.paragraph("No daily usage found.");
      return;
    }
    const today = new Date();
    today.setHours(0, 0, 0, 0);
    const rangeStart = addDays(today, -364);
    const gridStart = addDays(rangeStart, -rangeStart.getDay());
    const gridEnd = addDays(today, 6 - today.getDay());
    const cells = [];

    for (let date = new Date(gridStart); date <= gridEnd; date = addDays(date, 1)) {
      const key = localDateString(date);
      const inRange = date >= rangeStart && date <= today;
      cells.push({
        date: new Date(date),
        key,
        inRange,
        tokens: inRange ? (dailyTokens.get(key) ?? 0) : 0,
        cached: inRange ? (dailyCached.get(key) ?? 0) : 0,
        prompt: inRange ? (dailyPrompt.get(key) ?? 0) : 0,
        sessions: inRange ? (dailySessions.get(key)?.size ?? 0) : 0,
      });
    }

    const inRangeCells = cells.filter((cell) => cell.inRange);
    const positiveValues = inRangeCells
      .filter((cell) => cell.tokens > 0)
      .map((cell) => cell.tokens)
      .sort((a, b) => a - b);
    const thresholds = [
      percentile(positiveValues, 0.25),
      percentile(positiveValues, 0.5),
      percentile(positiveValues, 0.75),
    ];
    const levelFor = (tokens) => {
      if (tokens <= 0) return 0;
      if (tokens <= thresholds[0]) return 1;
      if (tokens <= thresholds[1]) return 2;
      if (tokens <= thresholds[2]) return 3;
      return 4;
    };

    let peakCell = inRangeCells[0];
    let bestStreak = 0;
    let runningStreak = 0;
    for (const cell of inRangeCells) {
      if (cell.tokens > (peakCell?.tokens ?? 0)) peakCell = cell;
      if (cell.tokens > 0) {
        runningStreak += 1;
        if (runningStreak > bestStreak) bestStreak = runningStreak;
      } else {
        runningStreak = 0;
      }
    }

    const dark = document.body.classList.contains("theme-dark");
    const colors = dark
      ? ["#161b22", "#0e4429", "#006d32", "#26a641", "#39d353"]
      : ["#ebedf0", "#9be9a8", "#40c463", "#30a14e", "#216e39"];
    const totalLineColor = dark ? "#58a6ff" : "#2563eb";
    const cachedLineColor = dark ? "#56d364" : "#16a34a";
    const mutedCell = dark ? "#0d1117" : "#f6f8fa";
    const borderColor = dark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
    const cellBorder = dark ? "rgba(255, 255, 255, 0.05)" : "rgba(27, 31, 35, 0.06)";
    const pillBg = dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)";
    const cellSize = 11;
    const gap = 3;
    const weekWidth = cellSize + gap;
    const weekCount = Math.ceil(cells.length / 7);
    const heatmapWidth = weekCount * weekWidth - gap;
    const activeDays = positiveValues.length;
    const rangeTokens = inRangeCells.reduce((sum, cell) => sum + cell.tokens, 0);

    const section = appendElement(dv.container, "div", "", {
      style: {
        width: "100%",
        maxWidth: "100%",
        minWidth: "0",
        overflow: "hidden",
        boxSizing: "border-box",
        margin: "0.5rem 0 1.5rem",
        padding: "1.1rem 1.15rem 1rem",
        border: `1px solid ${borderColor}`,
        borderRadius: "12px",
        background: "var(--background-primary)",
      },
    });

    const header = appendElement(section, "div", "", {
      style: {
        display: "flex",
        flexWrap: "wrap",
        justifyContent: "space-between",
        alignItems: "center",
        gap: "0.5rem 1rem",
        marginBottom: "0.85rem",
      },
    });
    appendElement(
      header,
      "div",
      `${rangeStart.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" })} – ${today.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" })}`,
      {
        attrs: { "aria-label": "Heatmap date range" },
        style: { color: "var(--text-normal)", fontSize: "0.84rem", fontWeight: "650" },
      }
    );

    const pills = appendElement(header, "div", "", {
      style: { display: "flex", flexWrap: "wrap", gap: "0.4rem" },
    });
    [
      `${number.format(activeDays)} active days`,
      `Peak ${compact(peakCell?.tokens ?? 0)}`,
      `Streak ${bestStreak}d`,
      `${compact(rangeTokens)} tokens`,
    ].forEach((label) => {
      appendElement(pills, "span", label, {
        style: {
          padding: "0.18rem 0.55rem",
          borderRadius: "999px",
          fontSize: "0.7rem",
          fontWeight: "600",
          fontVariantNumeric: "tabular-nums",
          color: "var(--text-muted)",
          background: pillBg,
        },
      });
    });

    const scroller = appendElement(section, "div", "", {
      style: {
        width: "100%",
        maxWidth: "100%",
        minWidth: "0",
        overflowX: "auto",
        overflowY: "hidden",
        paddingBottom: "0.35rem",
      },
    });
    const chart = appendElement(scroller, "div", "", {
      attrs: { role: "img", "aria-label": "Daily token usage heatmap for the last year" },
      style: {
        display: "grid",
        gridTemplateColumns: `30px ${heatmapWidth}px`,
        gridTemplateRows: `18px ${7 * cellSize + 6 * gap}px`,
        columnGap: "7px",
        width: `${30 + 7 + heatmapWidth}px`,
        minWidth: "max-content",
      },
    });

    appendElement(chart, "div");
    const months = appendElement(chart, "div", "", {
      style: { position: "relative", height: "18px", fontSize: "10px", color: "var(--text-muted)" },
    });
    const seenMonths = new Set();
    for (const cell of cells) {
      if (!cell.inRange || cell.date.getDate() !== 1) continue;
      const monthKey = `${cell.date.getFullYear()}-${cell.date.getMonth()}`;
      if (seenMonths.has(monthKey)) continue;
      seenMonths.add(monthKey);
      const dayOffset = Math.round((cell.date - gridStart) / 86400000);
      const weekIndex = Math.floor(dayOffset / 7);
      appendElement(months, "span", cell.date.toLocaleDateString(undefined, { month: "short" }), {
        style: { position: "absolute", left: `${weekIndex * weekWidth}px`, whiteSpace: "nowrap" },
      });
    }

    const weekdays = appendElement(chart, "div", "", {
      style: {
        display: "grid",
        gridTemplateRows: `repeat(7, ${cellSize}px)`,
        rowGap: `${gap}px`,
        color: "var(--text-muted)",
        fontSize: "9px",
        lineHeight: `${cellSize}px`,
      },
    });
    ["", "Mon", "", "Wed", "", "Fri", ""].forEach((label) => appendElement(weekdays, "span", label));

    const grid = appendElement(chart, "div", "", {
      style: {
        display: "grid",
        gridAutoFlow: "column",
        gridTemplateRows: `repeat(7, ${cellSize}px)`,
        gridAutoColumns: `${cellSize}px`,
        gap: `${gap}px`,
      },
    });

    const footer = appendElement(section, "div", "", {
      style: {
        display: "flex",
        flexWrap: "wrap",
        justifyContent: "space-between",
        alignItems: "center",
        gap: "0.5rem 1rem",
        marginTop: "0.65rem",
      },
    });
    const detailsLine = appendElement(footer, "div", "", {
      attrs: { "aria-live": "polite" },
      style: {
        minHeight: "1.4em",
        color: "var(--text-muted)",
        fontSize: "0.78em",
        fontVariantNumeric: "tabular-nums",
        lineHeight: "1.4",
      },
    });
    const dateLabelFor = (cell) => cell.date.toLocaleDateString(undefined, {
      weekday: "short",
      month: "short",
      day: "numeric",
      year: "numeric",
    });
    const detailsFor = (cell) => {
      const dateLabel = dateLabelFor(cell);
      if (!cell.inRange) return `${dateLabel} · Outside displayed range`;
      const sessionLabel = cell.sessions === 1 ? "session" : "sessions";
      return `${dateLabel} · ${compact(cell.tokens)} tokens · ${number.format(cell.sessions)} ${sessionLabel}`;
    };
    const defaultCell = cells.find((cell) => cell.key === localDateString(today)) ?? cells[cells.length - 1];
    const showDetails = (cell) => {
      detailsLine.textContent = detailsFor(cell);
    };
    showDetails(defaultCell);

    for (const cell of cells) {
      const level = levelFor(cell.tokens);
      const cellDetails = detailsFor(cell);
      const cellElement = appendElement(grid, "span", "", {
        attrs: { "aria-label": cellDetails },
        style: {
          width: `${cellSize}px`,
          height: `${cellSize}px`,
          boxSizing: "border-box",
          borderRadius: "3px",
          border: `1px solid ${cellBorder}`,
          background: cell.inRange ? colors[level] : mutedCell,
          cursor: "default",
          transition: "transform 100ms ease",
        },
      });
      cellElement.addEventListener("mouseenter", () => {
        cellElement.style.transform = "scale(1.18)";
        showDetails(cell);
      });
      cellElement.addEventListener("mouseleave", () => {
        cellElement.style.transform = "scale(1)";
      });
    }
    grid.addEventListener("mouseleave", () => showDetails(defaultCell));

    const legend = appendElement(footer, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        gap: "4px",
        marginLeft: "auto",
        color: "var(--text-muted)",
        fontSize: "10px",
      },
    });
    appendElement(legend, "span", "Less", { style: { marginRight: "2px" } });
    colors.forEach((color) => appendElement(legend, "span", "", {
      style: {
        width: `${cellSize}px`,
        height: `${cellSize}px`,
        borderRadius: "3px",
        border: `1px solid ${cellBorder}`,
        background: color,
      },
    }));
    appendElement(legend, "span", "More", { style: { marginLeft: "2px" } });

    // D2: Dual Smooth Spline Area Chart (Total vs Cached) with 14D / 30D / 90D toggle
    const trendWrap = appendElement(section, "div", "", {
      style: {
        marginTop: "1rem",
        paddingTop: "0.95rem",
        borderTop: `1px solid ${borderColor}`,
      },
    });

    const trendTop = appendElement(trendWrap, "div", "", {
      style: {
        display: "flex",
        flexWrap: "wrap",
        justifyContent: "space-between",
        alignItems: "center",
        gap: "0.5rem",
        marginBottom: "0.55rem",
      },
    });

    const legendGroup = appendElement(trendTop, "div", "", {
      style: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: "0.85rem", fontSize: "0.74rem" },
    });
    [
      ["Total", totalLineColor],
      ["Cached", cachedLineColor],
    ].forEach(([name, col]) => {
      const item = appendElement(legendGroup, "span", "", {
        style: { display: "inline-flex", alignItems: "center", gap: "0.35rem", color: "var(--text-muted)", fontWeight: "600" },
      });
      appendElement(item, "span", "", {
        style: { width: "8px", height: "8px", borderRadius: "50%", background: col },
      });
      appendElement(item, "span", name);
    });

    const rightCtrl = appendElement(trendTop, "div", "", {
      style: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: "0.65rem" },
    });
    const trendReadout = appendElement(rightCtrl, "span", "", {
      attrs: { "aria-live": "polite" },
      style: {
        color: "var(--text-muted)",
        fontSize: "0.74rem",
        fontFamily: "var(--font-monospace)",
        fontVariantNumeric: "tabular-nums",
      },
    });
    const rangeBar = appendElement(rightCtrl, "div", "", {
      style: {
        display: "inline-flex",
        gap: "2px",
        padding: "2px",
        borderRadius: "8px",
        border: `1px solid ${borderColor}`,
        background: "var(--background-secondary)",
      },
    });

    const chartHost = appendElement(trendWrap, "div", "", { style: { width: "100%" } });
    let activeDaysWindow = 14;
    const rangeButtons = [];

    function renderSpline(windowDays) {
      activeDaysWindow = windowDays;
      rangeButtons.forEach(({ btn, days }) => {
        const isActive = days === windowDays;
        btn.style.background = isActive ? totalLineColor : "transparent";
        btn.style.color = isActive ? "#ffffff" : "var(--text-muted)";
      });

      const slice = inRangeCells.slice(-windowDays);
      const maxVal = Math.max(...slice.map((c) => c.tokens), 1);
      const sumVal = slice.reduce((s, c) => s + c.tokens, 0);
      const cachedSum = slice.reduce((s, c) => s + c.cached, 0);
      const promptSum = slice.reduce((s, c) => s + c.prompt, 0);
      const windowHit = promptSum > 0 ? ` (${((cachedSum / promptSum) * 100).toFixed(1)}%)` : "";
      const defaultSummary = `${windowDays}D · Total ${compact(sumVal)} · Cached ${compact(cachedSum)}${windowHit}`;
      trendReadout.textContent = defaultSummary;

      const W = 760, H = 195, padL = 46, padR = 14, padT = 16, padB = 26;
      const plotW = W - padL - padR;
      const plotH = H - padT - padB;
      const ptsTotal = slice.map((c, i) => [
        padL + (i / Math.max(slice.length - 1, 1)) * plotW,
        padT + plotH - (c.tokens / maxVal) * plotH,
      ]);
      const ptsCached = slice.map((c, i) => [
        padL + (i / Math.max(slice.length - 1, 1)) * plotW,
        padT + plotH - (c.cached / maxVal) * plotH,
      ]);

      const totalPath = smoothPath(ptsTotal);
      const totalArea = `${totalPath} L ${ptsTotal[ptsTotal.length - 1][0].toFixed(1)} ${padT + plotH} L ${ptsTotal[0][0].toFixed(1)} ${padT + plotH} Z`;
      const cachedPath = smoothPath(ptsCached);
      const cachedArea = `${cachedPath} L ${ptsCached[ptsCached.length - 1][0].toFixed(1)} ${padT + plotH} L ${ptsCached[0][0].toFixed(1)} ${padT + plotH} Z`;

      const yTicks = [0, 0.5, 1].map((r) => {
        const y = padT + plotH - r * plotH;
        return `<line x1="${padL}" y1="${y.toFixed(1)}" x2="${W - padR}" y2="${y.toFixed(1)}" stroke="${borderColor}" stroke-dasharray="3 4" />
          <text x="${padL - 7}" y="${(y + 3.5).toFixed(1)}" text-anchor="end" fill="var(--text-faint)" font-size="10" font-family="var(--font-monospace)">${compact(Math.round(maxVal * r))}</text>`;
      }).join("");

      const xStep = Math.max(1, Math.floor(slice.length / 6));
      const xTicks = slice.map((c, i) => {
        if (i !== 0 && i !== slice.length - 1 && i % xStep !== 0) return "";
        const label = `${c.date.getMonth() + 1}/${c.date.getDate()}`;
        return `<text x="${ptsTotal[i][0].toFixed(1)}" y="${H - 5}" text-anchor="middle" fill="var(--text-faint)" font-size="10" font-family="var(--font-monospace)">${label}</text>`;
      }).join("");

      chartHost.innerHTML = `<svg viewBox="0 0 ${W} ${H}" style="width:100%;height:auto;display:block;user-select:none">
        <defs>
          <linearGradient id="tkc-days-total" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="${totalLineColor}" stop-opacity="0.30" />
            <stop offset="100%" stop-color="${totalLineColor}" stop-opacity="0.0" />
          </linearGradient>
          <linearGradient id="tkc-days-cached" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="${cachedLineColor}" stop-opacity="0.22" />
            <stop offset="100%" stop-color="${cachedLineColor}" stop-opacity="0.0" />
          </linearGradient>
        </defs>
        ${yTicks}
        ${xTicks}
        <path d="${totalArea}" fill="url(#tkc-days-total)" />
        <path d="${totalPath}" fill="none" stroke="${totalLineColor}" stroke-width="2.4" stroke-linecap="round" />
        <path d="${cachedArea}" fill="url(#tkc-days-cached)" />
        <path d="${cachedPath}" fill="none" stroke="${cachedLineColor}" stroke-width="1.9" stroke-dasharray="5 4" stroke-linecap="round" />
        <line data-role="cross" x1="0" y1="${padT}" x2="0" y2="${padT + plotH}" stroke="var(--text-faint)" stroke-dasharray="3 3" opacity="0" />
        <circle data-role="dot-total" cx="0" cy="0" r="4.5" fill="${totalLineColor}" stroke="var(--background-primary)" stroke-width="2" opacity="0" />
        <circle data-role="dot-cached" cx="0" cy="0" r="3.8" fill="${cachedLineColor}" stroke="var(--background-primary)" stroke-width="2" opacity="0" />
        <rect data-role="overlay" x="${padL}" y="${padT}" width="${plotW}" height="${plotH}" fill="transparent" />
      </svg>`;

      const svg = chartHost.querySelector("svg");
      const overlay = svg.querySelector('[data-role="overlay"]');
      const cross = svg.querySelector('[data-role="cross"]');
      const dotT = svg.querySelector('[data-role="dot-total"]');
      const dotC = svg.querySelector('[data-role="dot-cached"]');

      overlay.addEventListener("mousemove", (event) => {
        const rect = svg.getBoundingClientRect();
        const svgX = ((event.clientX - rect.left) / rect.width) * W;
        const ratio = Math.max(0, Math.min(1, (svgX - padL) / plotW));
        const idx = Math.round(ratio * (slice.length - 1));
        const c = slice[idx];
        const [x, y] = ptsTotal[idx];
        cross.setAttribute("x1", x);
        cross.setAttribute("x2", x);
        cross.setAttribute("opacity", "0.75");
        dotT.setAttribute("cx", x);
        dotT.setAttribute("cy", y);
        dotT.setAttribute("opacity", "1");
        dotC.setAttribute("cx", ptsCached[idx][0]);
        dotC.setAttribute("cy", ptsCached[idx][1]);
        dotC.setAttribute("opacity", "1");
        const dayHit = c.prompt > 0 ? ` (${((c.cached / c.prompt) * 100).toFixed(1)}%)` : "";
        trendReadout.textContent = `${c.key} · Total ${compact(c.tokens)} · Cached ${compact(c.cached)}${dayHit} · ${c.sessions} sess`;
      });
      overlay.addEventListener("mouseleave", () => {
        cross.setAttribute("opacity", "0");
        dotT.setAttribute("opacity", "0");
        dotC.setAttribute("opacity", "0");
        trendReadout.textContent = defaultSummary;
      });
    }

    [14, 30, 90].forEach((days) => {
      const btn = appendElement(rangeBar, "button", `${days}D`, {
        style: {
          border: "none",
          padding: "0.18rem 0.48rem",
          borderRadius: "6px",
          fontSize: "0.68rem",
          fontFamily: "var(--font-monospace)",
          fontWeight: "650",
          cursor: "pointer",
          transition: "background 120ms ease, color 120ms ease",
        },
      });
      btn.addEventListener("click", () => renderSpline(days));
      rangeButtons.push({ btn, days });
    });

    renderSpline(activeDaysWindow);
  };

  mountMachineView(bundle, snapshotPath, renderRecentDays);
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```

## Top Models

```dataviewjs
const snapshotPath = "__TOKENCHECK_SNAPSHOT_PATH__";

function isLegacyCodexEvent(event = {}) {
  return String(event.source ?? "").toLowerCase() === "codex"
    && Boolean(event.session_id)
    && event.event_id === event.session_id;
}

function tokenTotal(usage = {}, event = null) {
  if (usage.total) return usage.total;
  const cached = usage.cached_input ?? 0;
  const rawInput = usage.input ?? 0;
  const uncachedInput = event && isLegacyCodexEvent(event) ? Math.max(0, rawInput - cached) : rawInput;
  return uncachedInput + cached + (usage.cache_creation_input ?? 0) + (usage.output ?? 0) + (usage.reasoning_output ?? 0);
}

async function loadSnapshotBundle(basePath) {
  const g = typeof window !== "undefined" ? window : globalThis;
  if (g.__tkcHelpers?.loadSnapshotBundle) return g.__tkcHelpers.loadSnapshotBundle(basePath);
  const raw = await app.vault.adapter.read(basePath);
  const parsed = JSON.parse(raw);
  const machineData = {
    sessions: parsed.sessions ?? [],
    usage_events: parsed.usage_events ?? [],
    tool_events: parsed.tool_events ?? [],
  };
  return { merged: machineData, byMachine: new Map([["Local", machineData]]), machines: ["Local"], shardCount: 0, fileCount: 1 };
}

function selectBundleData(bundle, selected) {
  return selected === "all" ? bundle.merged : (bundle.byMachine.get(selected) ?? bundle.merged);
}

function mountMachineView(bundle, basePath, renderFn) {
  const g = typeof window !== "undefined" ? window : globalThis;
  const current = () => {
    const selected = g.__tkcSelectedMachines?.[basePath] ?? "all";
    return selected !== "all" && bundle.byMachine.has(selected) ? selected : "all";
  };
  if (dv.container.__tkcMachineListener && typeof g.removeEventListener === "function") {
    g.removeEventListener("tkc-machine-change", dv.container.__tkcMachineListener);
  }
  const listener = (ev) => {
    if (dv.container.isConnected === false) {
      if (typeof g.removeEventListener === "function") g.removeEventListener("tkc-machine-change", listener);
      return;
    }
    if (ev?.detail?.snapshotPath === basePath) renderFn(current());
  };
  dv.container.__tkcMachineListener = listener;
  if (typeof g.addEventListener === "function") g.addEventListener("tkc-machine-change", listener);
  renderFn(current());
}

async function loadSnapshotBundle(basePath) {
  const g = typeof window !== "undefined" ? window : globalThis;
  if (g.__tkcHelpers?.loadSnapshotBundle) return g.__tkcHelpers.loadSnapshotBundle(basePath);
  const raw = await app.vault.adapter.read(basePath);
  const parsed = JSON.parse(raw);
  const machineData = {
    sessions: parsed.sessions ?? [],
    usage_events: parsed.usage_events ?? [],
    tool_events: parsed.tool_events ?? [],
  };
  return { merged: machineData, byMachine: new Map([["Local", machineData]]), machines: ["Local"], shardCount: 0, fileCount: 1 };
}

function selectBundleData(bundle, selected) {
  return selected === "all" ? bundle.merged : (bundle.byMachine.get(selected) ?? bundle.merged);
}

function mountMachineView(bundle, basePath, renderFn) {
  const g = typeof window !== "undefined" ? window : globalThis;
  const current = () => {
    const selected = g.__tkcSelectedMachines?.[basePath] ?? "all";
    return selected !== "all" && bundle.byMachine.has(selected) ? selected : "all";
  };
  if (dv.container.__tkcMachineListener && typeof g.removeEventListener === "function") {
    g.removeEventListener("tkc-machine-change", dv.container.__tkcMachineListener);
  }
  const listener = (ev) => {
    if (dv.container.isConnected === false) {
      if (typeof g.removeEventListener === "function") g.removeEventListener("tkc-machine-change", listener);
      return;
    }
    if (ev?.detail?.snapshotPath === basePath) renderFn(current());
  };
  dv.container.__tkcMachineListener = listener;
  if (typeof g.addEventListener === "function") g.addEventListener("tkc-machine-change", listener);
  renderFn(current());
}

function modelName(model = "") {
  const normalized = String(model).trim();
  if (!normalized || normalized === "unknown") return normalized;
  const parts = normalized.split("/").map((part) => part.trim()).filter(Boolean);
  return parts[parts.length - 1] ?? normalized;
}

function compact(value) {
  return new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 }).format(value || 0);
}

function percentage(value, total) {
  if (!total || !value) return "0%";
  const share = (value / total) * 100;
  return share < 0.1 ? "<0.1%" : `${share.toFixed(1)}%`;
}

function appendElement(parent, tag, text = "", options = {}) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  for (const [name, value] of Object.entries(options.attrs ?? {})) element.setAttribute(name, value);
  Object.assign(element.style, options.style ?? {});
  parent.appendChild(element);
  return element;
}

const SOURCE_COLORS = {
  claude: { dark: "#f0a060", light: "#d97736" },
  codex: { dark: "#58a6ff", light: "#2563eb" },
  opencode: { dark: "#56d364", light: "#16a34a" },
  pi: { dark: "#f2cc60", light: "#ca8a04" },
  kimi: { dark: "#39c5cf", light: "#0891b2" },
  antigravity: { dark: "#c084fc", light: "#9333ea" },
};

try {
  const bundle = await loadSnapshotBundle(snapshotPath);
  const dark = document.body.classList.contains("theme-dark");
  const borderColor = dark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
  const trackBg = dark ? "rgba(255, 255, 255, 0.1)" : "rgba(15, 23, 42, 0.1)";
  const pillBg = dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)";
  const accentBtn = dark ? "#58a6ff" : "#2563eb";
  const palette = dark
    ? ["#58a6ff", "#56d364", "#c084fc", "#f2cc60", "#ff7b72", "#39c5cf", "#ffa657", "#db61a2"]
    : ["#2563eb", "#16a34a", "#9333ea", "#d97706", "#e11d48", "#0891b2", "#ea580c", "#db2777"];

  const renderTopModels = (selectedMachine) => {
    dv.container.innerHTML = "";
    const data = selectBundleData(bundle, selectedMachine);
    const pairMap = new Map();
    for (const event of data.usage_events ?? []) {
      const src = String(event.source ?? "").trim().toLowerCase();
      const model = modelName(event.model);
      if (!src || !model || model.includes("unknown")) continue;
      const key = `${src}::${model}`;
      pairMap.set(key, (pairMap.get(key) ?? 0) + tokenTotal(event.usage, event));
    }

    const allItems = [...pairMap.entries()]
      .map(([key, tokens]) => {
        const [source, model] = key.split("::");
        return { source, model, tokens };
      })
      .filter((item) => item.tokens > 0)
      .sort((a, b) => b.tokens - a.tokens);

    const total = allItems.reduce((sum, item) => sum + item.tokens, 0);
    if (allItems.length === 0 || total <= 0) {
      dv.paragraph("No model usage data found.");
      return;
    }
    const colorOfSource = (src, idx) => {
      const tone = SOURCE_COLORS[src];
      return tone ? (dark ? tone.dark : tone.light) : palette[idx % palette.length];
    };

    const card = appendElement(dv.container, "div", "", {
      attrs: { role: "group", "aria-label": "Top models distribution" },
      style: {
        width: "100%",
        boxSizing: "border-box",
        margin: "0.5rem 0 1.5rem",
        padding: "1.1rem 1.2rem 1rem",
        borderRadius: "12px",
        border: `1px solid ${borderColor}`,
        background: "var(--background-primary)",
      },
    });

    const header = appendElement(card, "div", "", {
      style: {
        display: "flex",
        flexWrap: "wrap",
        justifyContent: "space-between",
        alignItems: "center",
        gap: "0.5rem",
        marginBottom: "0.85rem",
      },
    });
    const leftHead = appendElement(header, "div", "", {
      style: { display: "inline-flex", alignItems: "center", gap: "0.5rem" },
    });
    appendElement(leftHead, "span", "AGENT → MODEL", {
      style: { color: "var(--text-muted)", fontSize: "0.7rem", fontWeight: "700", letterSpacing: "0.08em" },
    });
    const readout = appendElement(leftHead, "span", `Total ${compact(total)} · ${allItems.length} models`, {
      attrs: { "aria-live": "polite" },
      style: {
        color: "var(--text-normal)",
        fontSize: "0.75rem",
        fontFamily: "var(--font-monospace)",
        fontVariantNumeric: "tabular-nums",
      },
    });

    const switcher = appendElement(header, "div", "", {
      style: {
        display: "inline-flex",
        gap: "2px",
        padding: "2px",
        borderRadius: "8px",
        border: `1px solid ${borderColor}`,
        background: "var(--background-secondary)",
      },
    });

    const body = appendElement(card, "div", "", { style: { width: "100%" } });
    const modeButtons = [];
    let activeMode = "sankey";

    function renderSankey() {
      const topLimit = 8;
      const shown = allItems.slice(0, topLimit);
      const rest = allItems.slice(topLimit);
      const items = [...shown];
      if (rest.length > 0) {
        const bySrc = new Map();
        for (const r of rest) bySrc.set(r.source, (bySrc.get(r.source) ?? 0) + r.tokens);
        for (const [src, tokens] of bySrc.entries()) {
          items.push({ source: src, model: `Other (${rest.length})`, tokens, isOther: true });
        }
      }

      // Group right nodes by model name
      const modelOrder = [];
      const modelMap = new Map();
      items.forEach((it, idx) => {
        const mKey = it.model;
        if (!modelMap.has(mKey)) {
          const obj = { model: mKey, tokens: 0, color: it.isOther ? (dark ? "#6e7681" : "#94a3b8") : palette[idx % palette.length] };
          modelMap.set(mKey, obj);
          modelOrder.push(obj);
        }
        modelMap.get(mKey).tokens += it.tokens;
      });
      modelOrder.sort((a, b) => b.tokens - a.tokens);

      const agentOrder = [];
      const agentMap = new Map();
      items.forEach((it, idx) => {
        if (!agentMap.has(it.source)) {
          const obj = { source: it.source, tokens: 0, color: colorOfSource(it.source, idx) };
          agentMap.set(it.source, obj);
          agentOrder.push(obj);
        }
        agentMap.get(it.source).tokens += it.tokens;
      });
      agentOrder.sort((a, b) => b.tokens - a.tokens);

      const W = 760;
      const rowCount = Math.max(agentOrder.length, modelOrder.length);
      const H = Math.max(210, rowCount * 34 + 24);
      const nodeW = 14;
      const leftX = 112;
      const rightX = 510;
      const gap = 10;

      const usableL = H - 24 - gap * Math.max(agentOrder.length - 1, 0);
      let ly = 12;
      agentOrder.forEach((a) => {
        a.h = Math.max(14, (a.tokens / total) * usableL);
        a.y = ly;
        a.cursor = ly;
        ly += a.h + gap;
      });

      const usableR = H - 24 - gap * Math.max(modelOrder.length - 1, 0);
      let ry = 12;
      modelOrder.forEach((m) => {
        m.h = Math.max(14, (m.tokens / total) * usableR);
        m.y = ry;
        m.cursor = ry;
        ry += m.h + gap;
      });

      const links = items.map((it, idx) => {
        const a = agentMap.get(it.source);
        const m = modelMap.get(it.model);
        const lhA = Math.max(3, (it.tokens / a.tokens) * a.h);
        const lhM = Math.max(3, (it.tokens / m.tokens) * m.h);
        const y1 = a.cursor + lhA / 2;
        const y2 = m.cursor + lhM / 2;
        a.cursor += lhA;
        m.cursor += lhM;
        const x1 = leftX + nodeW;
        const x2 = rightX;
        const mid = (x1 + x2) / 2;
        const sw = Math.max(2.5, Math.min(lhA, lhM));
        return { it, idx, color: a.color, d: `M ${x1} ${y1.toFixed(1)} C ${mid} ${y1.toFixed(1)}, ${mid} ${y2.toFixed(1)}, ${x2} ${y2.toFixed(1)}`, sw };
      });

      const linksSvg = links.map((l) =>
        `<path data-link="${l.idx}" d="${l.d}" fill="none" stroke="${l.color}" stroke-width="${l.sw.toFixed(1)}" stroke-opacity="0.34" style="transition:stroke-opacity 140ms ease;cursor:pointer" />`
      ).join("");

      const leftSvg = agentOrder.map((a) => `
        <rect x="${leftX}" y="${a.y.toFixed(1)}" width="${nodeW}" height="${a.h.toFixed(1)}" rx="4" fill="${a.color}" />
        <text x="${leftX - 9}" y="${(a.y + a.h / 2 - 1.5).toFixed(1)}" text-anchor="end" fill="var(--text-normal)" font-size="11.5" font-weight="650">${a.source}</text>
        <text x="${leftX - 9}" y="${(a.y + a.h / 2 + 11.5).toFixed(1)}" text-anchor="end" fill="var(--text-muted)" font-size="10" font-family="var(--font-monospace)">${compact(a.tokens)}</text>`).join("");

      const rightSvg = modelOrder.map((m) => {
        const shortName = m.model.length > 26 ? `${m.model.slice(0, 24)}…` : m.model;
        return `
        <rect x="${rightX}" y="${m.y.toFixed(1)}" width="${nodeW}" height="${m.h.toFixed(1)}" rx="4" fill="${m.color}" />
        <text x="${rightX + nodeW + 9}" y="${(m.y + m.h / 2 - 1.5).toFixed(1)}" fill="var(--text-normal)" font-size="11.5" font-weight="650">${shortName}</text>
        <text x="${rightX + nodeW + 9}" y="${(m.y + m.h / 2 + 11.5).toFixed(1)}" fill="var(--text-muted)" font-size="10" font-family="var(--font-monospace)">${compact(m.tokens)} · ${percentage(m.tokens, total)}</text>`;
      }).join("");

      body.innerHTML = `<svg viewBox="0 0 ${W} ${H}" style="width:100%;height:auto;display:block">${linksSvg}${leftSvg}${rightSvg}</svg>`;
      const pathEls = body.querySelectorAll("[data-link]");
      const defaultText = `Total ${compact(total)} · ${allItems.length} models`;
      pathEls.forEach((p) => {
        p.addEventListener("mouseenter", () => {
          const idx = Number(p.dataset.link);
          const item = links[idx].it;
          pathEls.forEach((other, j) => other.setAttribute("stroke-opacity", j === idx ? "0.8" : "0.1"));
          readout.textContent = `${item.source} → ${item.model} · ${compact(item.tokens)} (${percentage(item.tokens, total)})`;
        });
        p.addEventListener("mouseleave", () => {
          pathEls.forEach((other) => other.setAttribute("stroke-opacity", "0.34"));
          readout.textContent = defaultText;
        });
      });
    }

    function renderLollipop() {
      const shown = allItems.slice(0, 10);
      const maxVal = Math.max(...shown.map((x) => x.tokens), 1);
      body.innerHTML = "";
      const list = appendElement(body, "div", "", {
        attrs: { role: "list", "aria-label": "Top models lollipop ranking" },
        style: { display: "flex", flexDirection: "column", gap: "0.65rem" },
      });

      shown.forEach((item, idx) => {
        const col = colorOfSource(item.source, idx);
        const w = Math.max((item.tokens / maxVal) * 100, 3);
        const row = appendElement(list, "div", "", {
          attrs: { role: "listitem" },
          style: {
            display: "grid",
            gridTemplateColumns: "minmax(145px, 230px) 1fr auto",
            alignItems: "center",
            gap: "0.75rem",
            fontSize: "0.78rem",
          },
        });
        const labelCol = appendElement(row, "div", "", {
          style: { display: "flex", alignItems: "center", gap: "0.4rem", minWidth: "0" },
        });
        appendElement(labelCol, "span", String(idx + 1).padStart(2, "0"), {
          style: { color: "var(--text-faint)", fontFamily: "var(--font-monospace)", fontSize: "0.7rem", flexShrink: "0" },
        });
        appendElement(labelCol, "span", item.source, {
          style: {
            padding: "0.06rem 0.4rem",
            borderRadius: "5px",
            fontSize: "0.64rem",
            fontWeight: "650",
            color: col,
            background: pillBg,
            flexShrink: "0",
          },
        });
        appendElement(labelCol, "span", item.model, {
          style: {
            color: "var(--text-normal)",
            fontWeight: "600",
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
          },
        });

        const stemWrap = appendElement(row, "div", "", {
          style: { position: "relative", height: "16px", display: "flex", alignItems: "center" },
        });
        appendElement(stemWrap, "div", "", {
          style: { width: "100%", height: "2px", borderRadius: "999px", background: trackBg },
        });
        appendElement(stemWrap, "div", "", {
          style: { position: "absolute", left: "0", height: "2px", borderRadius: "999px", width: `${w.toFixed(1)}%`, background: col },
        });
        appendElement(stemWrap, "div", "", {
          style: {
            position: "absolute",
            left: `calc(${w.toFixed(1)}% - 5px)`,
            width: "10px",
            height: "10px",
            borderRadius: "50%",
            background: col,
            border: "2px solid var(--background-primary)",
            boxSizing: "border-box",
          },
        });

        appendElement(row, "div", `${compact(item.tokens)} · ${percentage(item.tokens, total)}`, {
          style: {
            color: "var(--text-muted)",
            fontFamily: "var(--font-monospace)",
            fontSize: "0.73rem",
            fontVariantNumeric: "tabular-nums",
            whiteSpace: "nowrap",
          },
        });
      });
    }

    function setMode(mode) {
      activeMode = mode;
      modeButtons.forEach(({ btn, id }) => {
        const isActive = id === mode;
        btn.style.background = isActive ? accentBtn : "transparent";
        btn.style.color = isActive ? "#ffffff" : "var(--text-muted)";
      });
      if (mode === "sankey") renderSankey();
      else renderLollipop();
    }

    [
      ["sankey", "Sankey"],
      ["lollipop", "Lollipop"],
    ].forEach(([id, label]) => {
      const btn = appendElement(switcher, "button", label, {
        style: {
          border: "none",
          padding: "0.18rem 0.55rem",
          borderRadius: "6px",
          fontSize: "0.7rem",
          fontWeight: "650",
          cursor: "pointer",
          transition: "background 120ms ease, color 120ms ease",
        },
      });
      btn.addEventListener("click", () => setMode(id));
      modeButtons.push({ btn, id });
    });

    setMode(activeMode);
  };

  mountMachineView(bundle, snapshotPath, renderTopModels);
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```

## Top Projects

```dataviewjs
const snapshotPath = "__TOKENCHECK_SNAPSHOT_PATH__";
const configuredHomePath = "__TOKENCHECK_HOME_PATH__";

function inferHomePath() {
  const basePath = app?.vault?.adapter?.basePath;
  if (typeof basePath !== "string") return "";
  const normalized = basePath.replace(/\\/g, "/");
  return normalized.match(/^\/Users\/[^/]+/)?.[0] ?? normalized.match(/^[A-Za-z]:\/Users\/[^/]+/)?.[0] ?? "";
}

const homePath = (configuredHomePath || inferHomePath()).replace(/\\/g, "/").replace(/\/+$/, "");

function isLegacyCodexEvent(event = {}) {
  return String(event.source ?? "").toLowerCase() === "codex"
    && Boolean(event.session_id)
    && event.event_id === event.session_id;
}

function tokenTotal(usage = {}, event = null) {
  if (usage.total) return usage.total;
  const cached = usage.cached_input ?? 0;
  const rawInput = usage.input ?? 0;
  const uncachedInput = event && isLegacyCodexEvent(event) ? Math.max(0, rawInput - cached) : rawInput;
  return uncachedInput + cached + (usage.cache_creation_input ?? 0) + (usage.output ?? 0) + (usage.reasoning_output ?? 0);
}

async function loadSnapshotBundle(basePath) {
  const g = typeof window !== "undefined" ? window : globalThis;
  if (g.__tkcHelpers?.loadSnapshotBundle) return g.__tkcHelpers.loadSnapshotBundle(basePath);
  const raw = await app.vault.adapter.read(basePath);
  const parsed = JSON.parse(raw);
  const machineData = {
    sessions: parsed.sessions ?? [],
    usage_events: parsed.usage_events ?? [],
    tool_events: parsed.tool_events ?? [],
  };
  return { merged: machineData, byMachine: new Map([["Local", machineData]]), machines: ["Local"], shardCount: 0, fileCount: 1 };
}

function selectBundleData(bundle, selected) {
  return selected === "all" ? bundle.merged : (bundle.byMachine.get(selected) ?? bundle.merged);
}

function mountMachineView(bundle, basePath, renderFn) {
  const g = typeof window !== "undefined" ? window : globalThis;
  const current = () => {
    const selected = g.__tkcSelectedMachines?.[basePath] ?? "all";
    return selected !== "all" && bundle.byMachine.has(selected) ? selected : "all";
  };
  if (dv.container.__tkcMachineListener && typeof g.removeEventListener === "function") {
    g.removeEventListener("tkc-machine-change", dv.container.__tkcMachineListener);
  }
  const listener = (ev) => {
    if (dv.container.isConnected === false) {
      if (typeof g.removeEventListener === "function") g.removeEventListener("tkc-machine-change", listener);
      return;
    }
    if (ev?.detail?.snapshotPath === basePath) renderFn(current());
  };
  dv.container.__tkcMachineListener = listener;
  if (typeof g.addEventListener === "function") g.addEventListener("tkc-machine-change", listener);
  renderFn(current());
}

async function loadSnapshotBundle(basePath) {
  const g = typeof window !== "undefined" ? window : globalThis;
  if (g.__tkcHelpers?.loadSnapshotBundle) return g.__tkcHelpers.loadSnapshotBundle(basePath);
  const raw = await app.vault.adapter.read(basePath);
  const parsed = JSON.parse(raw);
  const machineData = {
    sessions: parsed.sessions ?? [],
    usage_events: parsed.usage_events ?? [],
    tool_events: parsed.tool_events ?? [],
  };
  return { merged: machineData, byMachine: new Map([["Local", machineData]]), machines: ["Local"], shardCount: 0, fileCount: 1 };
}

function selectBundleData(bundle, selected) {
  return selected === "all" ? bundle.merged : (bundle.byMachine.get(selected) ?? bundle.merged);
}

function mountMachineView(bundle, basePath, renderFn) {
  const g = typeof window !== "undefined" ? window : globalThis;
  const current = () => {
    const selected = g.__tkcSelectedMachines?.[basePath] ?? "all";
    return selected !== "all" && bundle.byMachine.has(selected) ? selected : "all";
  };
  if (dv.container.__tkcMachineListener && typeof g.removeEventListener === "function") {
    g.removeEventListener("tkc-machine-change", dv.container.__tkcMachineListener);
  }
  const listener = (ev) => {
    if (dv.container.isConnected === false) {
      if (typeof g.removeEventListener === "function") g.removeEventListener("tkc-machine-change", listener);
      return;
    }
    if (ev?.detail?.snapshotPath === basePath) renderFn(current());
  };
  dv.container.__tkcMachineListener = listener;
  if (typeof g.addEventListener === "function") g.addEventListener("tkc-machine-change", listener);
  renderFn(current());
}

function displayPath(value) {
  const text = String(value ?? "");
  if (!text) return text;
  const normalized = text.replace(/\\/g, "/");
  if (homePath && (normalized === homePath || normalized.startsWith(`${homePath}/`))) return `~${normalized.slice(homePath.length)}`;
  return normalized;
}

function compact(value) {
  return new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 }).format(value || 0);
}

function percentage(value, total) {
  if (!total || !value) return "0%";
  const share = (value / total) * 100;
  return share < 0.1 ? "<0.1%" : `${share.toFixed(1)}%`;
}

function appendElement(parent, tag, text = "", options = {}) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  for (const [name, value] of Object.entries(options.attrs ?? {})) element.setAttribute(name, value);
  Object.assign(element.style, options.style ?? {});
  parent.appendChild(element);
  return element;
}

function localDateString(date) {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

function addDays(date, amount) {
  const next = new Date(date);
  next.setDate(next.getDate() + amount);
  return next;
}

function smoothPath(points) {
  if (points.length < 2) return "";
  let d = `M ${points[0][0].toFixed(1)} ${points[0][1].toFixed(1)}`;
  for (let i = 0; i < points.length - 1; i++) {
    const p0 = points[Math.max(0, i - 1)];
    const p1 = points[i];
    const p2 = points[i + 1];
    const p3 = points[Math.min(points.length - 1, i + 2)];
    const cp1x = p1[0] + (p2[0] - p0[0]) / 6;
    const cp1y = p1[1] + (p2[1] - p0[1]) / 6;
    const cp2x = p2[0] - (p3[0] - p1[0]) / 6;
    const cp2y = p2[1] - (p3[1] - p1[1]) / 6;
    d += ` C ${cp1x.toFixed(1)} ${cp1y.toFixed(1)}, ${cp2x.toFixed(1)} ${cp2y.toFixed(1)}, ${p2[0].toFixed(1)} ${p2[1].toFixed(1)}`;
  }
  return d;
}

function sparklineSvg(values, color, gradId) {
  const w = 180;
  const h = 34;
  const pad = 4;
  const max = Math.max(...values, 1);
  const pts = values.map((v, i) => [
    pad + (i / Math.max(values.length - 1, 1)) * (w - pad * 2),
    h - pad - (v / max) * (h - pad * 2),
  ]);
  const line = smoothPath(pts);
  const area = `${line} L ${pts[pts.length - 1][0].toFixed(1)} ${h} L ${pts[0][0].toFixed(1)} ${h} Z`;
  const last = pts[pts.length - 1];
  return `<svg viewBox="0 0 ${w} ${h}" style="width:100%;height:34px;display:block;overflow:visible">
    <defs>
      <linearGradient id="${gradId}" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0%" stop-color="${color}" stop-opacity="0.26" />
        <stop offset="100%" stop-color="${color}" stop-opacity="0" />
      </linearGradient>
    </defs>
    <path d="${area}" fill="url(#${gradId})" />
    <path d="${line}" fill="none" stroke="${color}" stroke-width="2" stroke-linecap="round" />
    <circle cx="${last[0].toFixed(1)}" cy="${last[1].toFixed(1)}" r="2.6" fill="${color}" />
  </svg>`;
}

try {
  const bundle = await loadSnapshotBundle(snapshotPath);
  const dark = document.body.classList.contains("theme-dark");
  const borderColor = dark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
  const palette = dark
    ? ["#58a6ff", "#c084fc", "#56d364", "#f2cc60", "#39c5cf", "#ff7b72"]
    : ["#2563eb", "#9333ea", "#16a34a", "#d97706", "#0891b2", "#e11d48"];

  const renderTopProjects = (selectedMachine) => {
    dv.container.innerHTML = "";
    const data = selectBundleData(bundle, selectedMachine);
    const today = new Date();
    today.setHours(0, 0, 0, 0);
    const recent14Keys = [];
    for (let i = 13; i >= 0; i--) recent14Keys.push(localDateString(addDays(today, -i)));

    const projectMap = new Map();
    for (const event of data.usage_events ?? []) {
      const path = displayPath(event.project);
      if (!path || path.includes("unknown")) continue;
      const t = tokenTotal(event.usage, event);
      const entry = projectMap.get(path) ?? { path, tokens: 0, days: new Set(), sessions: new Set(), byDay: new Map() };
      entry.tokens += t;
      if (event.date && event.date !== "unknown") {
        entry.days.add(event.date);
        entry.byDay.set(event.date, (entry.byDay.get(event.date) ?? 0) + t);
      }
      if (event.session_id) entry.sessions.add(`${event.source}:${event.session_id}`);
      projectMap.set(path, entry);
    }

    const ranked = [...projectMap.values()].filter((p) => p.tokens > 0).sort((a, b) => b.tokens - a.tokens);
    const total = ranked.reduce((sum, p) => sum + p.tokens, 0);

    if (ranked.length === 0 || total <= 0) {
      dv.paragraph("No project usage data found.");
      return;
    }
    const wrap = appendElement(dv.container, "div", "", {
      attrs: { role: "group", "aria-label": "Top projects sparkline cards" },
      style: { display: "flex", flexDirection: "column", gap: "0.65rem", margin: "0.5rem 0 1.5rem" },
    });

    const grid = appendElement(wrap, "div", "", {
      style: {
        display: "grid",
        gridTemplateColumns: "repeat(auto-fit, minmax(220px, 1fr))",
        gap: "0.7rem",
      },
    });

    const topProjects = ranked.slice(0, 6);
    topProjects.forEach((proj, idx) => {
      const accent = palette[idx % palette.length];
      const clean = proj.path.replace(/\/+$/, "");
      const slash = clean.lastIndexOf("/");
      const name = slash === -1 ? clean : (clean.slice(slash + 1) || clean);
      const parent = slash === -1 ? "" : clean.slice(0, slash);
      const sparkVals = recent14Keys.map((k) => proj.byDay.get(k) ?? 0);

      const card = appendElement(grid, "div", "", {
        style: {
          padding: "0.95rem 1.05rem 0.8rem",
          borderRadius: "12px",
          border: `1px solid ${borderColor}`,
          background: "var(--background-primary)",
          display: "flex",
          flexDirection: "column",
          gap: "0.45rem",
          minWidth: "0",
        },
      });

      const head = appendElement(card, "div", "", {
        style: { display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: "0.5rem" },
      });
      const titleBox = appendElement(head, "div", "", { style: { minWidth: "0", flex: "1 1 auto" } });
      appendElement(titleBox, "div", name, {
        style: {
          color: "var(--text-normal)",
          fontSize: "0.86rem",
          fontWeight: "700",
          overflow: "hidden",
          textOverflow: "ellipsis",
          whiteSpace: "nowrap",
        },
      });
      if (parent) {
        appendElement(titleBox, "div", parent, {
          style: {
            color: "var(--text-faint)",
            fontSize: "0.69rem",
            fontFamily: "var(--font-monospace)",
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
            marginTop: "0.1rem",
          },
        });
      }
      appendElement(head, "span", percentage(proj.tokens, total), {
        style: {
          color: "var(--text-muted)",
          fontSize: "0.72rem",
          fontFamily: "var(--font-monospace)",
          fontVariantNumeric: "tabular-nums",
          flexShrink: "0",
        },
      });

      const mid = appendElement(card, "div", "", {
        style: { display: "flex", justifyContent: "space-between", alignItems: "baseline", gap: "0.5rem" },
      });
      appendElement(mid, "span", compact(proj.tokens), {
        style: {
          color: "var(--text-normal)",
          fontSize: "1.18rem",
          fontWeight: "750",
          fontVariantNumeric: "tabular-nums",
        },
      });
      appendElement(mid, "span", `${proj.days.size}d · ${proj.sessions.size} sess`, {
        style: {
          color: "var(--text-faint)",
          fontSize: "0.7rem",
          fontVariantNumeric: "tabular-nums",
        },
      });

      const sparkBox = appendElement(card, "div", "", { style: { marginTop: "0.15rem" } });
      sparkBox.innerHTML = sparklineSvg(sparkVals, accent, `tkc-pj-sp-${idx}`);
    });

    if (ranked.length > topProjects.length) {
      const rest = ranked.slice(topProjects.length);
      const restTokens = rest.reduce((sum, p) => sum + p.tokens, 0);
      appendElement(
        wrap,
        "div",
        `Other ${rest.length} projects · ${compact(restTokens)} tokens (${percentage(restTokens, total)})`,
        {
          style: {
            color: "var(--text-faint)",
            fontSize: "0.73rem",
            fontVariantNumeric: "tabular-nums",
          },
        }
      );
    }
  };

  mountMachineView(bundle, snapshotPath, renderTopProjects);
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```

## Top Tools

```dataviewjs
const snapshotPath = "__TOKENCHECK_SNAPSHOT_PATH__";

function compact(value) {
  return new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 }).format(value || 0);
}

const exactNumber = new Intl.NumberFormat("en-US");

function appendElement(parent, tag, text = "", options = {}) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  for (const [name, value] of Object.entries(options.attrs ?? {})) element.setAttribute(name, value);
  Object.assign(element.style, options.style ?? {});
  parent.appendChild(element);
  return element;
}

const SOURCE_COLORS = {
  claude: { dark: "#f0a060", light: "#d97736" },
  codex: { dark: "#58a6ff", light: "#2563eb" },
  opencode: { dark: "#56d364", light: "#16a34a" },
  pi: { dark: "#f2cc60", light: "#ca8a04" },
  kimi: { dark: "#39c5cf", light: "#0891b2" },
  antigravity: { dark: "#c084fc", light: "#9333ea" },
};

async function loadSnapshotBundle(basePath) {
  const g = typeof window !== "undefined" ? window : globalThis;
  if (g.__tkcHelpers?.loadSnapshotBundle) return g.__tkcHelpers.loadSnapshotBundle(basePath);
  const raw = await app.vault.adapter.read(basePath);
  const parsed = JSON.parse(raw);
  const machineData = {
    sessions: parsed.sessions ?? [],
    usage_events: parsed.usage_events ?? [],
    tool_events: parsed.tool_events ?? [],
  };
  return { merged: machineData, byMachine: new Map([["Local", machineData]]), machines: ["Local"], shardCount: 0, fileCount: 1 };
}

function selectBundleData(bundle, selected) {
  return selected === "all" ? bundle.merged : (bundle.byMachine.get(selected) ?? bundle.merged);
}

function mountMachineView(bundle, basePath, renderFn) {
  const g = typeof window !== "undefined" ? window : globalThis;
  const current = () => {
    const selected = g.__tkcSelectedMachines?.[basePath] ?? "all";
    return selected !== "all" && bundle.byMachine.has(selected) ? selected : "all";
  };
  if (dv.container.__tkcMachineListener && typeof g.removeEventListener === "function") {
    g.removeEventListener("tkc-machine-change", dv.container.__tkcMachineListener);
  }
  const listener = (ev) => {
    if (dv.container.isConnected === false) {
      if (typeof g.removeEventListener === "function") g.removeEventListener("tkc-machine-change", listener);
      return;
    }
    if (ev?.detail?.snapshotPath === basePath) renderFn(current());
  };
  dv.container.__tkcMachineListener = listener;
  if (typeof g.addEventListener === "function") g.addEventListener("tkc-machine-change", listener);
  renderFn(current());
}

try {
  const bundle = await loadSnapshotBundle(snapshotPath);
  const dark = document.body.classList.contains("theme-dark");
  const borderColor = dark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
  const emptyDot = dark ? "rgba(255, 255, 255, 0.14)" : "rgba(15, 23, 42, 0.14)";
  const hoverBg = dark ? "rgba(255, 255, 255, 0.04)" : "rgba(15, 23, 42, 0.035)";

  const renderTopTools = (selectedMachine) => {
    dv.container.innerHTML = "";
    const data = selectBundleData(bundle, selectedMachine);
    const toolMap = new Map();
    const agentTotals = new Map();

    for (const event of data.tool_events ?? []) {
      const src = String(event.source ?? "").trim().toLowerCase();
      const tool = String(event.tool ?? "").trim();
      if (!src || !tool || tool === "unknown") continue;
      agentTotals.set(src, (agentTotals.get(src) ?? 0) + 1);
      const entry = toolMap.get(tool) ?? { tool, total: 0, byAgent: new Map() };
      entry.total += 1;
      entry.byAgent.set(src, (entry.byAgent.get(src) ?? 0) + 1);
      toolMap.set(tool, entry);
    }

    const agents = [...agentTotals.entries()].sort((a, b) => b[1] - a[1]).map(([src]) => src);
    const tools = [...toolMap.values()].sort((a, b) => b.total - a.total).slice(0, 10);
    const totalCalls = [...toolMap.values()].reduce((sum, t) => sum + t.total, 0);

    if (tools.length === 0 || agents.length === 0) {
      dv.paragraph("No tool call data found.");
      return;
    }

    let maxCell = 1;
    for (const t of tools) {
      for (const a of agents) {
        const count = t.byAgent.get(a) ?? 0;
        if (count > maxCell) maxCell = count;
      }
    }

    const card = appendElement(dv.container, "div", "", {
      attrs: { role: "group", "aria-label": "Agent by tool call dot matrix" },
      style: {
        width: "100%",
        boxSizing: "border-box",
        margin: "0.5rem 0 1.5rem",
        padding: "1.1rem 1.2rem 1rem",
        borderRadius: "12px",
        border: `1px solid ${borderColor}`,
        background: "var(--background-primary)",
        overflowX: "auto",
      },
    });

    const header = appendElement(card, "div", "", {
      style: {
        display: "flex",
        flexWrap: "wrap",
        justifyContent: "space-between",
        alignItems: "center",
        gap: "0.5rem",
        marginBottom: "0.75rem",
      },
    });
    appendElement(header, "span", "AGENT × TOOL MATRIX", {
      style: { color: "var(--text-muted)", fontSize: "0.7rem", fontWeight: "700", letterSpacing: "0.08em" },
    });
    const defaultStatus = `${exactNumber.format(totalCalls)} calls · ${toolMap.size} tools`;
    const statusLine = appendElement(header, "span", defaultStatus, {
      attrs: { "aria-live": "polite" },
      style: {
        color: "var(--text-normal)",
        fontSize: "0.75rem",
        fontFamily: "var(--font-monospace)",
        fontVariantNumeric: "tabular-nums",
      },
    });

    const gridCols = `minmax(125px, 180px) repeat(${agents.length}, minmax(68px, 1fr)) 68px`;
    const headRow = appendElement(card, "div", "", {
      style: {
        display: "grid",
        gridTemplateColumns: gridCols,
        alignItems: "center",
        padding: "0 0.4rem 0.5rem",
        borderBottom: `1px solid ${borderColor}`,
        fontSize: "0.7rem",
        fontWeight: "650",
        color: "var(--text-muted)",
      },
    });
    appendElement(headRow, "span", "TOOL");
    agents.forEach((a) => {
      const tone = SOURCE_COLORS[a];
      const col = tone ? (dark ? tone.dark : tone.light) : "var(--text-muted)";
      appendElement(headRow, "span", a, {
        style: { textAlign: "center", color: col, textTransform: "capitalize" },
      });
    });
    appendElement(headRow, "span", "TOTAL", { style: { textAlign: "right" } });

    tools.forEach((t, idx) => {
      const row = appendElement(card, "div", "", {
        style: {
          display: "grid",
          gridTemplateColumns: gridCols,
          alignItems: "center",
          padding: "0.48rem 0.4rem",
          borderBottom: idx === tools.length - 1 ? "none" : `1px solid ${borderColor}`,
          borderRadius: "6px",
          transition: "background 120ms ease",
        },
      });

      appendElement(row, "span", t.tool, {
        style: {
          color: "var(--text-normal)",
          fontSize: "0.78rem",
          fontFamily: "var(--font-monospace)",
          fontWeight: "600",
          overflow: "hidden",
          textOverflow: "ellipsis",
          whiteSpace: "nowrap",
        },
      });

      agents.forEach((a) => {
        const count = t.byAgent.get(a) ?? 0;
        const cell = appendElement(row, "div", "", {
          style: { display: "flex", justifyContent: "center", alignItems: "center", height: "28px" },
        });
        if (count === 0) {
          appendElement(cell, "span", "", {
            style: { width: "5px", height: "5px", borderRadius: "50%", background: emptyDot },
          });
        } else {
          const tone = SOURCE_COLORS[a];
          const col = tone ? (dark ? tone.dark : tone.light) : (dark ? "#58a6ff" : "#2563eb");
          const size = Math.round(9 + Math.sqrt(count / maxCell) * 17);
          const dot = appendElement(cell, "span", "", {
            attrs: { "aria-label": `${t.tool} on ${a}: ${exactNumber.format(count)} calls` },
            style: {
              width: `${size}px`,
              height: `${size}px`,
              borderRadius: "50%",
              background: col,
              opacity: "0.88",
              cursor: "default",
              transition: "transform 120ms ease",
            },
          });
          dot.addEventListener("mouseenter", () => {
            dot.style.transform = "scale(1.18)";
            statusLine.textContent = `${t.tool} (${a}) · ${exactNumber.format(count)} calls`;
          });
          dot.addEventListener("mouseleave", () => {
            dot.style.transform = "scale(1)";
            statusLine.textContent = defaultStatus;
          });
        }
      });

      appendElement(row, "span", compact(t.total), {
        style: {
          textAlign: "right",
          color: "var(--text-muted)",
          fontSize: "0.75rem",
          fontFamily: "var(--font-monospace)",
          fontVariantNumeric: "tabular-nums",
        },
      });

      row.addEventListener("mouseenter", () => { row.style.background = hoverBg; });
      row.addEventListener("mouseleave", () => { row.style.background = "transparent"; });
    });
  };

  mountMachineView(bundle, snapshotPath, renderTopTools);
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```
