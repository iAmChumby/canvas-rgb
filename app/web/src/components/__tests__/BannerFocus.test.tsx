import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { Banner } from "@/components/Banner";

afterEach(cleanup);

const page = (notice: boolean) => (
  <>
    {notice && (
      <Banner tone="work" icon={null} title="A release is out">
        <button type="button">Later</button>
      </Banner>
    )}
    <main id="workspace" tabIndex={-1}>
      <button type="button">On the page</button>
    </main>
  </>
);

it("a notice that goes while its key has the focus hands the focus to the page", () => {
  const view = render(page(true));
  screen.getByRole("button", { name: "Later" }).focus();
  view.rerender(page(false));
  expect(document.activeElement).toBe(screen.getByRole("main"));
});

it("a notice that goes by itself leaves the focus where it is", () => {
  const view = render(page(true));
  const key = screen.getByRole("button", { name: "On the page" });
  key.focus();
  view.rerender(page(false));
  expect(document.activeElement).toBe(key);
});
