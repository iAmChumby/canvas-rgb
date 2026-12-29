import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { ErrorState } from "@/components/ErrorState";
import { ApiFailure, startSentence, toastText } from "@/lib/errors";

afterEach(cleanup);

const failure = new ApiFailure(500, "internal", "could not save the scene to its file");

it("starts a daemon's lower case error with a capital where it stands alone", () => {
  expect(toastText(failure)).toBe("Could not save the scene to its file");
  render(<ErrorState error={failure} />);
  expect(screen.getByText("Could not save the scene to its file")).toBeTruthy();
});

it("keeps the daemon's words after a lead, and names as they are written", () => {
  expect(toastText(failure, "Not saved:")).toBe("Not saved: could not save the scene to its file");
  expect(startSentence("canvas-rgb only reads this board")).toBe("canvas-rgb only reads this board");
  expect(startSentence("html:aurora is gone")).toBe("html:aurora is gone");
});
