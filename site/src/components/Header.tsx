import { GithubLogo } from "@phosphor-icons/react/ssr";
import { Wordmark } from "@editor/components/BrandMark";
import { Tooltip } from "@editor/components/Tooltip";
import { ThemeToggle } from "./ThemeToggle";

const REPO = "https://github.com/iAmChumby/canvas-rgb";
const BASE = process.env.NEXT_PUBLIC_BASE_PATH ?? "";

const SECTIONS = [
  { hash: "#features", label: "Features" },
  { hash: "#editor", label: "Editor" },
  { hash: "#install", label: "Install" },
  { hash: "#thanks", label: "Thanks" },
];

export function Header({ home = true }: { home?: boolean }) {
  const prefix = home ? "" : `${BASE}/`;
  return (
    <header className="site-header">
      <div className="site-header-inner">
        <a className="site-brand" href={`${prefix}#top`} aria-label="canvas-rgb">
          <Wordmark />
        </a>
        <nav className="site-nav" aria-label="Sections">
          {SECTIONS.map((s) => (
            <a key={s.hash} className="site-nav-link" href={`${prefix}${s.hash}`}>
              {s.label}
            </a>
          ))}
          <a className="site-nav-link" href={`${BASE}/guides`}>
            Guides
          </a>
          <a className="site-nav-link" href={`${BASE}/docs`}>
            Docs
          </a>
        </nav>
        <div className="site-header-actions">
          <Tooltip label="canvas-rgb on GitHub">
            <a className="ibtn site-github" href={REPO} aria-label="canvas-rgb on GitHub">
              <GithubLogo size={18} />
            </a>
          </Tooltip>
          <ThemeToggle />
        </div>
      </div>
    </header>
  );
}
