import { describe, expect, it } from "vitest";
import { formatScriptErrorMessage, scriptBlocks, scriptIndexOf, sourceLineOf } from "@/lib/effectSource";

describe("script error line mapping (#927)", () => {
  const oneScript = [
    "<!doctype html>",
    "<title>One</title>",
    "<script>",
    "const a = 1;",
    "var = 5;",
    "</script>",
  ].join("\n");

  const twoScripts = [
    "<!doctype html>",
    "<!-- <script>ignored()</script> -->",
    '<script src="helper.js"></script>',
    "<script>",
    "const first = 1;",
    "</script>",
    "<script>",
    "const second = 2;",
    "var = 5;",
    "</script>",
  ].join("\n");

  const sameLine = [
    "<!doctype html>",
    "<title>Same</title>",
    "<script>var = 5;",
    "const b = 2;",
    "</script>",
  ].join("\n");

  it("maps one inline script block to the file line", () => {
    expect(scriptBlocks(oneScript)).toHaveLength(1);
    expect(sourceLineOf(oneScript, 3)).toBe(5);
    expect(
      formatScriptErrorMessage(
        oneScript,
        "script: script 0: Error: variable name expected at eval_script:3:5",
      ),
    ).toBe("script: script 0: Error: variable name expected at line 5:5");
  });

  it("maps a second inline script block, skipping comments and src scripts", () => {
    expect(scriptBlocks(twoScripts)).toHaveLength(2);
    const msg = "script: script 1: Error: variable name expected at eval_script:3:5";
    expect(scriptIndexOf(msg)).toBe(1);
    expect(sourceLineOf(twoScripts, 3, scriptIndexOf(msg))).toBe(9);
    expect(formatScriptErrorMessage(twoScripts, msg)).toBe(
      "script: script 1: Error: variable name expected at line 9:5",
    );
  });

  it("maps a script that starts on the same line as its opening tag", () => {
    expect(sourceLineOf(sameLine, 1, 0)).toBe(3);
    expect(
      formatScriptErrorMessage(
        sameLine,
        "script: script 0: Error: variable name expected at eval_script:1:5",
      ),
    ).toBe("script: script 0: Error: variable name expected at line 3:5");
  });
});
