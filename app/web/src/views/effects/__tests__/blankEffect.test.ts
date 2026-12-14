import { describe, expect, it } from "vitest";
import { fileNameForName, titleOf, withTitle } from "@/views/effects/blankEffect";

// Issue #731: a new effect has one name. The name field shows the code's <title>,
// typed names are written into that one line escaped, and the file name is the
// name's slug, with a free suffix when the plain one is already in the library.

describe("the one name of a new effect", () => {
  it("escapes a typed name into the title and reads it back whole", () => {
    const source = withTitle("<head>\n</head>", "Fish & Chips <hot>");
    expect(source).toContain("<title>Fish &amp; Chips &lt;hot&gt;</title>");
    expect(titleOf(source)).toBe("Fish & Chips <hot>");
  });

  it("decodes entities once, so an escaped escape stays escaped", () => {
    expect(titleOf("<title>A &amp;lt; B &amp;amp; C</title>")).toBe("A &lt; B &amp; C");
  });

  it("leaves the source alone when there is no head to hold a title", () => {
    const bare = "<body>no head here</body>";
    expect(withTitle(bare, "Sunset")).toBe(bare);
  });

  it("repairs an unclosed title into a well-formed one and keeps the rest", () => {
    const source = withTitle(
      "<head>\n<title>Old name\n<meta property=\"speed\" />\n</head>",
      "New name",
    );
    expect(titleOf(source)).toBe("New name");
    expect(source).toContain("<meta property=\"speed\" />");
    // The stale title text is dropped with the repair, not left after the new close tag.
    expect(source).not.toContain("Old name");
  });

  it("derives the file name from the name, with a free suffix when taken", () => {
    expect(fileNameForName("Ink Drop", [])).toBe("ink-drop.html");
    expect(fileNameForName("Ink Drop", ["html:ink-drop"])).toBe("ink-drop 2.html");
    expect(fileNameForName("Ink Drop", ["html:ink-drop", "html:ink-drop 2"])).toBe(
      "ink-drop 3.html",
    );
    expect(fileNameForName("My effect", ["html:my-effect"])).toBe("my-effect 2.html");
  });
});
