"use client";

import { TooltipLayer } from "@/components/AppTooltip";
import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { usePathname, useRouter } from "next/navigation";
import { serviceDown, startSync, useSnap, getSnap, patchSnap, refreshAfterOutput, refreshAll, refreshStatus, statusRetry } from "@/lib/store";
import { startHueTint, startPreview, stopPreview } from "@/lib/preview";
import { startLiveInk } from "@/lib/liveInk";
import { canUpdate, onNavigate } from "@/lib/host";
import { installBrowserGuard } from "@/lib/browserGuard";
import { hasNavigationGuard, requestNavigation } from "@/lib/navigationGuard";
import { api } from "@/lib/endpoints";
import { toastText } from "@/lib/errors";
import { Rail, NAV } from "@/shell/Rail";
import { RegionNav } from "@/shell/RegionNav";
import { StatusStrip } from "@/shell/StatusStrip";
import { GlobalBanners, ServiceDownNotice, StandingNotices } from "@/shell/GlobalBanners";
import { applyMotion, applyTheme, nextTheme, readMotion, readTheme } from "@/shell/prefs";
import { NotifyHost, notify } from "@/components/Notify";
import { CommandPalette, type Command } from "@/components/CommandPalette";
import { DaemonDown } from "@/components/DaemonDown";
import { EngineDown } from "@/components/EngineDown";
import { RailResizeHandle } from "@/components/RailResizeHandle";
import { links, playing, playingLine } from "@/lib/status";
import { missingDeviceCommand, sceneCommands } from "@/shell/commands";
import { useTakeover } from "@/views/editor/takeover";
import { PageTitle, StripSlotsProvider, useBarFlag } from "@/shell/PageHeader";
import { PAGE_PATHS, routePageName } from "@/shell/pagePaths";
import { PreviewMarker } from "@/shell/PreviewMarker";
import { keepPreviewInAddress } from "@/lib/previewMode";
import { LoadFrame } from "@/components/Loading";
import { listenForWindowClose } from "@/lib/windowClose";
import {
  DeviceListShape,
  DisplayShape,
  EffectGalleryShape,
  FansShape,
  PeripheralListShape,
  SettingsShape,
  UpdatesShape,
} from "@/components/LoadShapes";
import { SkeletonLines } from "@/components/Skeleton";

/**
 * What a quick-search run will do (#936 A-005): it puts the effect on every group of the
 * active scene, which replaces what each group was playing. With several groups the row
 * says so; with one group, or no scene playing, plain "Run" already says it all.
 */
export function runEffectLabel(
  name: string,
  scenes: { active: string; scenes: { id: string; groups: unknown[] }[] } | null,
): string {
  const active = scenes?.scenes.find((s) => s.id === scenes.active);
  return active && active.groups.length > 1 ? `Run ${name} on every group` : `Run ${name}`;
}

/** The window title for a route: "<Page> — canvas-rgb", so Alt-Tab and a screen reader say where you are (#749). */
export function pageTitleFor(pathname: string): string | null {
  const name = routePageName(pathname);
  return name ? `${name} — canvas-rgb` : null;
}

/** The placeholder a page shows while the first status answer is in flight (#734). */
export function ShellLoadingFrame({ pathname }: { pathname: string }) {
  const shape =
    pathname === "/effects/"
      ? <EffectGalleryShape />
      : pathname === "/devices/"
        ? <DeviceListShape />
        : pathname === "/displays/"
          ? <DisplayShape />
          : pathname === "/peripherals/"
            ? <PeripheralListShape />
            : pathname === "/fans/"
              ? <FansShape />
              : pathname === "/settings/"
                ? <SettingsShape />
                : pathname === "/updates/"
                  ? <UpdatesShape />
                  : <SkeletonLines rows={6} />;
  const title = pageTitleFor(pathname);
  return <LoadFrame state="loading" shape={shape} label={title ? `Loading ${title.split(" — ")[0]}` : "Loading canvas-rgb"} />;
}

/**
 * The persistent frame: left rail (a bottom bar on narrow screens), the status strip, the
 * global banners, then the page. It owns the sync loop, the preview socket (open only while the
 * window is visible), the live-hue tint, and the tray's navigate event.
 */
/** B8: the strip's status words and the now-playing detail get a visible home in the page body
 *  whenever the strip had to give them up. The popover keeps the same words one click away. */
function StatusBodyLine() {
  const inBody = useBarFlag("barStatus", "body");
  // The name is said once (B11): the line holds it only when neither the rail's deck nor the
  // strip draws it. Beside the strip's name, the line keeps the detail alone.
  const inRail = useBarFlag("nowWhere", "rail");
  const inStrip = useBarFlag("nowWhere", "strip");
  const status = useSnap((s) => s.status);
  const statusFault = useSnap((s) => s.statusFault);
  const effects = useSnap((s) => s.effects);
  if (!inBody || !status) return null;
  const { detail } = playing(status, effects);
  const linkWords = links(status, statusFault).map((l) => `${l.name} ${l.state}`).join(" · ");
  const lead = inRail ? "" : inStrip ? detail.charAt(0).toUpperCase() + detail.slice(1) : playingLine(status, effects);
  return <p className="status-body-line">{lead ? `${lead} · ${linkWords}` : linkWords}</p>;
}

export function Shell({ children }: { children: ReactNode }) {
  return (
    <StripSlotsProvider>
      <Frame>{children}</Frame>
    </StripSlotsProvider>
  );
}

function Frame({ children }: { children: ReactNode }) {
  const pathname = usePathname();
  const router = useRouter();
  const status = useSnap((s) => s.status);
  const statusError = useSnap((s) => s.statusError);
  const statusFault = useSnap((s) => s.statusFault);
  const effects = useSnap((s) => s.effects);
  const scenes = useSnap((s) => s.scenes);
  /** The onboarding has the whole window: the rail, the strip and the banners are hidden. */
  const takeover = useTakeover();
  const [paletteOpen, setPaletteOpen] = useState(false);
  // Stable, so the palette's key listener is not torn down and added again on every status poll.
  const closePalette = useCallback(() => setPaletteOpen(false), []);
  /** The status details hang under the strip's mark. The palette can open them too, so the
   *  state lives here. */
  const [detailsOpen, setDetailsOpen] = useState(false);

  // The daemon is not answering: the editor cannot show any live data.
  const daemonDown = useSnap(serviceDown);
  // The page is not drawn until the daemon has answered once. The standing notices depend on that
  // first answer, so drawing the page first would push it down after it had been painted.
  const answered = status !== null || statusError !== null;
  const current = pathname.endsWith("/") || pathname === "" ? pathname : `${pathname}/`;

  // Unsaved work survives an outage (#928): at the moment the service is declared down, ask once
  // whether the page holds work (its navigation guard). No guard: the down panel replaces the
  // page, exactly as before. A guard: the page simply stays, visible and usable, under one
  // standing notice until the service answers or the person leaves it. The answer is latched
  // for the outage, so undoing the last stroke does not flip the page to the panel mid-outage;
  // leaving the guarded page does hand the panel its place back.
  const [outage, setOutage] = useState<{ keepPage: boolean; pathname: string } | null>(null);
  if (daemonDown && outage === null) {
    setOutage({ keepPage: hasNavigationGuard(), pathname: current });
  } else if (!daemonDown && outage !== null) {
    setOutage(null);
  } else if (daemonDown && outage !== null && outage.keepPage && current !== outage.pathname) {
    setOutage({ keepPage: false, pathname: current });
  }
  const keepPage = daemonDown && outage?.keepPage === true;
  // The Updates page reads its state from the tray, so it stays open while the background service
  // is down (#1087). Outside the tray app nothing changes.
  const keepUpdates = daemonDown && canUpdate() && current === "/updates/";

  useEffect(() => startSync(), []);

  // WebView2's own browser behaviour is off in the tray's window (#641). A plain browser keeps
  // its own; the guard installs nothing there.
  useEffect(() => installBrowserGuard(), []);

  // An in-app link drops the query; a reload has to find the preview flag still there (#579).
  useEffect(() => keepPreviewInAddress());

  useEffect(() => {
    const stopTint = startHueTint();
    const stopInk = startLiveInk();
    const sync = () => {
      if (document.visibilityState === "visible") startPreview();
      else stopPreview();
    };
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => {
      document.removeEventListener("visibilitychange", sync);
      stopInk();
      stopTint();
      stopPreview();
    };
  }, []);

  useEffect(() => {
    let stopped = false;
    let unlisten: (() => void) | null = null;
    void onNavigate((page) => {
      const path = PAGE_PATHS[page];
      if (path) requestNavigation(() => router.push(path));
    }).then((u) => {
      if (stopped) u();
      else unlisten = u;
    });
    return () => {
      stopped = true;
      if (unlisten) unlisten();
    };
  }, [router]);

  // The tray holds a window close until the page has had its say (#889).
  useEffect(() => {
    let stopped = false;
    let unlisten: (() => void) | null = null;
    void listenForWindowClose().then((u) => {
      if (stopped) u();
      else unlisten = u;
    });
    return () => {
      stopped = true;
      unlisten?.();
    };
  }, []);

  // Ctrl+K opens the command palette.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPaletteOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const togglePower = useCallback(async () => {
    const snap = getSnap().status;
    if (!snap) return;
    const paused = snap.power === "paused";
    try {
      await api.patchOutput({ power: paused ? "running" : "paused", brightness: null, warmth: null });
      patchSnap({ status: { ...snap, power: paused ? "running" : "paused" } });
      // The pause is saved in the settings too: this window must hold their new `rev` (#473).
      await refreshAfterOutput();
    } catch (e) {
      notify(toastText(e), "down");
    }
  }, []);

  const runEffect = useCallback(
    async (id: string) => {
      try {
        await api.activateEffect(id, { props: {}, preset: null });
        await refreshAll();
      } catch (e) {
        notify(toastText(e), "down");
      }
    },
    [],
  );

  const runScene = useCallback(async (id: string) => {
    try {
      await api.scenes.setActive(id);
      await refreshAll();
    } catch (e) {
      notify(toastText(e), "down");
    }
  }, []);

  const commands = useMemo<Command[]>(() => {
    const list: Command[] = [];
    // The status comes first: the palette says what is going on before it offers anything to
    // do. The lines are read, not run; only the last one is an action.
    const linkList = links(status, statusFault);
    list.push({
      id: "status-now",
      group: "Status",
      label: "Now playing",
      hint: playingLine(status, effects),
      status: true,
      run: () => {},
    });
    for (const l of linkList) {
      list.push({
        id: `status-link-${l.name}`,
        group: "Status",
        label: l.name,
        hint: l.state,
        status: true,
        run: () => {},
      });
    }
    list.push({
      id: "status-details",
      group: "Status",
      label: "Open the status details",
      run: () => setDetailsOpen(true),
    });
    for (const item of NAV) {
      list.push({
        id: `page-${item.href}`,
        group: "Pages",
        label: `Go to ${item.label}`,
        hint: item.href,
        run: () => requestNavigation(() => router.push(item.href)),
      });
    }
    list.push(missingDeviceCommand(() => requestNavigation(() => router.push("/help/#checklist"))));
    list.push(...sceneCommands(scenes, (id) => void runScene(id)));
    list.push({
      id: "theme",
      group: "Appearance",
      label: "Switch the theme",
      hint: readTheme(),
      run: () => {
        const next = nextTheme(readTheme());
        applyTheme(next);
      },
    });
    list.push({
      id: "motion",
      group: "Appearance",
      label: "Toggle interface motion",
      hint: readMotion(),
      run: () => {
        const next = readMotion() === "reduced" ? "full" : "reduced";
        applyMotion(next);
        notify(next === "reduced" ? "Motion reduced" : "Motion on");
      },
    });
    list.push({
      id: "power",
      group: "Lights",
      label: status?.power === "paused" ? "Resume the lights" : "Pause the lights",
      run: () => void togglePower(),
    });
    for (const e of effects ?? []) {
      list.push({
        id: `run-${e.id}`,
        group: "Effects",
        label: runEffectLabel(e.name, scenes),
        run: () => void runEffect(e.id),
      });
    }
    return list;
  }, [router, status, statusError, statusFault, effects, scenes, togglePower, runEffect, runScene]);

  // #749: the window title names the page, agreeing with the heading and the marked rail item.
  useEffect(() => {
    document.title = pageTitleFor(current) ?? "canvas-rgb";
  }, [current]);

  // The retry the daemon-down page offers.
  const retryDaemon = useCallback(async () => {
    await refreshStatus();
  }, []);

  return (
    <div className="app" data-live={status ? "on" : "off"} data-takeover={takeover ? "on" : "off"}>
      {/* The first focusable thing on every page: past the rail, to the page's own work (#723). */}
      <RegionNav />
      <TooltipLayer />
      {!takeover && (
        <div className="rail-col">
          <Rail pathname={current} />
          {/* The rail's width is the shell's first column, so the handle that changes it sits on
              the rail's right edge. It is drawn from 1280 px up (the stylesheet hides it below
              that, where the rail is the icon rail). */}
          <RailResizeHandle />
        </div>
      )}
      <div className="main">
        <PreviewMarker />
        {!takeover && (
          <>
            <StatusStrip
              onOpenPalette={() => setPaletteOpen(true)}
              detailsOpen={detailsOpen}
              onDetailsOpen={setDetailsOpen}
            />
            <GlobalBanners />
          </>
        )}
        {/* The lane floats: it takes no room in the page, so the page's first content does not
            move when a message appears. It sits beside the page and not inside it: the page is
            a size container, and a size container is the containing block of a fixed box, which
            would pull the lane up under the status strip. */}
        <NotifyHost />
        <StatusBodyLine />
        <main className="content" id="workspace" tabIndex={-1}>
          {/* canvas-rgb is up and its render engine is not answering (#241): the daemon's
              own words are shown, and starting it again would not help. */}
          {daemonDown && !keepPage && !keepUpdates ? (
            <>
              {routePageName(current) ? <PageTitle title={routePageName(current)!} /> : null}
              {statusFault === "engine" ? (
                <EngineDown
                  onRetry={retryDaemon}
                  lastTryAt={statusRetry().lastTryAt}
                  nextTryInMs={statusRetry().nextTryInMs}
                  message={statusError}
                />
              ) : (
                <DaemonDown
                  onRetry={retryDaemon}
                  lastTryAt={statusRetry().lastTryAt}
                  nextTryInMs={statusRetry().nextTryInMs}
                />
              )}
            </>
          ) : !answered ? (
            <ShellLoadingFrame pathname={current} />
          ) : keepPage ? (
            !takeover && (
              <div className="banners-flow">
                <ServiceDownNotice engine={statusFault === "engine"} />
              </div>
            )
          ) : (
            !takeover && <StandingNotices />
          )}
          {/* The page itself, in the same place whatever the outage does, so it is never
              remounted by the service stopping or answering (#928). While the panel stands
              alone (no guard when the outage began) the page is not drawn, as before. */}
          {((daemonDown && (keepPage || keepUpdates)) || (!daemonDown && answered)) && (
            <div className="page-enter" key={current}>
              {children}
            </div>
          )}
        </main>
      </div>
      {paletteOpen && (
        <CommandPalette commands={commands} onClose={closePalette} />
      )}
    </div>
  );
}
