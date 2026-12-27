// Test setup, wired through `setupFiles` in vitest.config.mts.
//
// Testing Library's `findBy*` / `waitFor` give up after 1 s by default, and vitest ends a test
// after 5 s. On a busy CI runner one render can take longer than a second, and the test fails
// for the machine's speed and not for the code (class `cause:timing-test`, #59).
//
// A `findBy*` returns the moment its element appears, so a long limit costs nothing on a pass.
// It only decides how long a test that is going to fail waits before it says so. The test
// timeout is above the async limit, so the finder reports "element not found" before vitest
// reports "test timed out".
import { configure } from "@testing-library/dom";
import { vi } from "vitest";
import { ASYNC_UTIL_TIMEOUT_MS } from "./vitest.limits";

configure({ asyncUtilTimeout: ASYNC_UTIL_TIMEOUT_MS });

// An error card links to Help (#1119), and a link needs a router. The app always has one; a test
// that renders a view alone gets this one, and a test that cares mocks its own over it.
vi.mock("next/navigation", async (original) => ({
  ...(await original<typeof import("next/navigation")>()),
  useRouter: () => ({ push: () => undefined, replace: () => undefined, prefetch: () => undefined, back: () => undefined }),
}));
