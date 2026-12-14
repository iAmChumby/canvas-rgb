import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { RegionNav } from "@/shell/RegionNav";

// F6 / Shift+F6 cycles the page's regions and the skip link is the first stop (#723, AK-32).

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(cleanup);

const mount = () =>
  render(
    <>
      <RegionNav />
      <main id="workspace" tabIndex={-1}>
        <nav className="rail" aria-label="Pages">
          <a href="/effects/">Effects</a>
        </nav>
        <div data-f6-region="gallery" role="region" aria-label="Effects gallery" tabIndex={-1}>
          <button>Tile</button>
        </div>
        <div data-f6-region="inspector" role="region" aria-label="Inspector" tabIndex={-1}>
          <button>Play on</button>
        </div>
      </main>
    </>,
  );

describe("F6 region cycling (#723)", () => {
  it("the skip link is the first stop and puts the keyboard on the workspace", () => {
    const { container } = mount();
    const first = container.querySelector<HTMLElement>('a[href], button, [tabindex]:not([tabindex="-1"])');
    const skip = screen.getByRole("link", { name: "Skip to workspace" });
    expect(first).toBe(skip);
    fireEvent.click(skip);
    expect(document.activeElement).toBe(screen.getByRole("main"));
  });

  it("cycles the rail, the gallery and the inspector, forwards and back, wrapping", () => {
    const { container } = mount();
    const rail = container.querySelector<HTMLElement>("nav.rail")!;
    const gallery = screen.getByRole("region", { name: "Effects gallery" });
    const inspector = screen.getByRole("region", { name: "Inspector" });

    fireEvent.keyDown(document.body, { key: "F6" });
    expect(document.activeElement).toBe(rail);
    fireEvent.keyDown(rail, { key: "F6" });
    expect(document.activeElement).toBe(gallery);
    fireEvent.keyDown(gallery, { key: "F6" });
    expect(document.activeElement).toBe(inspector);
    fireEvent.keyDown(inspector, { key: "F6" });
    expect(document.activeElement).toBe(rail);

    fireEvent.keyDown(rail, { key: "F6", shiftKey: true });
    expect(document.activeElement).toBe(inspector);
    fireEvent.keyDown(inspector, { key: "F6", shiftKey: true });
    expect(document.activeElement).toBe(gallery);
  });

  it("leaves the keyboard alone while a modal dialog is open", () => {
    render(
      <>
        <RegionNav />
        <nav className="rail" aria-label="Pages">
          <a href="/effects/">Effects</a>
        </nav>
        <div role="dialog" aria-modal="true" aria-label="Name the stack">
          <button>Save</button>
        </div>
      </>,
    );
    const save = screen.getByRole("button", { name: "Save" });
    save.focus();
    fireEvent.keyDown(save, { key: "F6" });
    expect(document.activeElement).toBe(save);
  });

  it("does nothing while a modal is in the document, wherever the focus is", () => {
    render(
      <>
        <RegionNav />
        <nav className="rail" aria-label="Pages">
          <a href="/effects/">Effects</a>
        </nav>
        <div data-f6-region="gallery" role="region" aria-label="Effects gallery" tabIndex={-1}>
          <button>Tile</button>
        </div>
        <div role="dialog" aria-modal="true" aria-label="A prompt">
          <button>Save</button>
        </div>
      </>,
    );
    // The focus is outside the modal, and F6 still does not move it behind the modal.
    const gallery = screen.getByRole("region", { name: "Effects gallery" });
    gallery.focus();
    fireEvent.keyDown(gallery, { key: "F6" });
    expect(document.activeElement).toBe(gallery);
  });

  it("skips a pane behind an inert layer", () => {
    const { container } = render(
      <>
        <RegionNav />
        <nav className="rail" aria-label="Pages">
          <a href="/effects/">Effects</a>
        </nav>
        <div data-f6-region="gallery" role="region" aria-label="Effects gallery" inert>
          <button>Tile</button>
        </div>
        <div data-f6-region="inspector" role="region" aria-label="Inspector" tabIndex={-1}>
          <button>Play on</button>
        </div>
      </>,
    );
    const rail = container.querySelector<HTMLElement>("nav.rail")!;
    fireEvent.keyDown(document.body, { key: "F6" });
    expect(document.activeElement).toBe(rail);
    fireEvent.keyDown(rail, { key: "F6" });
    expect(document.activeElement).toBe(screen.getByRole("region", { name: "Inspector" }));
  });
});
