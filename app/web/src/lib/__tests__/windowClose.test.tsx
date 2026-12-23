// Closing the installed app's window with unsaved work (#889). The shell holds the close and asks;
// these play the shell's side and check what the person sees and what the shell is told.

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUnsavedPage, type SaveResult } from "@/lib/useUnsavedPage";
import { requestNavigation } from "@/lib/navigationGuard";
import { closeAfter, listenForWindowClose } from "@/lib/windowClose";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let ask: (n: number) => void;
const invoke = vi.fn(async () => null);
const listen = vi.fn(async (event: string, handler: (e: { payload: unknown }) => void) => {
  expect(event).toBe("canvas://close-ask");
  ask = (n) => handler({ payload: { ask: n } });
  return () => undefined;
});

beforeEach(async () => {
  window.__TAURI__ = { core: { invoke }, event: { listen } };
  invoke.mockClear();
  await listenForWindowClose();
});
afterEach(() => {
  cleanup();
  delete window.__TAURI__;
});

const answers = () => invoke.mock.calls.map((c) => (c as unknown[])[1]);
const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const askAndSettle = async (n: number) => {
  act(() => ask(n));
  await settle();
};
const press = async (name: string) => {
  fireEvent.click(screen.getByRole("button", { name }));
  await settle();
};

function Page({ save, edited = true }: { save: () => Promise<SaveResult>; edited?: boolean }) {
  const [dirty, setDirty] = useState(edited);
  return (
    <>
      {useUnsavedPage({
        dirty,
        sentinel: "test",
        subject: "page",
        save: async () => {
          const result = await save();
          if (result === "saved") setDirty(false);
          return result;
        },
        discard: () => setDirty(false),
      })}
    </>
  );
}

const saved = async (): Promise<SaveResult> => "saved";

describe("a window close asked by the shell", () => {
  it("goes at once when nothing is unsaved", async () => {
    render(<Page save={saved} edited={false} />);
    await askAndSettle(1);
    expect(answers()).toEqual([{ ask: 1, held: false, again: false }]);
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("shows the page's own question and holds the window", async () => {
    render(<Page save={saved} />);
    await askAndSettle(1);
    expect(screen.getByRole("alertdialog", { name: "Unsaved changes" })).toBeTruthy();
    expect(answers()).toEqual([{ ask: 1, held: true, again: false }]);
  });

  it("stays on Keep editing", async () => {
    render(<Page save={saved} />);
    await askAndSettle(1);
    await press("Keep editing");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(answers()).toEqual([{ ask: 1, held: true, again: false }]);
  });

  it("closes on Discard", async () => {
    render(<Page save={saved} />);
    await askAndSettle(1);
    await press("Discard");
    expect(answers()).toEqual([
      { ask: 1, held: true, again: false },
      { ask: 1, held: false, again: false },
    ]);
  });

  it("closes after a Save that worked", async () => {
    render(<Page save={saved} />);
    await askAndSettle(1);
    await press("Save");
    expect(answers().at(-1)).toEqual({ ask: 1, held: false, again: false });
  });

  it("stays open after a Save that failed", async () => {
    render(<Page save={async () => "failed"} />);
    await askAndSettle(1);
    await press("Save");
    expect(answers()).toEqual([{ ask: 1, held: true, again: false }]);
  });

  it("answers a second press with the same one question, and closes under that press", async () => {
    render(<Page save={saved} />);
    await askAndSettle(1);
    await askAndSettle(2);
    expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
    await press("Discard");
    expect(answers().at(-1)).toEqual({ ask: 2, held: false, again: true });
  });
});

// Which press the shell is hearing about (#889): a question a close put up and nobody answered
// keeps what it was asked for (a Quit stays a Quit), and one that was kept from does not.
describe("whether the close's question was already up", () => {
  const again = () => (answers().at(-1) as { again: boolean }).again;

  it("is told on a second press over the question, and not after Keep editing", async () => {
    render(<Page save={saved} />);
    await askAndSettle(1);
    expect(again()).toBe(false);
    await askAndSettle(2);
    expect(again()).toBe(true);
    await press("Keep editing");
    await askAndSettle(3);
    expect(again()).toBe(false);
  });

  it("is not told for a question a page change put up", async () => {
    render(<Page save={saved} />);
    await askAndSettle(1);
    await press("Keep editing");
    act(() => void requestNavigation(() => undefined));
    await askAndSettle(2);
    expect(again()).toBe(false);
  });

  it("waits for work the page is still doing before it lets the window go", async () => {
    render(<Page save={saved} edited={false} />);
    let done: () => void = () => {};
    closeAfter(new Promise<void>((r) => (done = r)));
    await askAndSettle(1);
    expect(answers()).toEqual([]);
    done();
    await settle();
    expect(answers()).toEqual([{ ask: 1, held: false, again: false }]);
  });
});
