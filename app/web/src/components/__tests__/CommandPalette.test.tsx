import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { useState } from "react";
import { CommandPalette, type Command } from "@/components/CommandPalette";

// The command palette's keyboard contract (#232), against the WAI-ARIA APG "combobox with a
// listbox popup": the search field is the combobox, the list is a listbox, each row is an
// option, and aria-activedescendant names the row Enter would run. Tab stays inside the palette
// while it is open and focus goes back to the control that opened it on close.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// The original scrollIntoView is put back afterwards, so this file does not leak a no-op
// scrollIntoView into the rest of the suite.
const originalScrollIntoView = Element.prototype.scrollIntoView;

beforeAll(() => {
  // jsdom has no layout, so the palette's "keep the active row in view" call has no method.
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterAll(() => {
  Element.prototype.scrollIntoView = originalScrollIntoView;
});

let ran: string[] = [];
beforeEach(() => {
  ran = [];
});

afterEach(() => {
  cleanup();
});

function commands(): Command[] {
  return [
    // A status line is read, not run: the arrow keys never land on it.
    { id: "status-now", group: "Status", label: "Now playing", hint: "idle", status: true, run: () => {} },
    { id: "status-details", group: "Status", label: "Open the status details", run: () => ran.push("details") },
    { id: "page-home", group: "Pages", label: "Go to Layout", hint: "/", run: () => ran.push("layout") },
    { id: "theme", group: "Appearance", label: "Switch the theme", run: () => ran.push("theme") },
  ];
}

describe("the command palette", () => {
  it("is a combobox over a listbox of options, and the arrows move the active descendant", async () => {
    render(<CommandPalette commands={commands()} onClose={() => {}} />);
    const field = screen.getByRole("combobox", { name: "Search commands" });
    const list = screen.getByRole("listbox");

    // The field owns the popup and says the active row's id.
    expect(field.getAttribute("aria-expanded")).toBe("true");
    expect(field.getAttribute("aria-controls")).toBe(list.id);
    const options = within(list).getAllByRole("option");
    expect(options).toHaveLength(4);
    // One option per row, each with a stable id, and only the active one is selected. The first
    // actionable row is the second row: the status line above it is not one.
    expect(new Set(options.map((o) => o.id)).size).toBe(4);
    expect(options.map((o) => o.getAttribute("aria-selected"))).toEqual(["false", "true", "false", "false"]);
    expect(field.getAttribute("aria-activedescendant")).toBe(options[1]!.id);

    // ArrowDown moves the highlight to the next action row, and the descendant follows it.
    fireEvent.keyDown(document.body, { key: "ArrowDown" });
    await waitFor(() =>
      expect(options.map((o) => o.getAttribute("aria-selected"))).toEqual(["false", "false", "true", "false"]),
    );
    expect(field.getAttribute("aria-activedescendant")).toBe(options[2]!.id);

    // ArrowUp comes back.
    fireEvent.keyDown(document.body, { key: "ArrowUp" });
    await waitFor(() => expect(field.getAttribute("aria-activedescendant")).toBe(options[1]!.id));

    // Enter runs the row the descendant names.
    fireEvent.keyDown(document.body, { key: "Enter" });
    expect(ran).toEqual(["details"]);
  });

  it("resets the highlight to the first row when the filtered list changes (a search), so Enter always has a row to run", async () => {
    render(<CommandPalette commands={commands()} onClose={() => {}} />);
    const field = screen.getByRole("combobox", { name: "Search commands" });

    // Highlight the last row: two ArrowDowns land on "Switch the theme".
    fireEvent.keyDown(document.body, { key: "ArrowDown" });
    fireEvent.keyDown(document.body, { key: "ArrowDown" });
    await waitFor(() =>
      expect(field.getAttribute("aria-activedescendant")).toBe(within(screen.getByRole("listbox")).getAllByRole("option")[3]!.id),
    );

    // Searching narrows the list under the highlight. The highlight resets to the first
    // actionable row, so Enter has a row to run.
    fireEvent.change(field, { target: { value: "status" } });
    const options = within(screen.getByRole("listbox")).getAllByRole("option");
    await waitFor(() => expect(field.getAttribute("aria-activedescendant")).toBe(options[1]!.id));
    fireEvent.keyDown(document.body, { key: "Enter" });
    expect(ran).toEqual(["details"]);
  });

  it("traps Tab and Shift+Tab inside the palette while it is open", async () => {
    render(
      <>
        <button type="button">A key behind the palette</button>
        <CommandPalette commands={commands()} onClose={() => {}} />
      </>,
    );
    const field = screen.getByRole("combobox", { name: "Search commands" });
    await waitFor(() => expect(document.activeElement).toBe(field));
    const panel = screen.getByRole("dialog", { name: "Command palette" });
    // The tab stops: the field and the palette's own keys. The options are not tab stops (APG).
    const items = Array.from(
      panel.querySelectorAll<HTMLElement>('button:not([disabled]):not([tabindex="-1"]), input:not([disabled]):not([tabindex="-1"])'),
    );
    const last = items[items.length - 1]!;

    // Tab from the last key wraps to the first.
    last.focus();
    fireEvent.keyDown(document.body, { key: "Tab" });
    expect(document.activeElement).toBe(items[0]);

    // Shift+Tab from the first key wraps to the last.
    items[0]!.focus();
    fireEvent.keyDown(document.body, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(last);

    // Tab from a key on the page behind the palette comes into the palette, not out of it.
    const behind = screen.getByRole("button", { name: "A key behind the palette" });
    behind.focus();
    fireEvent.keyDown(behind, { key: "Tab" });
    expect(panel.contains(document.activeElement)).toBe(true);
  });

  it("gives focus back to the control that opened it when it closes", async () => {
    function Harness() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button type="button" onClick={() => setOpen(true)}>
            Open the palette
          </button>
          {open && <CommandPalette commands={commands()} onClose={() => setOpen(false)} />}
        </>
      );
    }
    render(<Harness />);
    const opener = screen.getByRole("button", { name: "Open the palette" });
    opener.focus();
    fireEvent.click(opener);
    await screen.findByRole("combobox", { name: "Search commands" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    await waitFor(() => expect(document.activeElement).toBe(opener));
  });

  it("keeps the highlight when the shell rebuilds the same commands (the once-a-second status poll)", async () => {
    const view = render(<CommandPalette commands={commands()} onClose={() => {}} />);
    const field = screen.getByRole("combobox", { name: "Search commands" });
    fireEvent.keyDown(document.body, { key: "ArrowDown" });
    fireEvent.keyDown(document.body, { key: "ArrowDown" });
    const last = within(screen.getByRole("listbox")).getAllByRole("option")[3]!.id;
    await waitFor(() => expect(field.getAttribute("aria-activedescendant")).toBe(last));

    // A new array with the same rows, as every status poll gives: the highlight stays.
    view.rerender(<CommandPalette commands={commands()} onClose={() => {}} />);
    view.rerender(<CommandPalette commands={commands()} onClose={() => {}} />);
    expect(field.getAttribute("aria-activedescendant")).toBe(last);
    fireEvent.keyDown(document.body, { key: "Enter" });
    expect(ran).toEqual(["theme"]);
  });

  it("does not scroll the list back on a rebuilt-but-same command list (#938 A-069)", async () => {
    const scrolled: string[] = [];
    Element.prototype.scrollIntoView = function (this: Element) {
      scrolled.push(this.id);
    } as typeof Element.prototype.scrollIntoView;
    try {
      const view = render(<CommandPalette commands={commands()} onClose={() => {}} />);
      // The opening scroll has happened by now; a status poll rebuild must not scroll again.
      scrolled.length = 0;
      view.rerender(<CommandPalette commands={commands()} onClose={() => {}} />);
      view.rerender(<CommandPalette commands={commands()} onClose={() => {}} />);
      expect(scrolled).toEqual([]);

      // Moving the highlight still scrolls, and a genuinely different list scrolls too.
      fireEvent.keyDown(document.body, { key: "ArrowDown" });
      await waitFor(() => expect(scrolled.length).toBeGreaterThan(0));
      scrolled.length = 0;
      const different: Command[] = [{ id: "only", group: "Pages", label: "Only row", run: () => {} }];
      view.rerender(<CommandPalette commands={different} onClose={() => {}} />);
      await waitFor(() => expect(scrolled.length).toBeGreaterThan(0));
    } finally {
      Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
    }
  });

  it("keeps the options out of the tab order, so Tab never moves focus off the field onto a row", async () => {
    render(<CommandPalette commands={commands()} onClose={() => {}} />);
    for (const option of within(screen.getByRole("listbox")).getAllByRole("option")) {
      if (option.tagName === "BUTTON") expect(option.getAttribute("tabindex")).toBe("-1");
    }
  });

  it("renders the empty line outside the listbox and closes aria-expanded when nothing matches", async () => {
    render(<CommandPalette commands={commands()} onClose={() => {}} />);
    const field = screen.getByRole("combobox", { name: "Search commands" });
    const list = screen.getByRole("listbox");

    fireEvent.change(field, { target: { value: "zzzz" } });

    // The empty line is not a child of the listbox (only options are there); it is its own status.
    // It repeats the search and offers the step back (#747).
    expect(within(list).queryByText(/Nothing matches/)).toBeNull();
    expect(screen.getByText(/Nothing matches “zzzz”\. Try another word\./)).toBeTruthy();
    // The popup says it is closed while there is nothing in it.
    expect(field.getAttribute("aria-expanded")).toBe("false");
    // Clear search brings the full list back in one step (#747).
    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect(screen.getAllByRole("option")).toHaveLength(4);
    expect(field.getAttribute("aria-expanded")).toBe("true");
  });

  it("gives every row a unique id even when two command ids sanitise to the same string", () => {
    const clash: Command[] = [
      { id: "a b", group: "Pages", label: "First", run: () => {} },
      { id: "a/b", group: "Pages", label: "Second", run: () => {} },
    ];
    render(<CommandPalette commands={clash} onClose={() => {}} />);
    const ids = within(screen.getByRole("listbox")).getAllByRole("option").map((o) => o.id);
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("leaves focus where a command put it instead of stealing it back to the opener", async () => {
    function Harness() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button type="button" onClick={() => setOpen(true)}>
            Open the palette
          </button>
          <button type="button">Elsewhere</button>
          {open && (
            <CommandPalette
              commands={[
                { id: "focus-moving", group: "Pages", label: "Move the focus", run: () => screen.getByRole("button", { name: "Elsewhere" }).focus() },
              ]}
              onClose={() => setOpen(false)}
            />
          )}
        </>
      );
    }
    render(<Harness />);
    const opener = screen.getByRole("button", { name: "Open the palette" });
    opener.focus();
    fireEvent.click(opener);
    await screen.findByRole("combobox", { name: "Search commands" });
    fireEvent.keyDown(document.body, { key: "Enter" });
    // The command moved focus itself; the palette's unmount must not pull it back to the opener.
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Elsewhere" })));
  });

  it("returns focus to the opener when the command did not move it (a navigating command)", async () => {
    function Harness() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button type="button" onClick={() => setOpen(true)}>
            Open the palette
          </button>
          {open && (
            // A navigating command moves the page, not the focus: it touches no element.
            <CommandPalette
              commands={[{ id: "go", group: "Pages", label: "Go to Layout", run: () => {} }]}
              onClose={() => setOpen(false)}
            />
          )}
        </>
      );
    }
    render(<Harness />);
    const opener = screen.getByRole("button", { name: "Open the palette" });
    opener.focus();
    fireEvent.click(opener);
    await screen.findByRole("combobox", { name: "Search commands" });
    fireEvent.keyDown(document.body, { key: "Enter" });
    await waitFor(() => expect(document.activeElement).toBe(opener));
  });

  it("finds a row by its keywords and ranks a label match above a keywords-only match", async () => {
    const docsCommands: Command[] = [
      {
        id: "desc-only",
        group: "Documentation",
        label: "Effects guide",
        keywords: "effects guide guides painting with light and color",
        run: () => ran.push("desc"),
      },
      {
        id: "title-match",
        group: "Documentation",
        label: "Painting reference",
        keywords: "painting reference reference",
        run: () => ran.push("title"),
      },
    ];
    render(<CommandPalette commands={docsCommands} onClose={() => {}} />);
    const field = screen.getByRole("combobox", { name: "Search commands" });
    fireEvent.change(field, { target: { value: "painting" } });
    const options = within(screen.getByRole("listbox")).getAllByRole("option");
    expect(options).toHaveLength(2);
    expect(options[0]?.textContent).toContain("Painting reference");
    expect(options[1]?.textContent).toContain("Effects guide");
  });

  it("finds a command with one letter wrong and with the words in another order", async () => {
    const fuzzyCommands: Command[] = [
      { id: "settings", group: "Pages", label: "Open settings", run: () => ran.push("settings") },
      { id: "fan-curve", group: "Pages", label: "Fan curve", run: () => ran.push("fan-curve") },
      { id: "fan-only", group: "Pages", label: "Fan speed", run: () => ran.push("fan-only") },
    ];
    render(<CommandPalette commands={fuzzyCommands} onClose={() => {}} />);
    const field = screen.getByRole("combobox", { name: "Search commands" });
    // One letter wrong: "sttings" for settings.
    fireEvent.change(field, { target: { value: "sttings" } });
    expect(within(screen.getByRole("listbox")).getAllByRole("option").map((o) => o.textContent)).toEqual(["Open settings"]);
    // The words in another order: every word must match, so the fan-only row drops out.
    fireEvent.change(field, { target: { value: "curve fan" } });
    expect(within(screen.getByRole("listbox")).getAllByRole("option").map((o) => o.textContent)).toEqual(["Fan curve"]);
  });

  it("reads a query as a typo only when nothing matches it as typed", async () => {
    const ranked: Command[] = [
      { id: "fuzzy", group: "Pages", label: "Xettings list", run: () => {} },
      { id: "exact", group: "Pages", label: "Settings", run: () => {} },
    ];
    render(<CommandPalette commands={ranked} onClose={() => {}} />);
    fireEvent.change(screen.getByRole("combobox", { name: "Search commands" }), { target: { value: "settings" } });
    expect(within(screen.getByRole("listbox")).getAllByRole("option").map((o) => o.textContent)).toEqual([
      "Settings",
    ]);
  });

  it("does not list a row because the letters of a typo are scattered over its description", async () => {
    const long: Command[] = [
      { id: "guide", group: "Docs", label: "Effects guide", keywords: "find and tune every new picture, fast and in order", run: () => {} },
      { id: "fans", group: "Pages", label: "Fans", run: () => {} },
    ];
    render(<CommandPalette commands={long} onClose={() => {}} />);
    const field = screen.getByRole("combobox", { name: "Search commands" });
    fireEvent.change(field, { target: { value: "fans" } });
    expect(within(screen.getByRole("listbox")).getAllByRole("option").map((o) => o.textContent)).toEqual(["Fans"]);
    fireEvent.change(field, { target: { value: "fabs" } });
    expect(within(screen.getByRole("listbox")).getAllByRole("option").map((o) => o.textContent)).toEqual(["Fans"]);
  });

  it("names each group once when a row matched by its keywords only", async () => {
    const mixed: Command[] = [
      { id: "a", group: "Go to", label: "Lights", keywords: "missing device", run: () => {} },
      { id: "b", group: "Go to", label: "Missing parts", run: () => {} },
      { id: "c", group: "Actions", label: "Find missing lights", run: () => {} },
    ];
    render(<CommandPalette commands={mixed} onClose={() => {}} />);
    fireEvent.change(screen.getByRole("combobox", { name: "Search commands" }), { target: { value: "missing" } });
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual([
      "Missing parts",
      "Lights",
      "Find missing lights",
    ]);
    expect(screen.getAllByText("Go to")).toHaveLength(1);
    expect(screen.getAllByText("Actions")).toHaveLength(1);
  });
});
