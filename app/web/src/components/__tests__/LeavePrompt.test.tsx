// The unsaved-changes prompt's commit row (#749): Save, Discard, Keep editing, left to right as
// a Windows commit row reads, and the keyboard opens on Keep editing even though Save is first.
// jsdom does no layout, so the order is read from the footer's buttons, the way the screen
// reader and the Tab key meet them; the focus assertion is the opening focus.

import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import { createRef, useEffect, type ReactNode, type RefObject } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LeavePrompt } from "@/components/LeavePrompt";

afterEach(cleanup);

function open(subject = "stack") {
  const promptRef = createRef<HTMLDivElement>();
  const onKeepEditing = vi.fn();
  const onDiscard = vi.fn();
  const onSave = vi.fn();
  render(
    <LeavePrompt
      promptRef={promptRef}
      saveState="idle"
      subject={subject}
      onKeepEditing={onKeepEditing}
      onDiscard={onDiscard}
      onSave={onSave}
    />,
  );
  const dialog = screen.getByRole("alertdialog", { name: "Unsaved changes" });
  return { dialog, promptRef, onKeepEditing, onDiscard, onSave };
}

describe("the unsaved-changes prompt", () => {
  it("reads Save, Discard, Keep editing in the footer", () => {
    const { dialog } = open();
    const foot = dialog.querySelector(".rd-picker-foot");
    expect(foot).toBeTruthy();
    const names = within(foot as HTMLElement)
      .getAllByRole("button")
      .map((button) => button.textContent?.trim());
    expect(names).toEqual(["Save", "Discard", "Keep editing"]);
  });

  it("opens with the keyboard on Keep editing, the safe answer", async () => {
    open("pattern");
    const keep = screen.getByRole("button", { name: "Keep editing" });
    await waitFor(() => expect(document.activeElement).toBe(keep));
  });

  // The editors that open this prompt focus its first button in their own effect, after the
  // prompt's mount effect has run (PatternEditor, useSaveAndLeave). With Save first, that would
  // leave the keyboard on Save; the prompt's own focus must still land last, on Keep editing.
  it("keeps the keyboard on Keep editing when the editor focuses the first button", async () => {
    function EditorFocus({ promptRef, children }: { promptRef: RefObject<HTMLDivElement | null>; children: ReactNode }) {
      useEffect(() => {
        promptRef.current?.querySelector<HTMLElement>("button")?.focus();
      }, [promptRef]);
      return <>{children}</>;
    }
    const promptRef = createRef<HTMLDivElement>();
    render(
      <EditorFocus promptRef={promptRef}>
        <LeavePrompt
          promptRef={promptRef}
          saveState="idle"
          subject="pattern"
          onKeepEditing={vi.fn()}
          onDiscard={vi.fn()}
          onSave={vi.fn()}
        />
      </EditorFocus>,
    );
    const keep = screen.getByRole("button", { name: "Keep editing" });
    await waitFor(() => expect(document.activeElement).toBe(keep));
  });

  it("still runs each choice", () => {
    const { dialog, onKeepEditing, onDiscard, onSave } = open();
    within(dialog).getByRole("button", { name: "Save" }).click();
    within(dialog).getByRole("button", { name: "Discard" }).click();
    within(dialog).getByRole("button", { name: "Keep editing" }).click();
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(onDiscard).toHaveBeenCalledTimes(1);
    expect(onKeepEditing).toHaveBeenCalledTimes(1);
  });
});
