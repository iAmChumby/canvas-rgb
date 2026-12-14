// Issue #722: every dialog, sheet and menu takes the keyboard when it opens, keeps Tab inside,
// closes on Escape, and gives the keyboard back to the control that opened it. These are the
// surfaces that live in this folder: a popover menu, a panel that holds only text, and the
// stack name prompt. The views' own surfaces are checked beside their own screens.

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { useRef, useState } from "react";

import { NameStackDialog } from "@/views/effects/StackOverlays";
import { Popover } from "@/components/Popover";
import { useFocusTrap } from "@/components/useFocusTrap";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  } as unknown as typeof ResizeObserver;
});

afterEach(cleanup);

/** A panel with no control in it: the status details panel's shape. Escape is its only key. */
function TextPanel({ onClose }: { onClose: () => void }) {
  const panel = useRef<HTMLDivElement>(null);
  useFocusTrap({ panelRef: panel, onEscape: onClose });
  return (
    <div ref={panel} role="dialog" aria-label="Details">
      Only words here.
    </div>
  );
}

function TextHost() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button onClick={() => setOpen(true)}>Open</button>
      {open && <TextPanel onClose={() => setOpen(false)} />}
    </>
  );
}

function PopoverHost() {
  const anchor = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  return (
    <>
      <button ref={anchor} onClick={() => setOpen((o) => !o)}>
        Open
      </button>
      <Popover anchor={anchor} open={open} onClose={() => setOpen(false)} label="Actions">
        <button>Rename</button>
        <button>Duplicate</button>
        <button>Delete</button>
      </Popover>
    </>
  );
}

function NamingHost() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button onClick={() => setOpen(true)}>Save stack</button>
      {open && (
        <NameStackDialog
          nameDraft="Sunset"
          namingError={null}
          onChange={() => {}}
          onEnter={() => setOpen(false)}
          onEscape={() => setOpen(false)}
          onCancel={() => setOpen(false)}
        />
      )}
    </>
  );
}

const panel = () => screen.getByRole("dialog");

describe("a panel that holds only text (#722)", () => {
  it("takes the keyboard itself, closes on Escape, and gives it back to the opener", () => {
    render(<TextHost />);
    const opener = screen.getByRole("button", { name: "Open" });
    opener.focus();
    fireEvent.click(opener);
    const dialog = panel();
    expect(document.activeElement).toBe(dialog);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(opener);
  });
});

describe("a popover menu (#722)", () => {
  it("opens on its first item, walks the items with the arrow keys, and Tab wraps", () => {
    render(<PopoverHost />);
    fireEvent.click(screen.getByRole("button", { name: "Open" }));
    const rename = screen.getByRole("button", { name: "Rename" });
    const duplicate = screen.getByRole("button", { name: "Duplicate" });
    const del = screen.getByRole("button", { name: "Delete" });
    expect(document.activeElement).toBe(rename);
    fireEvent.keyDown(rename, { key: "ArrowDown" });
    expect(document.activeElement).toBe(duplicate);
    fireEvent.keyDown(duplicate, { key: "ArrowUp" });
    expect(document.activeElement).toBe(rename);
    fireEvent.keyDown(rename, { key: "ArrowUp" });
    expect(document.activeElement).toBe(del);
    fireEvent.keyDown(del, { key: "Tab" });
    expect(document.activeElement).toBe(rename);
  });

  it("closes on Escape from any item and returns the keyboard to its trigger", async () => {
    render(<PopoverHost />);
    const opener = screen.getByRole("button", { name: "Open" });
    opener.focus();
    fireEvent.click(opener);
    fireEvent.keyDown(screen.getByRole("button", { name: "Delete" }), { key: "Escape" });
    expect(document.activeElement).toBe(opener);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});

describe("the stack name prompt (#722)", () => {
  it("keeps the name field's focus, wraps Tab, closes on Escape from a button, and returns focus", async () => {
    render(<NamingHost />);
    const opener = screen.getByRole("button", { name: "Save stack" });
    opener.focus();
    fireEvent.click(opener);
    const dialog = panel();
    const field = screen.getByRole("textbox", { name: "Stack name" });
    expect(document.activeElement).toBe(field);

    // The last key is Cancel (Save | Cancel, #749): Tab from it wraps to the first, Close.
    const save = screen.getByRole("button", { name: "Save" });
    const cancel = screen.getByRole("button", { name: "Cancel" });
    cancel.focus();
    fireEvent.keyDown(cancel, { key: "Tab" });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));

    save.focus();
    fireEvent.keyDown(save, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(opener);
    expect(dialog.isConnected).toBe(false);
  });
});

/** A sheet with a bubble trap that opened first, and a menu opened inside it later. */
function SheetWithMenu({ onSheetClose, onMenuClose }: { onSheetClose: () => void; onMenuClose: () => void }) {
  const sheet = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const [menu, setMenu] = useState(false);
  // The sheet's Escape closes the sheet whatever is open in it, as the phone Tune sheet's does.
  useFocusTrap({ panelRef: sheet, onEscape: onSheetClose, capture: false });
  return (
    <div ref={sheet} role="dialog" aria-label="Tune">
      <button ref={trigger} type="button" onClick={() => setMenu(true)}>
        Choose
      </button>
      <Popover
        anchor={trigger}
        open={menu}
        onClose={() => {
          setMenu(false);
          onMenuClose();
        }}
        label="Choose effect"
      >
        <button type="button">Aurora</button>
      </Popover>
    </div>
  );
}

describe("a menu opened inside a sheet (#722)", () => {
  it("takes the Escape: the menu closes and the sheet stays open", async () => {
    const closed: string[] = [];
    render(<SheetWithMenu onSheetClose={() => closed.push("sheet")} onMenuClose={() => closed.push("menu")} />);
    fireEvent.click(screen.getByRole("button", { name: "Choose" }));
    await screen.findByRole("button", { name: "Aurora" });
    fireEvent.keyDown(screen.getByRole("button", { name: "Aurora" }), { key: "Escape" });
    expect(closed).toEqual(["menu"]);
    // The next Escape belongs to the sheet.
    await waitFor(() => expect(screen.queryByRole("button", { name: "Aurora" })).toBeNull());
    fireEvent.keyDown(screen.getByRole("button", { name: "Choose" }), { key: "Escape" });
    expect(closed).toEqual(["menu", "sheet"]);
  });
});
