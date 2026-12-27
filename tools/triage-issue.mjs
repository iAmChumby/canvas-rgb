// Deterministic, untrusted-input-safe issue classifier for canvas-rgb (#1121).
//
// Reads a GitHub issue event file (or explicit inputs) and prints a classification-only Markdown
// draft. Never copies text from the issue title or body into its output, so untrusted text cannot
// inject shell commands, workflow commands (::), Markdown tables, or prompt instructions.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = fileURLToPath(new URL("..", import.meta.url));
const DRAFT_HEADER = "Draft triage. Do not post without approval.";

const SECURITY_RE =
  /\b(vulnerability|vulnerabilities|exploit|exploits|privilege|elevation|privesc|api[- ]?token|bypass|sandbox escape|rce|remote code execution|hijack|spoof|cve-\d{4}-\d+|security)\b/i;

const VERSION_RE = /(?<![\d.])v?(\d{1,2}\.\d{1,2}\.\d{1,2})(?![\d.])/i;
// A file attached on GitHub. A zip that is only named in the text is not one.
const ZIP_RE = /https:\/\/github\.com\/(?:user-attachments|[\w.-]+\/[\w.-]+)\/files\/\d+\/[^\s)]*\.zip\b/i;

const SIGNATURES = [
  ["safe start", /safe[- ]start|stopped unexpectedly|restart loop|unclean[_ ]streak/i],
  ["PawnIO", /pawnio|pawn\s*io/i],
  ["SignalRGB", /signalrgb|signal\s*rgb/i],
  ["OpenRGB", /openrgb|open\s*rgb/i],
  ["not answering", /not answering|unresponsive|connection refused|\b9430\b/i],
  ["error 1167", /error\s*1167|\b1167\b/i],
];

function safeIssueNumber(value) {
  const n = Number(value);
  if (!Number.isSafeInteger(n) || n <= 0) return null;
  return n;
}

function safeSemver(value) {
  if (typeof value !== "string") return null;
  const trimmed = value.trim().replace(/^v/i, "");
  if (!/^\d{1,3}\.\d{1,3}\.\d{1,3}$/.test(trimmed)) return null;
  if (trimmed === "0.0.0") return null;
  return trimmed;
}

function compareSemver(a, b) {
  const pa = a.split(".").map((p) => Number.parseInt(p, 10));
  const pb = b.split(".").map((p) => Number.parseInt(p, 10));
  for (let i = 0; i < 3; i++) {
    if (pa[i] !== pb[i]) return pa[i] - pb[i];
  }
  return 0;
}

function readSection(body, heading) {
  const target = heading.toLowerCase();
  const lines = body.split("\n");
  let inside = false;
  const out = [];
  for (const line of lines) {
    const h = line.match(/^###\s+(.+?)\s*$/);
    if (h) {
      if (inside) break;
      if (h[1].toLowerCase() === target) {
        inside = true;
        continue;
      }
    }
    if (inside) out.push(line);
  }
  return inside ? out.join("\n").trim() : null;
}

function stripNotPresentLines(section) {
  return section
    .split("\n")
    .filter((line) => !/\bnot present\b|_No response_/i.test(line))
    .join("\n");
}

function removeSection(body, heading) {
  const target = heading.toLowerCase();
  const lines = body.split("\n");
  let skipping = false;
  const out = [];
  for (const line of lines) {
    const h = line.match(/^###\s+(.+?)\s*$/);
    if (h) {
      skipping = h[1].toLowerCase() === target;
      if (skipping) continue;
    }
    if (!skipping) out.push(line);
  }
  return out.join("\n");
}

function extractVersion(title, body) {
  const versionSection = readSection(body, "canvas-rgb version");
  if (versionSection && !/^_No response_$/i.test(versionSection)) {
    const m = versionSection.match(VERSION_RE);
    const v = m ? safeSemver(m[1]) : null;
    if (v) return v;
  }
  const m = `${title}\n${body}`.match(VERSION_RE);
  return m ? safeSemver(m[1]) : null;
}

function readLatestVersion(cargoTomlPath) {
  try {
    const toml = fs.readFileSync(cargoTomlPath, "utf8").replace(/\r\n/g, "\n");
    const section = toml.split("[workspace.package]")[1]?.split(/\n\[/)[0] ?? "";
    const match = section.match(/^version\s*=\s*"([^"]+)"/m);
    return match ? safeSemver(match[1]) : null;
  } catch {
    return null;
  }
}

export function classifyIssue({ number, title = "", body = "", latestVersion = null }) {
  const safeNum = safeIssueNumber(number);
  const safeTitle = typeof title === "string" ? title : "";
  const safeBody = typeof body === "string" ? body.replace(/\r\n/g, "\n") : "";
  const latest = safeSemver(latestVersion);
  const fullText = `${safeTitle}\n${safeBody}`;

  if (SECURITY_RE.test(fullText)) {
    return {
      number: safeNum,
      security: true,
    };
  }

  const version = extractVersion(safeTitle, safeBody);
  let versionStatus = "missing";
  if (version && latest) {
    const cmp = compareSemver(version, latest);
    versionStatus = cmp === 0 ? "latest" : cmp < 0 ? "older" : "newer";
  } else if (version) {
    versionStatus = "found";
  }

  const hasZip = ZIP_RE.test(safeBody);

  const checksSection = readSection(safeBody, "Checks run by canvas-rgb");
  const hasChecks = Boolean(checksSection && !/^_No response_$/i.test(checksSection));

  // Avoid false positives when the issue form says "SignalRGB: not present".
  const otherApps = readSection(safeBody, "Other RGB software");
  const signatureText = [
    safeTitle,
    removeSection(safeBody, "Other RGB software"),
    otherApps ? stripNotPresentLines(otherApps) : "",
  ].join("\n");

  const signatures = SIGNATURES.filter(([, re]) => re.test(signatureText)).map(([label]) => label);

  return {
    number: safeNum,
    security: false,
    version,
    latestVersion: latest,
    versionStatus,
    hasZip,
    hasChecks,
    signatures,
  };
}

export function formatDraft(result) {
  const issueLabel = result.number !== null ? `#${result.number}` : "#unknown";
  const lines = [DRAFT_HEADER, "", `- Issue: ${issueLabel}`];

  if (result.security) {
    lines.push("- Security: check this one by hand");
    lines.push("- Next step: Do not quote details publicly. See SECURITY.md.");
  } else {
    let versionLine = "not found";
    if (result.versionStatus === "latest") versionLine = `matches latest (${result.latestVersion})`;
    else if (result.versionStatus === "older")
      versionLine = `older than latest (${result.version} vs ${result.latestVersion})`;
    else if (result.versionStatus === "newer")
      versionLine = `newer than latest (${result.version} vs ${result.latestVersion})`;
    else if (result.versionStatus === "found") versionLine = result.version;

    lines.push(`- Version: ${versionLine}`);
    lines.push(`- Diagnostics zip: ${result.hasZip ? "yes" : "no"}`);
    lines.push(`- Checks section: ${result.hasChecks ? "present" : "absent"}`);
    lines.push(`- Known signatures: ${result.signatures.length ? result.signatures.join(", ") : "none"}`);
    lines.push("- Security: no match");
    lines.push(
      result.hasZip
        ? "- Next step: Review locally using docs/triage.md before drafting a reply."
        : "- Next step: Ask for the scrubbed diagnostics zip from Save diagnostics.",
    );
  }

  const out = `${lines.join("\n")}\n`;
  if (/^\s*::/m.test(out)) {
    throw new Error("Refusing to emit a workflow command line.");
  }
  return out;
}

function parseArgs(argv) {
  const out = { out: null, cargoToml: path.join(REPO_ROOT, "Cargo.toml") };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--out" && argv[i + 1]) out.out = argv[++i];
    else if (argv[i] === "--cargo-toml" && argv[i + 1]) out.cargoToml = argv[++i];
    else throw new Error(`Unknown argument: ${argv[i]}`);
  }
  return out;
}

async function loadIssueFromEnv() {
  const eventPath = process.env.GITHUB_EVENT_PATH;
  const eventName = process.env.GITHUB_EVENT_NAME;

  if (eventName === "workflow_dispatch") {
    const repo = process.env.GITHUB_REPOSITORY ?? "";
    const rawNum = process.env.ISSUE_NUMBER ?? "";
    if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repo)) {
      throw new Error("Invalid repository name.");
    }
    if (!/^\d+$/.test(rawNum)) {
      throw new Error("Issue number must contain digits only.");
    }
    const url = `https://api.github.com/repos/${repo}/issues/${rawNum}`;
    const res = await fetch(url, {
      redirect: "error",
      headers: {
        Accept: "application/vnd.github+json",
        "User-Agent": "canvas-rgb-issue-triage",
      },
    });
    if (!res.ok) throw new Error(`GitHub API returned HTTP ${res.status}.`);
    const data = await res.json();
    return { number: data.number, title: data.title, body: data.body };
  }

  if (eventPath && fs.existsSync(eventPath)) {
    const event = JSON.parse(fs.readFileSync(eventPath, "utf8"));
    const issue = event.issue;
    if (!issue) throw new Error("No issue object in event JSON.");
    return { number: issue.number, title: issue.title, body: issue.body };
  }

  return {
    number: process.env.ISSUE_NUMBER,
    title: process.env.ISSUE_TITLE ?? "",
    body: process.env.ISSUE_BODY ?? "",
  };
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const issue = await loadIssueFromEnv();
  const latestVersion = readLatestVersion(args.cargoToml);
  const result = classifyIssue({ ...issue, latestVersion });
  const draft = formatDraft(result);

  if (args.out) {
    fs.mkdirSync(path.dirname(args.out), { recursive: true });
    fs.writeFileSync(args.out, draft, "utf8");
  }
  if (process.env.GITHUB_STEP_SUMMARY) {
    fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, draft, "utf8");
  }
  process.stdout.write(draft);
}

const isEntrypoint = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isEntrypoint) {
  main().catch((err) => {
    process.stderr.write(`${err.message}\n`);
    process.exit(1);
  });
}
