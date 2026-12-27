/**
 * The canvas-rgb easel wordmark used in the front page header, hero and footer.
 */

export function BrandWordmark() {
  return (
    <>
      c
      <svg viewBox="0 0 12 14" aria-hidden="true">
        <path d="M6 9.4V13.4" opacity=".45" />
        <path d="M6 1.3L2 13.4M6 1.3L10 13.4" />
        <rect x="1.1" y="3.5" width="9.8" height="6.1" rx="1.3" fill="currentColor" stroke="none" />
      </svg>
      nvas
      <b>rgb</b>
    </>
  );
}

export function HeroWordmark({ lampRef }: { lampRef: React.RefObject<HTMLCanvasElement | null> }) {
  return (
    <div className="fp-word" aria-hidden="true">
      c
      <span className="fp-easel">
        <svg viewBox="0 0 12 13.8" preserveAspectRatio="none">
          <path d="M6 .8L2 13.2M6 .8L10 13.2" />
          <path d="M6 9.4V12.4" opacity=".55" />
        </svg>
        <canvas id="lamp" ref={lampRef} width={80} height={50} />
      </span>
      nvas
      <b>rgb</b>
    </div>
  );
}
