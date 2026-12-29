import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AudioSourcePanel, BandCells, DbFigure, LedMeter, audioStatusWords } from "@/views/AudioSourcePanel";
import { ApiFailure } from "@/lib/errors";
import type { AudioSources } from "@/proto/AudioSources";
import type { AudioTestState } from "@/proto/AudioTestState";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// The compact (popover) form is controlled per test through `compact`.
const compact = vi.hoisted(() => ({ value: false }));
Object.defineProperty(window, "matchMedia", {
  configurable: true,
  value: (query: string) =>
    ({
      matches: compact.value,
      media: query,
      onchange: null,
      addListener() {},
      removeListener() {},
      addEventListener() {},
      removeEventListener() {},
      dispatchEvent() {
        return false;
      },
    }) as unknown as MediaQueryList,
});
// jsdom has no scrollIntoView; the Select asks the active row to scroll in.
if (!Element.prototype.scrollIntoView) {
  Element.prototype.scrollIntoView = function () {};
}

const mocks = vi.hoisted(() => ({
  audioSources: vi.fn(),
  putAudioSource: vi.fn(),
  putAudioTest: vi.fn(),
  getAudioTest: vi.fn(),
  releaseAudioTest: vi.fn(),
}));

vi.mock("@/lib/endpoints", () => ({
  api: {
    audioSources: mocks.audioSources,
    putAudioSource: mocks.putAudioSource,
    putAudioTest: mocks.putAudioTest,
    getAudioTest: mocks.getAudioTest,
    releaseAudioTest: mocks.releaseAudioTest,
  },
}));

const SPEAKERS = { id: "speakers-id", flow: "render" as const, name: "Speakers (Realtek Audio)", is_default: true, state: "active" as const };
const MIC = { id: "mic-id", flow: "capture" as const, name: "Microphone", is_default: true, state: "active" as const };
const GONE = { id: "gone-id", flow: "render" as const, name: "Old Speakers", is_default: false, state: "not_connected" as const };

function sources(overrides: Partial<AudioSources> = {}): AudioSources {
  return {
    endpoints: [SPEAKERS, MIC, GONE],
    current: {
      requested: { kind: "follow_default" },
      endpoint_id: "speakers-id",
      name: "Speakers (Realtek Audio)",
      flow: "render",
      fallback: null,
    },
    ...overrides,
  };
}

function state(overrides: Partial<AudioTestState> = {}): AudioTestState {
  return {
    status: "live",
    source: sources().current,
    sample_rate: 48000,
    channels: 2,
    bits_per_sample: 32,
    format_tag: 3,
    peak: 0.5,
    peak_db: -6.0,
    bands: Array.from({ length: 32 }, () => 0.5),
    packets: 10n,
    silent_packets: 0n,
    ...overrides,
  };
}

beforeEach(() => {
  compact.value = false;
  mocks.audioSources.mockReset();
  mocks.putAudioSource.mockReset();
  mocks.putAudioTest.mockReset();
  mocks.getAudioTest.mockReset();
  mocks.releaseAudioTest.mockReset();
  mocks.audioSources.mockResolvedValue(sources());
  mocks.putAudioSource.mockResolvedValue(sources().current);
  mocks.putAudioTest.mockResolvedValue({ lease_id: "lease-1" });
  mocks.getAudioTest.mockResolvedValue(state());
  mocks.releaseAudioTest.mockResolvedValue({ ok: true });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("a saved device that is away (#880)", () => {
  const away = () =>
    sources({
      current: {
        requested: { kind: "endpoint", id: "gone-id", flow: "render", name_hint: "Old Speakers" },
        endpoint_id: "speakers-id",
        name: "Speakers (Realtek Audio)",
        flow: "render",
        fallback: { reason: "picked_missing" },
      },
    });
  const back = () =>
    sources({
      endpoints: [SPEAKERS, MIC, { ...GONE, state: "active" }],
      current: { ...away().current, endpoint_id: "gone-id", name: "Old Speakers", fallback: null },
    });

  it("stays selected, says what is used even while the capture reads live, and returns on its own", async () => {
    vi.useFakeTimers();
    mocks.audioSources.mockResolvedValue(away());
    mocks.getAudioTest.mockResolvedValue(state({ source: away().current }));
    render(<AudioSourcePanel />);
    await act(() => vi.advanceTimersByTimeAsync(200));
    const trigger = screen.getByRole("combobox", { name: "Audio source: Old Speakers (not connected)" });
    expect(screen.getByRole("status").textContent).toBe("Saved device not connected: using Speakers (Realtek Audio)");

    mocks.audioSources.mockResolvedValue(back());
    mocks.getAudioTest.mockResolvedValue(state({ source: back().current }));
    await act(() => vi.advanceTimersByTimeAsync(2100));
    expect(trigger.getAttribute("aria-label")).toBe("Audio source: Old Speakers");
    expect(screen.getByRole("status").textContent).toBe("Live");
  });

  const USB = { id: "usb-id", flow: "render" as const, name: "USB Headset", is_default: false, state: "active" as const };
  const picked = (there: boolean) =>
    sources({
      endpoints: [SPEAKERS, there ? USB : { ...USB, state: "not_connected" as const }],
      current: {
        requested: { kind: "endpoint", id: "usb-id", flow: "render", name_hint: "USB Headset" },
        endpoint_id: there ? "usb-id" : "speakers-id",
        name: there ? "USB Headset" : SPEAKERS.name,
        flow: "render",
        fallback: there ? null : { reason: "picked_missing" },
      },
    });

  it.each([
    ["closed", true],
    ["open", false],
  ])("notices a picked device going, returning and going again, readings %s", async (_, isCompact) => {
    compact.value = isCompact;
    vi.useFakeTimers();
    mocks.audioSources.mockResolvedValue(picked(true));
    // The test state never changes here: the list alone has to tell.
    mocks.getAudioTest.mockResolvedValue(state({ source: picked(true).current }));
    render(<AudioSourcePanel />);
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(mocks.putAudioTest.mock.calls.length > 0).toBe(!isCompact);
    const name = () => screen.getByRole("combobox").getAttribute("aria-label");
    for (const there of [false, true, false]) {
      mocks.audioSources.mockResolvedValue(picked(there));
      await act(() => vi.advanceTimersByTimeAsync(2100));
      expect(name()).toBe(there ? "Audio source: USB Headset" : "Audio source: USB Headset (not connected)");
      const words = screen.getByRole("status").textContent;
      expect(words === "Live" || words === "Live while this panel is open").toBe(there);
    }
  });

  it("shows a listing that takes longer than the poll interval", async () => {
    vi.useFakeTimers();
    mocks.audioSources.mockResolvedValue(picked(true));
    render(<AudioSourcePanel />);
    await act(() => vi.advanceTimersByTimeAsync(200));
    mocks.audioSources.mockClear();
    mocks.audioSources.mockImplementation(() => new Promise((done) => setTimeout(() => done(picked(false)), 5000)));
    await act(() => vi.advanceTimersByTimeAsync(8000));
    expect(screen.getByRole("combobox").getAttribute("aria-label")).toBe("Audio source: USB Headset (not connected)");
    expect(mocks.audioSources).toHaveBeenCalledTimes(2);
  });

  it("names the default output in the follow row, never the picked device", async () => {
    mocks.audioSources.mockResolvedValue(picked(true));
    render(<AudioSourcePanel />);
    fireEvent.click(await screen.findByRole("combobox", { name: "Audio source: USB Headset" }));
    expect(screen.getByRole("option", { name: `Follow Windows default output: ${SPEAKERS.name}` })).toBeTruthy();
    cleanup();
    mocks.audioSources.mockResolvedValue({ ...picked(true), endpoints: [USB] });
    render(<AudioSourcePanel />);
    fireEvent.click(await screen.findByRole("combobox", { name: "Audio source: USB Headset" }));
    expect(screen.getByRole("option", { name: "Follow Windows default output" })).toBeTruthy();
  });

  it("says so on the compact panel before any reading is taken", async () => {
    compact.value = true;
    mocks.audioSources.mockResolvedValue(away());
    render(<AudioSourcePanel />);
    const status = await screen.findByText((_, el) => el?.getAttribute("data-tip") === "Saved device not connected: using Speakers (Realtek Audio)");
    expect(status.textContent).toBe("Using the default output");
    expect(mocks.putAudioTest).not.toHaveBeenCalled();
  });
});

describe("AudioSourcePanel (#166)", () => {
  it("renders the grouped picker and sends PUT /audio/source on a pick", async () => {
    render(<AudioSourcePanel />);
    const trigger = await screen.findByRole("combobox", { name: /^Audio source/ });
    expect(trigger.textContent).toContain("Follow Windows default output: Speakers (Realtek Audio)");
    fireEvent.click(trigger);
    expect(await screen.findByText("Outputs (loopback)")).toBeTruthy();
    expect(screen.getByText("Inputs")).toBeTruthy();
    expect(screen.getAllByText("Old Speakers (not connected)").length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole("option", { name: /Microphone/ }));
    await waitFor(() => expect(mocks.putAudioSource).toHaveBeenCalled());
    expect(mocks.putAudioSource).toHaveBeenCalledWith({ kind: "endpoint", id: "mic-id", flow: "capture", name_hint: "Microphone" });
  });

  it("shows Listen only for inputs", async () => {
    // A follow-default output: no Listen.
    render(<AudioSourcePanel />);
    await screen.findByRole("combobox", { name: /^Audio source/ });
    expect(screen.queryByRole("switch", { name: "Listen to this input" })).toBeNull();
    cleanup();
    // A pinned input: Listen appears.
    mocks.audioSources.mockResolvedValue(
      sources({
        current: {
          requested: { kind: "endpoint", id: "mic-id", flow: "capture", name_hint: "Microphone" },
          endpoint_id: "mic-id",
          name: "Microphone",
          flow: "capture",
          fallback: null,
        },
      }),
    );
    render(<AudioSourcePanel />);
    expect(await screen.findByRole("switch", { name: "Listen to this input" })).toBeTruthy();
  });

  it("takes a lease only while the readings are on screen, renews by polling, and re-takes on 410", async () => {
    vi.useFakeTimers();
    mocks.getAudioTest.mockResolvedValueOnce(state()).mockRejectedValueOnce(new ApiFailure(410, "gone", "expired"));
    render(<AudioSourcePanel />);
    await act(async () => {});
    expect(mocks.putAudioTest).toHaveBeenCalledTimes(1);
    expect(mocks.putAudioTest).toHaveBeenCalledWith({ listen: false });
    await act(async () => {
      vi.advanceTimersByTime(100);
    });
    // The second poll got a 410: a new lease is taken.
    await act(async () => {});
    expect(mocks.putAudioTest).toHaveBeenCalledTimes(2);
    // Unmounting stops the poll: no further GETs.
    const gets = mocks.getAudioTest.mock.calls.length;
    cleanup();
    await act(async () => {
      vi.advanceTimersByTime(1000);
    });
    expect(mocks.getAudioTest.mock.calls.length).toBe(gets);
  });

  it("sends listen: true when Listen is on for an input", async () => {
    mocks.audioSources.mockResolvedValue(
      sources({
        current: {
          requested: { kind: "endpoint", id: "mic-id", flow: "capture", name_hint: "Microphone" },
          endpoint_id: "mic-id",
          name: "Microphone",
          flow: "capture",
          fallback: null,
        },
      }),
    );
    render(<AudioSourcePanel />);
    const toggle = await screen.findByRole("switch", { name: "Listen to this input" });
    fireEvent.click(toggle);
    await waitFor(() => expect(mocks.putAudioTest).toHaveBeenCalledWith({ listen: true }));
  });

  it("draws a 24-cell meter, a dB figure and 32 bands", () => {
    const { container } = render(<LedMeter peak={0.5} />);
    expect(container.querySelectorAll(".audio-cell")).toHaveLength(24);
    expect(container.querySelectorAll('.audio-cell[data-on="true"]')).toHaveLength(12);
    const bands = render(<BandCells bands={Array.from({ length: 32 }, () => 0.5)} />);
    expect(bands.container.querySelectorAll(".audio-band")).toHaveLength(32);
  });

  it("the dB digits jump, never count up", () => {
    const { container, rerender } = render(<DbFigure peakDb={-6.0} />);
    const el = container.querySelector(".audio-db")!;
    expect(el.textContent).toBe("-6.0");
    rerender(<DbFigure peakDb={-20.5} />);
    // The new reading is there at once: no intermediate values, no animation.
    expect(el.textContent).toBe("-20.5");
    expect(el.querySelectorAll("*")).toHaveLength(0);
  });

  it("shows the dBFS unit visibly beside the peak reading", async () => {
    const { container } = render(<AudioSourcePanel />);
    await screen.findByRole("combobox", { name: /^Audio source/ });
    const row = container.querySelector(".audio-reading-row");
    expect(row?.textContent).toContain("dBFS");
  });

  it("shows Listen for a saved input that is missing from the endpoint list (S8)", async () => {
    // GONE (an unplugged mic) is not listed; the request still names a capture
    // endpoint, so it is an input selection and Listen belongs on screen.
    mocks.audioSources.mockResolvedValue(
      sources({
        endpoints: [SPEAKERS],
        current: {
          requested: { kind: "endpoint", id: "gone-mic-id", flow: "capture", name_hint: "Old Microphone" },
          endpoint_id: "speakers-id",
          name: "Speakers (Realtek Audio)",
          flow: "render",
          fallback: { reason: "picked_missing" },
        },
      }),
    );
    render(<AudioSourcePanel />);
    expect(await screen.findByRole("switch", { name: "Listen to this input" })).toBeTruthy();
  });

  it("states that audio effects read the picked input whenever one is active (S3)", async () => {
    mocks.audioSources.mockResolvedValue(
      sources({
        current: {
          requested: { kind: "endpoint", id: "mic-id", flow: "capture", name_hint: "Microphone" },
          endpoint_id: "mic-id",
          name: "Microphone",
          flow: "capture",
          fallback: null,
        },
      }),
    );
    render(<AudioSourcePanel />);
    await screen.findByRole("combobox", { name: /^Audio source/ });
    expect(screen.getByText(/Audio effects read this input whenever an audio effect is active/)).toBeTruthy();
  });

  it("says 'Follow Windows default output' alone while no default output is known (UI 3)", async () => {
    mocks.audioSources.mockResolvedValue(
      sources({
        endpoints: [MIC],
        current: { requested: { kind: "follow_default" }, endpoint_id: null, name: null, flow: null, fallback: null },
      }),
    );
    render(<AudioSourcePanel />);
    const trigger = await screen.findByRole("combobox", { name: /^Audio source/ });
    const visible = trigger.querySelector('[data-on="true"]');
    expect(visible?.textContent).toBe("Follow Windows default output");
  });

  it("releases the old lease when Listen turns off, so the mic closes at once (S2)", async () => {
    mocks.audioSources.mockResolvedValue(
      sources({
        current: {
          requested: { kind: "endpoint", id: "mic-id", flow: "capture", name_hint: "Microphone" },
          endpoint_id: "mic-id",
          name: "Microphone",
          flow: "capture",
          fallback: null,
        },
      }),
    );
    render(<AudioSourcePanel />);
    const toggle = await screen.findByRole("switch", { name: "Listen to this input" });
    fireEvent.click(toggle);
    await waitFor(() => expect(mocks.putAudioTest).toHaveBeenCalledWith({ listen: true }));
    fireEvent.click(toggle);
    // The old lease is released before the new (listen: false) one is taken.
    await waitFor(() => expect(mocks.releaseAudioTest).toHaveBeenCalledWith("lease-1"));
    await waitFor(() => expect(mocks.putAudioTest).toHaveBeenCalledWith({ listen: false }));
  });

  it("compact form: select in the head, state and a Button 'Show readings' on one row (UI 2, 4)", async () => {
    compact.value = true;
    render(<AudioSourcePanel />);
    const trigger = await screen.findByRole("combobox", { name: /^Audio source/ });
    // The select sits in the panel head's action slot.
    expect(trigger.closest(".panel-head")).toBeTruthy();
    const button = screen.getByRole("button", { name: "Show readings" });
    // The component layer's Button, not a raw HTML button.
    expect(button.classList.contains("btn")).toBe(true);
    expect(button.classList.contains("btn-ghost")).toBe(true);
    // State words and the button share one row.
    expect(button.closest(".audio-compact-row")).toBeTruthy();
  });

  it("compact form: the effect disclosure is its own line, not the ellipsised state line (S3/N6)", async () => {
    compact.value = true;
    mocks.audioSources.mockResolvedValue(
      sources({
        current: {
          requested: { kind: "endpoint", id: "mic-id", flow: "capture", name_hint: "Microphone" },
          endpoint_id: "mic-id",
          name: "Microphone",
          flow: "capture",
          fallback: null,
        },
      }),
    );
    const { container } = render(<AudioSourcePanel />);
    await screen.findByRole("combobox", { name: /^Audio source/ });
    // An input picked and Listen off: the state slot is the disclosure, the
    // whole of it (never a suffix after the state words), the full sentence in
    // its title.
    const stateLine = container.querySelector(".audio-state-compact");
    expect(stateLine?.textContent).toBe("Audio effects use this input");
    expect(stateLine?.getAttribute("data-note")).toBe("true");
    expect(stateLine?.getAttribute("data-tip")).toContain("Audio effects read this input whenever an audio effect is active");
    // For an output pick the slot carries the state words, with no disclosure.
    cleanup();
    mocks.audioSources.mockResolvedValue(sources());
    const out = render(<AudioSourcePanel />);
    await screen.findByRole("combobox", { name: /^Audio source/ });
    const outLine = out.container.querySelector(".audio-state-compact");
    expect(outLine?.getAttribute("data-note")).toBeNull();
    expect(outLine?.textContent).not.toContain("Audio effects");
  });

  it("group headings reach assistive tech as groups (S10)", async () => {
    render(<AudioSourcePanel />);
    const trigger = await screen.findByRole("combobox", { name: /^Audio source/ });
    fireEvent.click(trigger);
    const outputs = await screen.findByRole("group", { name: "Outputs (loopback)" });
    expect(outputs).toBeTruthy();
    expect(await screen.findByRole("group", { name: "Inputs" })).toBeTruthy();
    const mic = screen.getByRole("option", { name: /Microphone/ });
    expect(mic.getAttribute("aria-describedby")).toBeTruthy();
  });
});

describe("the waiting state (#734)", () => {
  it("shows the waiting words visibly, not only to a screen reader", async () => {
    mocks.getAudioTest.mockResolvedValue(state({ status: "waiting" }));
    const { container } = render(<AudioSourcePanel />);
    await screen.findByRole("combobox", { name: /^Audio source/ });
    await waitFor(() => expect(container.querySelector(".audio-state")?.textContent).toContain("Waiting for the device"));
    const line = container.querySelector(".audio-state")!;
    const visibleWords = Array.from(line.childNodes).some(
      (n) => n.nodeType === 3 && n.textContent === "Waiting for the device",
    );
    expect(visibleWords, "the words are on screen, outside the sr-only span").toBe(true);
  });
});

describe("audioStatusWords (#166)", () => {
  const cases: Array<[AudioTestState["status"], Partial<AudioTestState>, string]> = [
    ["off", {}, "Live while this panel is open"],
    ["waiting", {}, "Waiting for the device"],
    ["not_listening", {}, "Press Listen to test this input"],
    ["no_device", {}, "No output device"],
    ["missing", {}, "Saved device not connected: using Speakers (Realtek Audio)"],
    ["held_exclusive", {}, "Held by another app in exclusive mode"],
    ["no_packets", {}, "No audio packets from the device"],
    ["silent", {}, "Silent: play something"],
    ["live", {}, "Live"],
    ["default_changed", {}, "Windows default changed: now Speakers (Realtek Audio)"],
    ["reopening", {}, "Reopening Speakers (Realtek Audio)"],
    ["unsupported_format", { format_tag: 4660 }, "Format not supported (tag 4660)"],
  ];
  for (const [status, overrides, words] of cases) {
    it(`${status} says "${words}"`, () => {
      expect(audioStatusWords(state({ status, ...overrides }))).toBe(words);
    });
  }
  it("never a blank bar before the first poll", () => {
    expect(audioStatusWords(null)).toBe("Live while this panel is open");
  });
});
