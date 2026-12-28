// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { FormattedMessage } from "react-intl";

import { events } from "./bindings";
import { EmptyState } from "./components/EmptyState";
import { unlistenLater } from "./events";
import { BrowseProvider, useBrowseState } from "./features/browse/BrowseProvider";
import { BrowseScreen } from "./features/browse/BrowseScreen";
import { CleanupScreen } from "./features/cleanup/CleanupScreen";
import { MoveProvider } from "./features/move/MoveProvider";
import { Onboarding } from "./features/onboarding/Onboarding";
import { useOnboardingStep } from "./features/onboarding/useOnboarding";
import { RecoveryBanner, SkippedBanner } from "./features/feedback/Banners";
import { FeedbackProvider } from "./features/feedback/FeedbackProvider";
import { HistoryScreen } from "./features/history/HistoryScreen";
import { OverviewScreen } from "./features/overview/OverviewScreen";
import { RenameScreen } from "./features/rename/RenameScreen";
import { AppsScreen } from "./features/apps/AppsScreen";
import { StorageScreen } from "./features/storage/StorageScreen";
import { TidyScreen } from "./features/tidy/TidyScreen";
import { SettingsScreen } from "./screens/SettingsScreen";
import { CheatSheet } from "./shell/CheatSheet";
import { section, type SectionId } from "./shell/sections";
import { Sidebar } from "./shell/Sidebar";
import { TopBar } from "./shell/TopBar";
import { useShortcuts } from "./shell/useShortcuts";
import { useAppearance } from "./theme/useAppearance";

interface Navigation {
  section: SectionId;
  /** Keyboard navigation moves focus to the new page title, so screen readers announce it. */
  focusTitle: boolean;
  /** Cleanup opens on this detector's chip (from Overview or the quick wins). */
  detector?: string | null;
}

/** Where the app opens after onboarding. */
interface Start {
  section: SectionId;
  detector?: string | null;
}

export default function App() {
  // One cache per app instance (tests render several apps).
  const [client] = useState(
    () => new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } }),
  );
  return (
    <QueryClientProvider client={client}>
      <BrowseProvider>
        <FeedbackProvider>
          <MoveProvider>
            <Root />
          </MoveProvider>
        </FeedbackProvider>
      </BrowseProvider>
    </QueryClientProvider>
  );
}

/** Onboarding until it is done or skipped (K-8.1), then the app, opened where onboarding ended. */
function Root() {
  useAppearance();
  const step = useOnboardingStep();
  const [start, setStart] = useState<Start>({ section: "overview" });
  // Nothing until the settings are read (a moment): no flash of the app before onboarding.
  if (step === undefined) return null;
  if (step !== null && step !== "done") {
    return <Onboarding step={step} onFinish={(section, detector) => setStart({ section, detector })} />;
  }
  return <Shell key={`${start.section}:${start.detector ?? ""}`} start={start} />;
}

function Shell({ start }: { start: Start }) {
  const { state: browse, update: updateBrowse } = useBrowseState();
  const [nav, setNav] = useState<Navigation>({ ...start, focusTitle: start.section !== "overview" });
  const [helpOpen, setHelpOpen] = useState(false);
  const [renameIds, setRenameIds] = useState<number[]>([]);
  const searchRef = useRef<HTMLInputElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    if (nav.focusTitle) titleRef.current?.focus();
  }, [nav]);

  const goTo = useCallback((id: SectionId) => setNav({ section: id, focusTitle: true }), []);
  // The clean-up in the menu bar / tray menu is on Overview.
  useEffect(() => {
    const listening = events.overviewWanted.listen(() => goTo("overview"));
    return () => unlistenLater(listening);
  }, [goTo]);
  useShortcuts({
    onSection: goTo,
    onSearch: useCallback(() => searchRef.current?.focus(), []),
    onHelp: useCallback(() => setHelpOpen((open) => !open), []),
    paused: helpOpen,
  });

  // Typing in the search box shows the results, wherever the user was.
  const onSearchChange = useCallback(
    (search: string) => {
      updateBrowse({ search });
      if (search) setNav((n) => (n.section === "browse" ? n : { section: "browse", focusTitle: false }));
    },
    [updateBrowse],
  );

  const { label, empty } = section(nav.section);
  return (
    <div className="grid h-screen grid-cols-[228px_1fr] bg-bg text-text">
      {/* The first Tab stop: past the sidebar and the top bar to the screen's title (K-8.5). */}
      <button
        type="button"
        onClick={() => titleRef.current?.focus()}
        className="sr-only rounded-md bg-surface px-3 py-2 font-semibold text-text shadow-3 focus:not-sr-only focus:fixed focus:start-3 focus:top-3 focus:z-50"
      >
        <FormattedMessage id="nav.skipToContent" />
      </button>
      <Sidebar current={nav.section} onSelect={(id) => setNav({ section: id, focusTitle: false })} />
      <div className="flex min-h-0 min-w-0 flex-col">
        <TopBar
          searchRef={searchRef}
          search={browse.search}
          onSearchChange={onSearchChange}
          onHistory={() => goTo("history")}
        />
        <main className="flex min-h-0 flex-1 flex-col gap-4 overflow-auto px-6 py-[22px]">
          {/* Not interactive, so no focus ring: it's only focused to be announced. */}
          <h1
            ref={titleRef}
            tabIndex={-1}
            className="font-display text-[28px] leading-tight font-semibold tracking-[-0.02em] font-soft outline-none"
          >
            <FormattedMessage id={label} />
          </h1>
          <RecoveryBanner />
          <SkippedBanner />
          {nav.section === "browse" ? (
            <BrowseScreen
              onRename={(ids) => {
                setRenameIds(ids);
                goTo("rename");
              }}
            />
          ) : nav.section === "rename" ? (
            <RenameScreen itemIds={renameIds} />
          ) : nav.section === "cleanup" ? (
            <CleanupScreen initialDetector={nav.detector} />
          ) : nav.section === "storage" ? (
            <StorageScreen />
          ) : nav.section === "apps" ? (
            <AppsScreen />
          ) : nav.section === "tidy" ? (
            <TidyScreen />
          ) : nav.section === "history" ? (
            <HistoryScreen />
          ) : nav.section === "overview" ? (
            <OverviewScreen
              onReview={(detector) => setNav({ section: "cleanup", focusTitle: true, detector })}
              onHistory={() => goTo("history")}
            />
          ) : empty ? (
            <div className="grid flex-1 place-content-center">
              <EmptyState
                hen={empty.hen}
                title={<FormattedMessage id={empty.title} />}
                body={<FormattedMessage id={empty.body} />}
              />
            </div>
          ) : (
            <SettingsScreen />
          )}
        </main>
      </div>
      <CheatSheet open={helpOpen} onOpenChange={setHelpOpen} />
    </div>
  );
}
