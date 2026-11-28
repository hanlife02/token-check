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

function tokenTotal(usage = {}) {
  return usage.total || (
    (usage.input ?? 0) +
    (usage.cached_input ?? 0) +
    (usage.cache_creation_input ?? 0) +
    (usage.output ?? 0) +
    (usage.reasoning_output ?? 0)
  );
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

const SOURCE_META = {
  claude: { label: "Claude Code", dark: "#f0a060", light: "#d97736" },
  codex: { label: "Codex", dark: "#58a6ff", light: "#2563eb" },
  opencode: { label: "OpenCode", dark: "#56d364", light: "#16a34a" },
  pi: { label: "Pi", dark: "#f2cc60", light: "#ca8a04" },
  kimi: { label: "Kimi Code", dark: "#39c5cf", light: "#0891b2" },
  antigravity: { label: "Antigravity", dark: "#c084fc", light: "#9333ea" },
};

try {
  const raw = await app.vault.adapter.read(snapshotPath);
  const data = JSON.parse(raw);
  const sessions = data.sessions ?? [];
  const usageEvents = data.usage_events ?? [];
  const toolEvents = data.tool_events ?? [];
  const dark = document.body.classList.contains("theme-dark");

  let totalTokens = 0;
  let inputTokens = 0;
  let cachedTokens = 0;
  let cacheWriteTokens = 0;
  let outputTokens = 0;
  let reasoningTokens = 0;

  const activeDates = new Set();
  const agentMap = new Map();

  for (const event of usageEvents) {
    const u = event.usage ?? {};
    const t = tokenTotal(u);
    totalTokens += t;
    inputTokens += u.input ?? 0;
    cachedTokens += u.cached_input ?? 0;
    cacheWriteTokens += u.cache_creation_input ?? 0;
    outputTokens += u.output ?? 0;
    reasoningTokens += u.reasoning_output ?? 0;
    if (event.date && event.date !== "unknown") activeDates.add(event.date);

    const src = String(event.source ?? "unknown").toLowerCase();
    const entry = agentMap.get(src) ?? { tokens: 0, events: 0, sessions: new Set() };
    entry.tokens += t;
    entry.events += 1;
    if (event.session_id) entry.sessions.add(event.session_id);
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

  const promptDenominator = inputTokens + cachedTokens + cacheWriteTokens;
  const cacheHitRate = promptDenominator > 0 ? (cachedTokens / promptDenominator) * 100 : 0;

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
  if (cacheHitRate > 0) {
    appendElement(badges, "span", `Cache Hit ${cacheHitRate.toFixed(1)}%`, {
      style: {
        padding: "0.18rem 0.55rem",
        borderRadius: "999px",
        fontSize: "0.7rem",
        fontWeight: "600",
        fontVariantNumeric: "tabular-nums",
        color: dark ? "#7ee787" : "#15803d",
        background: dark ? "rgba(46, 160, 67, 0.16)" : "rgba(22, 163, 74, 0.12)",
      },
    });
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
    attrs: { title: number.format(totalTokens) },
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

  // Token Composition Stacked Bar
  const compositionItems = [
    { label: "Cached", value: cachedTokens, color: dark ? "#56d364" : "#16a34a" },
    { label: "Input", value: inputTokens, color: dark ? "#58a6ff" : "#2563eb" },
    { label: "Cache Write", value: cacheWriteTokens, color: dark ? "#f2cc60" : "#d97706" },
    { label: "Output", value: outputTokens, color: dark ? "#c084fc" : "#9333ea" },
    { label: "Reasoning", value: reasoningTokens, color: dark ? "#ff7b72" : "#e11d48" },
  ].filter((item) => item.value > 0);

  const compTotal = compositionItems.reduce((sum, item) => sum + item.value, 0);
  if (compTotal > 0) {
    const barTrack = appendElement(hero, "div", "", {
      attrs: { role: "img", "aria-label": "Token composition breakdown" },
      style: {
        display: "flex",
        gap: "2px",
        width: "100%",
        height: "9px",
        marginTop: "1rem",
        borderRadius: "999px",
        overflow: "hidden",
        background: dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.06)",
      },
    });
    compositionItems.forEach((item) => {
      const sharePct = (item.value / compTotal) * 100;
      appendElement(barTrack, "div", "", {
        attrs: { title: `${item.label}: ${compact(item.value)} (${percentage(item.value, compTotal)})` },
        style: {
          width: `${Math.max(sharePct, 0.8)}%`,
          height: "100%",
          background: item.color,
        },
      });
    });

    const compLegend = appendElement(hero, "div", "", {
      style: {
        display: "flex",
        flexWrap: "wrap",
        gap: "0.45rem 1rem",
        marginTop: "0.65rem",
      },
    });
    compositionItems.forEach((item) => {
      const chip = appendElement(compLegend, "div", "", {
        style: {
          display: "inline-flex",
          alignItems: "center",
          gap: "0.35rem",
          fontSize: "0.74rem",
          fontVariantNumeric: "tabular-nums",
        },
      });
      appendElement(chip, "span", "", {
        style: { width: "8px", height: "8px", borderRadius: "50%", background: item.color },
      });
      appendElement(chip, "span", item.label, {
        style: { color: "var(--text-muted)", fontWeight: "500" },
      });
      appendElement(chip, "span", `${compact(item.value)} (${percentage(item.value, compTotal)})`, {
        style: { color: "var(--text-normal)", fontWeight: "600" },
      });
    });
  }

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

  // Agent Breakdown Card
  const rankedAgents = [...agentMap.entries()]
    .filter(([, info]) => info.tokens > 0)
    .sort((a, b) => b[1].tokens - a[1].tokens);

  if (rankedAgents.length > 0) {
    const agentCard = appendElement(summary, "div", "", {
      style: {
        padding: "0.95rem 1.1rem",
        borderRadius: "12px",
        border: `1px solid ${border}`,
        background: "var(--background-primary)",
      },
    });
    appendElement(agentCard, "div", "BY AGENT", {
      style: {
        marginBottom: "0.65rem",
        color: "var(--text-muted)",
        fontSize: "0.7rem",
        fontWeight: "700",
        letterSpacing: "0.08em",
      },
    });

    const agentList = appendElement(agentCard, "div", "", {
      style: { display: "flex", flexDirection: "column", gap: "0.6rem" },
    });

    rankedAgents.forEach(([source, info]) => {
      const meta = SOURCE_META[source] ?? { label: source, dark: "#8b949e", light: "#64748b" };
      const accent = dark ? meta.dark : meta.light;
      const pct = totalTokens > 0 ? (info.tokens / totalTokens) * 100 : 0;

      const row = appendElement(agentList, "div", "", {
        style: { display: "flex", flexDirection: "column", gap: "0.28rem" },
      });
      const rowHead = appendElement(row, "div", "", {
        style: {
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: "0.5rem",
        },
      });
      const left = appendElement(rowHead, "div", "", {
        style: { display: "inline-flex", alignItems: "center", gap: "0.45rem", minWidth: "0" },
      });
      appendElement(left, "span", "", {
        style: { width: "9px", height: "9px", borderRadius: "3px", background: accent, flexShrink: "0" },
      });
      appendElement(left, "span", meta.label, {
        style: { color: "var(--text-normal)", fontSize: "0.82rem", fontWeight: "650" },
      });
      appendElement(left, "span", `${info.sessions.size} sessions`, {
        style: {
          color: "var(--text-faint)",
          fontSize: "0.72rem",
          fontVariantNumeric: "tabular-nums",
        },
      });

      appendElement(rowHead, "div", `${compact(info.tokens)} · ${percentage(info.tokens, totalTokens)}`, {
        style: {
          color: "var(--text-muted)",
          fontSize: "0.78rem",
          fontWeight: "600",
          fontVariantNumeric: "tabular-nums",
          whiteSpace: "nowrap",
        },
      });

      const track = appendElement(row, "div", "", {
        style: {
          width: "100%",
          height: "6px",
          borderRadius: "999px",
          overflow: "hidden",
          background: dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.06)",
        },
      });
      appendElement(track, "div", "", {
        style: {
          width: `${Math.max(pct, 1.2)}%`,
          height: "100%",
          borderRadius: "999px",
          background: accent,
        },
      });
    });
  }

  appendElement(summary, "div", `Snapshot · ${displayPath(snapshotPath)}`, {
    attrs: { title: displayPath(snapshotPath) },
    style: {
      overflow: "hidden",
      color: "var(--text-faint)",
      fontSize: "0.72rem",
      lineHeight: "1.4",
      textOverflow: "ellipsis",
      whiteSpace: "nowrap",
    },
  });
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```

## Recent Days

```dataviewjs
const snapshotPath = "__TOKENCHECK_SNAPSHOT_PATH__";
const number = new Intl.NumberFormat("en-US");
const compactNumber = new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 });

function tokenTotal(usage = {}) {
  return usage.total || (
    (usage.input || 0) +
    (usage.cached_input || 0) +
    (usage.cache_creation_input || 0) +
    (usage.output || 0) +
    (usage.reasoning_output || 0)
  );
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
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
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

try {
  const raw = await app.vault.adapter.read(snapshotPath);
  const data = JSON.parse(raw);
  const dailyTokens = new Map();
  const dailySessions = new Map();

  for (const event of data.usage_events ?? []) {
    if (!event.date || event.date === "unknown") continue;
    dailyTokens.set(event.date, (dailyTokens.get(event.date) ?? 0) + tokenTotal(event.usage));
  }

  for (const session of data.sessions ?? []) {
    if (!session.date || session.date === "unknown") continue;
    const ids = dailySessions.get(session.date) ?? new Set();
    ids.add(`${session.source}:${session.session_id}`);
    dailySessions.set(session.date, ids);
  }

  if (dailyTokens.size === 0) {
    dv.paragraph("No daily usage found.");
  } else {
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
    const mutedCell = dark ? "#0d1117" : "#f6f8fa";
    const borderColor = dark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
    const cellBorder = dark ? "rgba(255, 255, 255, 0.05)" : "rgba(27, 31, 35, 0.06)";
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
        style: {
          color: "var(--text-normal)",
          fontSize: "0.84rem",
          fontWeight: "650",
        },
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
          background: dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)",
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
      const details = detailsFor(cell);
      const cellElement = appendElement(grid, "span", "", {
        attrs: { "aria-label": details },
        style: {
          width: `${cellSize}px`,
          height: `${cellSize}px`,
          boxSizing: "border-box",
          borderRadius: "3px",
          border: `1px solid ${cellBorder}`,
          background: cell.inRange ? colors[level] : mutedCell,
          cursor: "default",
          transition: "transform 100ms ease, outline-color 100ms ease",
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

    // Recent 14-day bar trend
    const recent14 = inRangeCells.slice(-14);
    const max14 = Math.max(...recent14.map((c) => c.tokens), 0);
    if (max14 > 0) {
      const trendWrap = appendElement(section, "div", "", {
        style: {
          marginTop: "1rem",
          paddingTop: "0.9rem",
          borderTop: `1px solid ${borderColor}`,
        },
      });
      const trendHead = appendElement(trendWrap, "div", "", {
        style: {
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          marginBottom: "0.55rem",
        },
      });
      appendElement(trendHead, "span", "LAST 14 DAYS", {
        style: {
          color: "var(--text-muted)",
          fontSize: "0.68rem",
          fontWeight: "700",
          letterSpacing: "0.08em",
        },
      });
      const trendTotal = recent14.reduce((s, c) => s + c.tokens, 0);
      const trendHover = appendElement(trendHead, "span", `14d total · ${compact(trendTotal)} tokens`, {
        style: {
          color: "var(--text-muted)",
          fontSize: "0.74rem",
          fontVariantNumeric: "tabular-nums",
        },
      });

      const bars = appendElement(trendWrap, "div", "", {
        style: {
          display: "grid",
          gridTemplateColumns: `repeat(${recent14.length}, minmax(0, 1fr))`,
          gap: "5px",
          alignItems: "end",
          height: "68px",
        },
      });
      recent14.forEach((cell) => {
        const col = appendElement(bars, "div", "", {
          style: {
            display: "flex",
            flexDirection: "column",
            alignItems: "center",
            justifyContent: "flex-end",
            height: "100%",
            gap: "4px",
          },
        });
        const barH = cell.tokens > 0 ? Math.max(Math.round((cell.tokens / max14) * 48), 4) : 2;
        const bar = appendElement(col, "div", "", {
          attrs: { "aria-label": detailsFor(cell) },
          style: {
            width: "100%",
            maxWidth: "24px",
            height: `${barH}px`,
            borderRadius: "4px 4px 2px 2px",
            background: cell.tokens > 0 ? colors[levelFor(cell.tokens)] : (dark ? "rgba(255,255,255,0.06)" : "rgba(15,23,42,0.06)"),
            transition: "opacity 120ms ease",
          },
        });
        const shortDay = `${cell.date.getMonth() + 1}/${cell.date.getDate()}`;
        appendElement(col, "span", shortDay, {
          style: {
            color: "var(--text-faint)",
            fontSize: "9px",
            fontVariantNumeric: "tabular-nums",
            whiteSpace: "nowrap",
          },
        });
        col.addEventListener("mouseenter", () => {
          bar.style.opacity = "0.82";
          trendHover.textContent = detailsFor(cell);
        });
        col.addEventListener("mouseleave", () => {
          bar.style.opacity = "1";
          trendHover.textContent = `14d total · ${compact(trendTotal)} tokens`;
        });
      });
    }
  }
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```

## Top Models

```dataviewjs
const snapshotPath = "__TOKENCHECK_SNAPSHOT_PATH__";
const maxVisibleRows = 8;

function tokenTotal(usage = {}) {
  return usage.total || ((usage.input ?? 0) + (usage.cached_input ?? 0) + (usage.cache_creation_input ?? 0) + (usage.output ?? 0) + (usage.reasoning_output ?? 0));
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

function groupBy(items, keyFn, valueFn) {
  const map = new Map();
  for (const item of items) {
    const key = keyFn(item);
    if (!key || key.includes("unknown")) continue;
    map.set(key, (map.get(key) ?? 0) + valueFn(item));
  }
  return [...map.entries()].sort((a, b) => b[1] - a[1]);
}

function percentage(value, total) {
  if (!total || !value) return "0%";
  const share = (value / total) * 100;
  return share < 0.1 ? "<0.1%" : `${share.toFixed(1)}%`;
}

const SOURCE_COLORS = {
  claude: { dark: "#f0a060", light: "#d97736" },
  codex: { dark: "#58a6ff", light: "#2563eb" },
  opencode: { dark: "#56d364", light: "#16a34a" },
  pi: { dark: "#f2cc60", light: "#ca8a04" },
  kimi: { dark: "#39c5cf", light: "#0891b2" },
  antigravity: { dark: "#c084fc", light: "#9333ea" },
};

function renderRankedBreakdown(items, total, options) {
  const { title, unit, itemNoun, palette, otherColor, dark, parseLabel } = options;
  if (items.length === 0 || total <= 0) {
    dv.paragraph(`No ${unit} data found.`);
    return;
  }

  const borderColor = dark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
  const trackBg = dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.06)";
  const hoverBg = dark ? "rgba(255, 255, 255, 0.04)" : "rgba(15, 23, 42, 0.035)";

  const visible = items.slice(0, maxVisibleRows).map(([label, value], index) => ({
    label,
    value,
    isOther: false,
    color: palette[index % palette.length],
  }));
  const rest = items.slice(maxVisibleRows);
  if (rest.length > 0) {
    const otherValue = rest.reduce((sum, [, v]) => sum + v, 0);
    visible.push({
      label: `Other (${rest.length} more)`,
      value: otherValue,
      isOther: true,
      color: otherColor,
    });
  }

  const maxValue = Math.max(...visible.map((row) => row.value), 1);

  const card = appendElement(dv.container, "div", "", {
    attrs: { role: "group", "aria-label": `${title} ${unit} distribution` },
    style: {
      width: "100%",
      maxWidth: "100%",
      boxSizing: "border-box",
      margin: "0.5rem 0 1.5rem",
      padding: "1.1rem 1.2rem 1rem",
      borderRadius: "12px",
      border: `1px solid ${borderColor}`,
      background: "var(--background-primary)",
    },
  });

  // Header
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
  const headerLeft = appendElement(header, "div", "", {
    style: { display: "inline-flex", alignItems: "center", gap: "0.5rem" },
  });
  appendElement(headerLeft, "span", title, {
    style: {
      color: "var(--text-muted)",
      fontSize: "0.7rem",
      fontWeight: "700",
      letterSpacing: "0.08em",
    },
  });
  appendElement(headerLeft, "span", `${items.length} ${itemNoun}`, {
    style: {
      padding: "0.14rem 0.5rem",
      borderRadius: "999px",
      fontSize: "0.68rem",
      fontWeight: "600",
      fontVariantNumeric: "tabular-nums",
      color: "var(--text-muted)",
      background: dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)",
    },
  });

  const defaultReadout = `${compact(total)} ${unit}`;
  const readout = appendElement(header, "div", defaultReadout, {
    attrs: { "aria-live": "polite" },
    style: {
      color: "var(--text-normal)",
      fontSize: "0.8rem",
      fontWeight: "650",
      fontVariantNumeric: "tabular-nums",
    },
  });

  // Segmented Proportion Ribbon
  const ribbon = appendElement(card, "div", "", {
    attrs: { role: "img", "aria-label": `${title} share ribbon` },
    style: {
      display: "flex",
      gap: "2px",
      width: "100%",
      height: "10px",
      borderRadius: "999px",
      overflow: "hidden",
      background: trackBg,
      marginBottom: "0.95rem",
    },
  });

  const segEls = [];
  const rowEls = [];
  const setActive = (activeIdx) => {
    segEls.forEach((el, idx) => {
      el.style.opacity = activeIdx === null || activeIdx === idx ? "1" : "0.28";
    });
    rowEls.forEach((el, idx) => {
      el.style.background = activeIdx === idx ? hoverBg : "transparent";
      el.style.opacity = activeIdx === null || activeIdx === idx ? "1" : "0.52";
    });
    if (activeIdx === null) {
      readout.textContent = defaultReadout;
    } else {
      const item = visible[activeIdx];
      readout.textContent = `${exactNumber.format(item.value)} ${unit} · ${percentage(item.value, total)}`;
    }
  };

  visible.forEach((item, idx) => {
    const sharePct = (item.value / total) * 100;
    const seg = appendElement(ribbon, "div", "", {
      attrs: { "aria-label": `${item.label}: ${compact(item.value)} ${unit} (${percentage(item.value, total)})` },
      style: {
        width: `${Math.max(sharePct, 0.8)}%`,
        height: "100%",
        background: item.color,
        transition: "opacity 120ms ease",
        cursor: "default",
      },
    });
    seg.addEventListener("mouseenter", () => setActive(idx));
    seg.addEventListener("mouseleave", () => setActive(null));
    segEls.push(seg);
  });

  // Ranked Rows
  const list = appendElement(card, "div", "", {
    attrs: { role: "list", "aria-label": `${title} ranking` },
    style: { display: "flex", flexDirection: "column", gap: "0.22rem" },
  });

  visible.forEach((item, idx) => {
    const share = percentage(item.value, total);
    const relPct = (item.value / maxValue) * 100;
    const parsed = parseLabel(item.label, item.isOther);

    const row = appendElement(list, "div", "", {
      attrs: { role: "listitem", "aria-label": `${item.label}: ${compact(item.value)} ${unit}, ${share}` },
      style: {
        display: "flex",
        flexDirection: "column",
        gap: "0.3rem",
        padding: "0.45rem 0.55rem",
        borderRadius: "8px",
        transition: "background 120ms ease, opacity 120ms ease",
      },
    });

    const top = appendElement(row, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        justifyContent: "space-between",
        gap: "0.6rem",
        minWidth: "0",
      },
    });

    const left = appendElement(top, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        gap: "0.45rem",
        minWidth: "0",
        flex: "1 1 auto",
      },
    });

    appendElement(left, "span", item.isOther ? "··" : String(idx + 1).padStart(2, "0"), {
      style: {
        width: "1.3rem",
        flexShrink: "0",
        color: "var(--text-faint)",
        fontSize: "0.7rem",
        fontFamily: "var(--font-monospace)",
        fontVariantNumeric: "tabular-nums",
      },
    });

    appendElement(left, "span", "", {
      style: {
        width: "8px",
        height: "8px",
        borderRadius: "2px",
        background: item.color,
        flexShrink: "0",
      },
    });

    if (parsed.badge) {
      const badgeTone = SOURCE_COLORS[parsed.badge.toLowerCase()];
      const badgeColor = badgeTone ? (dark ? badgeTone.dark : badgeTone.light) : item.color;
      appendElement(left, "span", parsed.badge, {
        style: {
          padding: "0.08rem 0.42rem",
          borderRadius: "5px",
          fontSize: "0.66rem",
          fontWeight: "650",
          letterSpacing: "0.02em",
          flexShrink: "0",
          color: badgeColor,
          background: dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)",
        },
      });
    }

    appendElement(left, "span", parsed.primary, {
      style: {
        color: item.isOther ? "var(--text-muted)" : "var(--text-normal)",
        fontSize: "0.82rem",
        fontWeight: item.isOther ? "500" : "600",
        overflow: "hidden",
        textOverflow: "ellipsis",
        whiteSpace: "nowrap",
        minWidth: "0",
      },
    });

    if (parsed.secondary) {
      appendElement(left, "span", parsed.secondary, {
        style: {
          color: "var(--text-faint)",
          fontSize: "0.72rem",
          overflow: "hidden",
          textOverflow: "ellipsis",
          whiteSpace: "nowrap",
          minWidth: "0",
        },
      });
    }

    const right = appendElement(top, "div", "", {
      style: {
        display: "inline-flex",
        alignItems: "baseline",
        gap: "0.45rem",
        flexShrink: "0",
        fontVariantNumeric: "tabular-nums",
        whiteSpace: "nowrap",
      },
    });
    appendElement(right, "span", compact(item.value), {
      style: {
        color: "var(--text-normal)",
        fontSize: "0.8rem",
        fontWeight: "650",
      },
    });
    appendElement(right, "span", share, {
      style: {
        minWidth: "2.8rem",
        textAlign: "right",
        color: "var(--text-muted)",
        fontSize: "0.72rem",
      },
    });

    const barRow = appendElement(row, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        paddingLeft: "1.75rem",
      },
    });
    const track = appendElement(barRow, "div", "", {
      style: {
        width: "100%",
        height: "4px",
        borderRadius: "999px",
        overflow: "hidden",
        background: trackBg,
      },
    });
    appendElement(track, "div", "", {
      style: {
        width: `${Math.max(relPct, 1.5)}%`,
        height: "100%",
        borderRadius: "999px",
        background: item.color,
      },
    });

    row.addEventListener("mouseenter", () => setActive(idx));
    row.addEventListener("mouseleave", () => setActive(null));
    rowEls.push(row);
  });
}

try {
  const raw = await app.vault.adapter.read(snapshotPath);
  const data = JSON.parse(raw);
  const ranked = groupBy(data.usage_events ?? [], modelKey, (event) => tokenTotal(event.usage));
  const total = ranked.reduce((sum, [, value]) => sum + value, 0);
  const dark = document.body.classList.contains("theme-dark");
  const palette = dark
    ? ["#58a6ff", "#56d364", "#c084fc", "#f2cc60", "#ff7b72", "#39c5cf", "#ffa657", "#db61a2"]
    : ["#2563eb", "#16a34a", "#9333ea", "#d97706", "#e11d48", "#0891b2", "#ea580c", "#db2777"];
  renderRankedBreakdown(ranked, total, {
    title: "MODEL DISTRIBUTION",
    unit: "tokens",
    itemNoun: "models",
    palette,
    otherColor: dark ? "#6e7681" : "#94a3b8",
    dark,
    parseLabel: (label, isOther) => {
      if (isOther) return { badge: "", primary: label, secondary: "" };
      const idx = label.indexOf("/");
      if (idx === -1) return { badge: "", primary: label, secondary: "" };
      return { badge: label.slice(0, idx), primary: label.slice(idx + 1), secondary: "" };
    },
  });
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```

## Top Projects

```dataviewjs
const snapshotPath = "__TOKENCHECK_SNAPSHOT_PATH__";
const configuredHomePath = "__TOKENCHECK_HOME_PATH__";
const maxVisibleRows = 8;

function inferHomePath() {
  const basePath = app?.vault?.adapter?.basePath;
  if (typeof basePath !== "string") return "";
  const normalized = basePath.replace(/\\/g, "/");
  return normalized.match(/^\/Users\/[^/]+/)?.[0] ?? normalized.match(/^[A-Za-z]:\/Users\/[^/]+/)?.[0] ?? "";
}

const homePath = (configuredHomePath || inferHomePath()).replace(/\\/g, "/").replace(/\/+$/, "");

function tokenTotal(usage = {}) {
  return usage.total || ((usage.input ?? 0) + (usage.cached_input ?? 0) + (usage.cache_creation_input ?? 0) + (usage.output ?? 0) + (usage.reasoning_output ?? 0));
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

const exactNumber = new Intl.NumberFormat("en-US");

function appendElement(parent, tag, text = "", options = {}) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  for (const [name, value] of Object.entries(options.attrs ?? {})) element.setAttribute(name, value);
  Object.assign(element.style, options.style ?? {});
  parent.appendChild(element);
  return element;
}

function groupBy(items, keyFn, valueFn) {
  const map = new Map();
  for (const item of items) {
    const key = keyFn(item);
    if (!key || key.includes("unknown")) continue;
    map.set(key, (map.get(key) ?? 0) + valueFn(item));
  }
  return [...map.entries()].sort((a, b) => b[1] - a[1]);
}

function percentage(value, total) {
  if (!total || !value) return "0%";
  const share = (value / total) * 100;
  return share < 0.1 ? "<0.1%" : `${share.toFixed(1)}%`;
}

function renderRankedBreakdown(items, total, options) {
  const { title, unit, itemNoun, palette, otherColor, dark, parseLabel } = options;
  if (items.length === 0 || total <= 0) {
    dv.paragraph(`No ${unit} data found.`);
    return;
  }

  const borderColor = dark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
  const trackBg = dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.06)";
  const hoverBg = dark ? "rgba(255, 255, 255, 0.04)" : "rgba(15, 23, 42, 0.035)";

  const visible = items.slice(0, maxVisibleRows).map(([label, value], index) => ({
    label,
    value,
    isOther: false,
    color: palette[index % palette.length],
  }));
  const rest = items.slice(maxVisibleRows);
  if (rest.length > 0) {
    const otherValue = rest.reduce((sum, [, v]) => sum + v, 0);
    visible.push({
      label: `Other (${rest.length} more)`,
      value: otherValue,
      isOther: true,
      color: otherColor,
    });
  }

  const maxValue = Math.max(...visible.map((row) => row.value), 1);

  const card = appendElement(dv.container, "div", "", {
    attrs: { role: "group", "aria-label": `${title} ${unit} distribution` },
    style: {
      width: "100%",
      maxWidth: "100%",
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
      marginBottom: "0.75rem",
    },
  });
  const headerLeft = appendElement(header, "div", "", {
    style: { display: "inline-flex", alignItems: "center", gap: "0.5rem" },
  });
  appendElement(headerLeft, "span", title, {
    style: {
      color: "var(--text-muted)",
      fontSize: "0.7rem",
      fontWeight: "700",
      letterSpacing: "0.08em",
    },
  });
  appendElement(headerLeft, "span", `${items.length} ${itemNoun}`, {
    style: {
      padding: "0.14rem 0.5rem",
      borderRadius: "999px",
      fontSize: "0.68rem",
      fontWeight: "600",
      fontVariantNumeric: "tabular-nums",
      color: "var(--text-muted)",
      background: dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)",
    },
  });

  const defaultReadout = `${compact(total)} ${unit}`;
  const readout = appendElement(header, "div", defaultReadout, {
    attrs: { "aria-live": "polite" },
    style: {
      color: "var(--text-normal)",
      fontSize: "0.8rem",
      fontWeight: "650",
      fontVariantNumeric: "tabular-nums",
    },
  });

  const ribbon = appendElement(card, "div", "", {
    attrs: { role: "img", "aria-label": `${title} share ribbon` },
    style: {
      display: "flex",
      gap: "2px",
      width: "100%",
      height: "10px",
      borderRadius: "999px",
      overflow: "hidden",
      background: trackBg,
      marginBottom: "0.95rem",
    },
  });

  const segEls = [];
  const rowEls = [];
  const setActive = (activeIdx) => {
    segEls.forEach((el, idx) => {
      el.style.opacity = activeIdx === null || activeIdx === idx ? "1" : "0.28";
    });
    rowEls.forEach((el, idx) => {
      el.style.background = activeIdx === idx ? hoverBg : "transparent";
      el.style.opacity = activeIdx === null || activeIdx === idx ? "1" : "0.52";
    });
    if (activeIdx === null) {
      readout.textContent = defaultReadout;
    } else {
      const item = visible[activeIdx];
      readout.textContent = `${exactNumber.format(item.value)} ${unit} · ${percentage(item.value, total)}`;
    }
  };

  visible.forEach((item, idx) => {
    const sharePct = (item.value / total) * 100;
    const seg = appendElement(ribbon, "div", "", {
      attrs: { "aria-label": `${item.label}: ${compact(item.value)} ${unit} (${percentage(item.value, total)})` },
      style: {
        width: `${Math.max(sharePct, 0.8)}%`,
        height: "100%",
        background: item.color,
        transition: "opacity 120ms ease",
        cursor: "default",
      },
    });
    seg.addEventListener("mouseenter", () => setActive(idx));
    seg.addEventListener("mouseleave", () => setActive(null));
    segEls.push(seg);
  });

  const list = appendElement(card, "div", "", {
    attrs: { role: "list", "aria-label": `${title} ranking` },
    style: { display: "flex", flexDirection: "column", gap: "0.22rem" },
  });

  visible.forEach((item, idx) => {
    const share = percentage(item.value, total);
    const relPct = (item.value / maxValue) * 100;
    const parsed = parseLabel(item.label, item.isOther);

    const row = appendElement(list, "div", "", {
      attrs: { role: "listitem", "aria-label": `${item.label}: ${compact(item.value)} ${unit}, ${share}` },
      style: {
        display: "flex",
        flexDirection: "column",
        gap: "0.3rem",
        padding: "0.45rem 0.55rem",
        borderRadius: "8px",
        transition: "background 120ms ease, opacity 120ms ease",
      },
    });

    const top = appendElement(row, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        justifyContent: "space-between",
        gap: "0.6rem",
        minWidth: "0",
      },
    });

    const left = appendElement(top, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        gap: "0.45rem",
        minWidth: "0",
        flex: "1 1 auto",
      },
    });

    appendElement(left, "span", item.isOther ? "··" : String(idx + 1).padStart(2, "0"), {
      style: {
        width: "1.3rem",
        flexShrink: "0",
        color: "var(--text-faint)",
        fontSize: "0.7rem",
        fontFamily: "var(--font-monospace)",
        fontVariantNumeric: "tabular-nums",
      },
    });

    appendElement(left, "span", "", {
      style: {
        width: "8px",
        height: "8px",
        borderRadius: "2px",
        background: item.color,
        flexShrink: "0",
      },
    });

    appendElement(left, "span", parsed.primary, {
      style: {
        color: item.isOther ? "var(--text-muted)" : "var(--text-normal)",
        fontSize: "0.82rem",
        fontWeight: item.isOther ? "500" : "600",
        flexShrink: "0",
        whiteSpace: "nowrap",
      },
    });

    if (parsed.secondary) {
      appendElement(left, "span", parsed.secondary, {
        style: {
          color: "var(--text-faint)",
          fontSize: "0.72rem",
          fontFamily: "var(--font-monospace)",
          overflow: "hidden",
          textOverflow: "ellipsis",
          whiteSpace: "nowrap",
          minWidth: "0",
        },
      });
    }

    const right = appendElement(top, "div", "", {
      style: {
        display: "inline-flex",
        alignItems: "baseline",
        gap: "0.45rem",
        flexShrink: "0",
        fontVariantNumeric: "tabular-nums",
        whiteSpace: "nowrap",
      },
    });
    appendElement(right, "span", compact(item.value), {
      style: {
        color: "var(--text-normal)",
        fontSize: "0.8rem",
        fontWeight: "650",
      },
    });
    appendElement(right, "span", share, {
      style: {
        minWidth: "2.8rem",
        textAlign: "right",
        color: "var(--text-muted)",
        fontSize: "0.72rem",
      },
    });

    const barRow = appendElement(row, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        paddingLeft: "1.75rem",
      },
    });
    const track = appendElement(barRow, "div", "", {
      style: {
        width: "100%",
        height: "4px",
        borderRadius: "999px",
        overflow: "hidden",
        background: trackBg,
      },
    });
    appendElement(track, "div", "", {
      style: {
        width: `${Math.max(relPct, 1.5)}%`,
        height: "100%",
        borderRadius: "999px",
        background: item.color,
      },
    });

    row.addEventListener("mouseenter", () => setActive(idx));
    row.addEventListener("mouseleave", () => setActive(null));
    rowEls.push(row);
  });
}

try {
  const raw = await app.vault.adapter.read(snapshotPath);
  const data = JSON.parse(raw);
  const ranked = groupBy(data.usage_events ?? [], (event) => displayPath(event.project), (event) => tokenTotal(event.usage));
  const total = ranked.reduce((sum, [, value]) => sum + value, 0);
  const dark = document.body.classList.contains("theme-dark");
  const palette = dark
    ? ["#58a6ff", "#56d364", "#c084fc", "#f2cc60", "#ff7b72", "#39c5cf", "#ffa657", "#db61a2"]
    : ["#2563eb", "#16a34a", "#9333ea", "#d97706", "#e11d48", "#0891b2", "#ea580c", "#db2777"];
  renderRankedBreakdown(ranked, total, {
    title: "PROJECT DISTRIBUTION",
    unit: "tokens",
    itemNoun: "projects",
    palette,
    otherColor: dark ? "#6e7681" : "#94a3b8",
    dark,
    parseLabel: (label, isOther) => {
      if (isOther) return { primary: label, secondary: "" };
      const clean = label.replace(/\/+$/, "");
      const idx = clean.lastIndexOf("/");
      if (idx === -1) return { primary: clean, secondary: "" };
      return { primary: clean.slice(idx + 1) || clean, secondary: clean.slice(0, idx) };
    },
  });
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```

## Top Tools

```dataviewjs
const snapshotPath = "__TOKENCHECK_SNAPSHOT_PATH__";
const maxVisibleRows = 8;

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

function groupBy(items, keyFn, valueFn) {
  const map = new Map();
  for (const item of items) {
    const key = keyFn(item);
    if (!key || key.includes("unknown")) continue;
    map.set(key, (map.get(key) ?? 0) + valueFn(item));
  }
  return [...map.entries()].sort((a, b) => b[1] - a[1]);
}

function percentage(value, total) {
  if (!total || !value) return "0%";
  const share = (value / total) * 100;
  return share < 0.1 ? "<0.1%" : `${share.toFixed(1)}%`;
}

const SOURCE_COLORS = {
  claude: { dark: "#f0a060", light: "#d97736" },
  codex: { dark: "#58a6ff", light: "#2563eb" },
  opencode: { dark: "#56d364", light: "#16a34a" },
  pi: { dark: "#f2cc60", light: "#ca8a04" },
  kimi: { dark: "#39c5cf", light: "#0891b2" },
  antigravity: { dark: "#c084fc", light: "#9333ea" },
};

function renderRankedBreakdown(items, total, options) {
  const { title, unit, itemNoun, palette, otherColor, dark, parseLabel } = options;
  if (items.length === 0 || total <= 0) {
    dv.paragraph(`No ${unit} data found.`);
    return;
  }

  const borderColor = dark ? "rgba(255, 255, 255, 0.08)" : "rgba(15, 23, 42, 0.08)";
  const trackBg = dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.06)";
  const hoverBg = dark ? "rgba(255, 255, 255, 0.04)" : "rgba(15, 23, 42, 0.035)";

  const visible = items.slice(0, maxVisibleRows).map(([label, value], index) => ({
    label,
    value,
    isOther: false,
    color: palette[index % palette.length],
  }));
  const rest = items.slice(maxVisibleRows);
  if (rest.length > 0) {
    const otherValue = rest.reduce((sum, [, v]) => sum + v, 0);
    visible.push({
      label: `Other (${rest.length} more)`,
      value: otherValue,
      isOther: true,
      color: otherColor,
    });
  }

  const maxValue = Math.max(...visible.map((row) => row.value), 1);

  const card = appendElement(dv.container, "div", "", {
    attrs: { role: "group", "aria-label": `${title} ${unit} distribution` },
    style: {
      width: "100%",
      maxWidth: "100%",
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
      marginBottom: "0.75rem",
    },
  });
  const headerLeft = appendElement(header, "div", "", {
    style: { display: "inline-flex", alignItems: "center", gap: "0.5rem" },
  });
  appendElement(headerLeft, "span", title, {
    style: {
      color: "var(--text-muted)",
      fontSize: "0.7rem",
      fontWeight: "700",
      letterSpacing: "0.08em",
    },
  });
  appendElement(headerLeft, "span", `${items.length} ${itemNoun}`, {
    style: {
      padding: "0.14rem 0.5rem",
      borderRadius: "999px",
      fontSize: "0.68rem",
      fontWeight: "600",
      fontVariantNumeric: "tabular-nums",
      color: "var(--text-muted)",
      background: dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)",
    },
  });

  const defaultReadout = `${compact(total)} ${unit}`;
  const readout = appendElement(header, "div", defaultReadout, {
    attrs: { "aria-live": "polite" },
    style: {
      color: "var(--text-normal)",
      fontSize: "0.8rem",
      fontWeight: "650",
      fontVariantNumeric: "tabular-nums",
    },
  });

  const ribbon = appendElement(card, "div", "", {
    attrs: { role: "img", "aria-label": `${title} share ribbon` },
    style: {
      display: "flex",
      gap: "2px",
      width: "100%",
      height: "10px",
      borderRadius: "999px",
      overflow: "hidden",
      background: trackBg,
      marginBottom: "0.95rem",
    },
  });

  const segEls = [];
  const rowEls = [];
  const setActive = (activeIdx) => {
    segEls.forEach((el, idx) => {
      el.style.opacity = activeIdx === null || activeIdx === idx ? "1" : "0.28";
    });
    rowEls.forEach((el, idx) => {
      el.style.background = activeIdx === idx ? hoverBg : "transparent";
      el.style.opacity = activeIdx === null || activeIdx === idx ? "1" : "0.52";
    });
    if (activeIdx === null) {
      readout.textContent = defaultReadout;
    } else {
      const item = visible[activeIdx];
      readout.textContent = `${exactNumber.format(item.value)} ${unit} · ${percentage(item.value, total)}`;
    }
  };

  visible.forEach((item, idx) => {
    const sharePct = (item.value / total) * 100;
    const seg = appendElement(ribbon, "div", "", {
      attrs: { "aria-label": `${item.label}: ${compact(item.value)} ${unit} (${percentage(item.value, total)})` },
      style: {
        width: `${Math.max(sharePct, 0.8)}%`,
        height: "100%",
        background: item.color,
        transition: "opacity 120ms ease",
        cursor: "default",
      },
    });
    seg.addEventListener("mouseenter", () => setActive(idx));
    seg.addEventListener("mouseleave", () => setActive(null));
    segEls.push(seg);
  });

  const list = appendElement(card, "div", "", {
    attrs: { role: "list", "aria-label": `${title} ranking` },
    style: { display: "flex", flexDirection: "column", gap: "0.22rem" },
  });

  visible.forEach((item, idx) => {
    const share = percentage(item.value, total);
    const relPct = (item.value / maxValue) * 100;
    const parsed = parseLabel(item.label, item.isOther);

    const row = appendElement(list, "div", "", {
      attrs: { role: "listitem", "aria-label": `${item.label}: ${compact(item.value)} ${unit}, ${share}` },
      style: {
        display: "flex",
        flexDirection: "column",
        gap: "0.3rem",
        padding: "0.45rem 0.55rem",
        borderRadius: "8px",
        transition: "background 120ms ease, opacity 120ms ease",
      },
    });

    const top = appendElement(row, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        justifyContent: "space-between",
        gap: "0.6rem",
        minWidth: "0",
      },
    });

    const left = appendElement(top, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        gap: "0.45rem",
        minWidth: "0",
        flex: "1 1 auto",
      },
    });

    appendElement(left, "span", item.isOther ? "··" : String(idx + 1).padStart(2, "0"), {
      style: {
        width: "1.3rem",
        flexShrink: "0",
        color: "var(--text-faint)",
        fontSize: "0.7rem",
        fontFamily: "var(--font-monospace)",
        fontVariantNumeric: "tabular-nums",
      },
    });

    appendElement(left, "span", "", {
      style: {
        width: "8px",
        height: "8px",
        borderRadius: "2px",
        background: item.color,
        flexShrink: "0",
      },
    });

    if (parsed.badge) {
      const badgeTone = SOURCE_COLORS[parsed.badge.toLowerCase()];
      const badgeColor = badgeTone ? (dark ? badgeTone.dark : badgeTone.light) : item.color;
      appendElement(left, "span", parsed.badge, {
        style: {
          padding: "0.08rem 0.42rem",
          borderRadius: "5px",
          fontSize: "0.66rem",
          fontWeight: "650",
          letterSpacing: "0.02em",
          flexShrink: "0",
          color: badgeColor,
          background: dark ? "rgba(255, 255, 255, 0.06)" : "rgba(15, 23, 42, 0.05)",
        },
      });
    }

    appendElement(left, "span", parsed.primary, {
      style: {
        color: item.isOther ? "var(--text-muted)" : "var(--text-normal)",
        fontSize: "0.82rem",
        fontWeight: item.isOther ? "500" : "600",
        fontFamily: item.isOther ? "inherit" : "var(--font-monospace)",
        overflow: "hidden",
        textOverflow: "ellipsis",
        whiteSpace: "nowrap",
        minWidth: "0",
      },
    });

    const right = appendElement(top, "div", "", {
      style: {
        display: "inline-flex",
        alignItems: "baseline",
        gap: "0.45rem",
        flexShrink: "0",
        fontVariantNumeric: "tabular-nums",
        whiteSpace: "nowrap",
      },
    });
    appendElement(right, "span", compact(item.value), {
      style: {
        color: "var(--text-normal)",
        fontSize: "0.8rem",
        fontWeight: "650",
      },
    });
    appendElement(right, "span", share, {
      style: {
        minWidth: "2.8rem",
        textAlign: "right",
        color: "var(--text-muted)",
        fontSize: "0.72rem",
      },
    });

    const barRow = appendElement(row, "div", "", {
      style: {
        display: "flex",
        alignItems: "center",
        paddingLeft: "1.75rem",
      },
    });
    const track = appendElement(barRow, "div", "", {
      style: {
        width: "100%",
        height: "4px",
        borderRadius: "999px",
        overflow: "hidden",
        background: trackBg,
      },
    });
    appendElement(track, "div", "", {
      style: {
        width: `${Math.max(relPct, 1.5)}%`,
        height: "100%",
        borderRadius: "999px",
        background: item.color,
      },
    });

    row.addEventListener("mouseenter", () => setActive(idx));
    row.addEventListener("mouseleave", () => setActive(null));
    rowEls.push(row);
  });
}

try {
  const raw = await app.vault.adapter.read(snapshotPath);
  const data = JSON.parse(raw);
  const ranked = groupBy(data.tool_events ?? [], (event) => `${event.source}/${event.tool}`, () => 1);
  const total = ranked.reduce((sum, [, value]) => sum + value, 0);
  const dark = document.body.classList.contains("theme-dark");
  const palette = dark
    ? ["#58a6ff", "#56d364", "#c084fc", "#f2cc60", "#ff7b72", "#39c5cf", "#ffa657", "#db61a2"]
    : ["#2563eb", "#16a34a", "#9333ea", "#d97706", "#e11d48", "#0891b2", "#ea580c", "#db2777"];
  renderRankedBreakdown(ranked, total, {
    title: "TOOL CALLS",
    unit: "calls",
    itemNoun: "tools",
    palette,
    otherColor: dark ? "#6e7681" : "#94a3b8",
    dark,
    parseLabel: (label, isOther) => {
      if (isOther) return { badge: "", primary: label };
      const idx = label.indexOf("/");
      if (idx === -1) return { badge: "", primary: label };
      return { badge: label.slice(0, idx), primary: label.slice(idx + 1) };
    },
  });
} catch (error) {
  dv.paragraph(`Could not read ${snapshotPath}: ${error.message}`);
}
```
