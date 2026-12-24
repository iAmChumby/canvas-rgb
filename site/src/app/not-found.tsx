import type { Metadata } from "next";
import { ButtonLink } from "@editor/components/Button";
import { Header } from "../components/Header";
import { Footer } from "../components/Footer";

export const metadata: Metadata = {
  title: "Page not found — canvas-rgb",
};

export default function NotFound() {
  return (
    <>
      <Header home={false} />
      <main className="site-main site-not-found">
        <section className="site-section">
          <div className="site-section-head">
            <p className="eyebrow">404</p>
            <h1 className="site-h1">Page not found</h1>
            <p className="site-sub">
              That address doesn&apos;t exist on this site. The link may be old, or typed wrong.
            </p>
          </div>
          <div className="site-not-found-actions">
            <ButtonLink href="/" variant="primary">
              Home
            </ButtonLink>
            <ButtonLink href="/docs">Docs</ButtonLink>
          </div>
        </section>
      </main>
      <Footer />
    </>
  );
}
