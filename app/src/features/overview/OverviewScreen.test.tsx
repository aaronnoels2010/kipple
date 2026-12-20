// SPDX-License-Identifier: GPL-3.0-or-later
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { CandidatesSummary, HistoryBatch, ScannedView, StatsView, TrashUsageView } from "../../bindings";
import { I18nProvider } from "../../i18n/I18nProvider";
import { FeedbackProvider } from "../feedback/FeedbackProvider";
import { OverviewScreen } from "./OverviewScreen";
import { savedSeries } from "./useOverview";

afterEach(() => clearMocks());

const SUMMARY: CandidatesSummary = {
  detectors: [
    { detector: "duplicate", count: 40, reclaim_bytes: 2_100_000_000 },
    { detector: "installer_old", count: 12, reclaim_bytes: 1_900_000_000 },
    { detector: "empty_dir", count: 0, reclaim_bytes: 0 },
  ],
  count: 52,
  reclaim_bytes: 4_000_000_000,
};

const STATS: StatsView = {
  bytes_reclaimed: 14_200_000_000,
  files_tidied: 3_210,
  since: "2026-03-02",
  days: [{ day: "2026-12-18", bytes_reclaimed: 200_000_000, files_tidied: 10 }],
};

const now = new Date();
const BATCHES: HistoryBatch[] = [
  { id: 7, source: "cleanup", status: "completed", created_at: now.getTime(), op_count: 142, bytes: 1, done: 142, failed: 0, skipped: 0, unknown: 0, pending: 0, undoes: null },
  { id: 6, source: "rename", status: "completed", created_at: now.getTime(), op_count: 48, bytes: 0, done: 48, failed: 0, skipped: 0, unknown: 0, pending: 0, undoes: null },
];

interface Backend {
  summary?: CandidatesSummary;
  scanned?: ScannedView;
  stats?: StatsView;
  trash?: TrashUsageView;
}

type Call = [string, any];

function setup(world: Backend = {}) {
  const calls: Call[] = [];
  const { summary = SUMMARY, scanned = { files: 9_000, bytes: 18_000_000_000 }, stats = STATS, trash = { bytes: 3_200_000_000, items: 142 } } = world;
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      switch (cmd) {
        case "get_locale":
          return "en-US";
        case "candidates_summary":
          return summary;
        case "scanned_totals":
          return scanned;
        case "stats_summary":
          return stats;
        case "trash_usage":
          return trash;
        case "history_list":
          return { batches: BATCHES, next: null };
        case "history_undo":
          return {
            report: { batch_id: 8, status: "completed", ops_total: 142, done: 142, skipped: 0, failed: 0, unknown: 0, bytes_done: 0, errors: [] },
            skipped: [],
            changed: 0,
          };
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
  const onReview = vi.fn();
  const onHistory = vi.fn();
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <I18nProvider>
        <FeedbackProvider>
          <OverviewScreen onReview={onReview} onHistory={onHistory} />
        </FeedbackProvider>
      </I18nProvider>
    </QueryClientProvider>,
  );
  return { calls, onReview, onHistory };
}

describe("Overview", () => {
  it("shows the kipple meter against what was scanned, and opens Cleanup", async () => {
    const { onReview } = setup();
    expect(await screen.findByRole("img", { name: "4 GB of kipple, of 18 GB scanned" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Kipple found in 52 files" })).toBeInTheDocument();
    // 4 of 18 GB of the ring's 2π·42 ≈ 263.9.
    expect(screen.getByTestId("meter-arc")).toHaveAttribute("stroke-dasharray", "58.6 263.9");
    fireEvent.click(screen.getByRole("button", { name: /Review cleanup/ }));
    expect(onReview).toHaveBeenCalledWith(null);
  });

  it("has a card per detector that found something, each opening its chip", async () => {
    const { onReview } = setup();
    const cards = await screen.findByRole("region", { name: "What Kipple found" });
    const buttons = within(cards).getAllByRole("button");
    expect(buttons.map((b) => b.textContent)).toEqual(["Duplicates2.1 GB40 files", "Old installers1.9 GB12 files"]);
    fireEvent.click(within(cards).getByRole("button", { name: /Old installers/ }));
    expect(onReview).toHaveBeenCalledWith("installer_old");
  });

  it("shows space saved since the first day, files tidied and the sparkline", async () => {
    setup();
    expect(await screen.findByRole("heading", { name: "Space saved since March 2026" })).toBeInTheDocument();
    expect(screen.getByText("14.2 GB")).toBeInTheDocument();
    expect(screen.getByText("3,210 files tidied")).toBeInTheDocument();
    expect(screen.getByTestId("sparkline")).toBeInTheDocument();
  });

  it("reminds that the Trash still takes space", async () => {
    setup();
    expect(await screen.findByText("3.2 GB is now in your Trash")).toBeInTheDocument();
    expect(screen.getByText("Space is freed once you empty the Trash.")).toBeInTheDocument();
  });

  it("without the Trash's size, reminds only once Kipple trashed something", async () => {
    setup({ trash: { bytes: null, items: null } });
    expect(await screen.findByText("What Kipple cleaned up is in your Trash")).toBeInTheDocument();
  });

  it("says nothing about the Trash before anything was done", async () => {
    setup({ trash: { bytes: null, items: null }, stats: { bytes_reclaimed: 0, files_tidied: 0, since: null, days: [] } });
    expect(await screen.findByRole("heading", { name: "Space saved" })).toBeInTheDocument();
    expect(screen.getByText("0 files tidied")).toBeInTheDocument();
    expect(screen.queryByTestId("sparkline")).toBeNull();
    expect(screen.queryByText(/in your Trash/)).toBeNull();
  });

  it("lists the latest History, with Undo and a way to all of it", async () => {
    const { calls, onHistory } = setup();
    const row = (await screen.findByText("Moved 142 files to the Trash")).closest("li")!;
    expect(screen.getByText("Renamed 48 files")).toBeInTheDocument();
    expect(calls.find(([c]) => c === "history_list")?.[1]).toEqual({ before: null, sources: [], limit: 3 });
    fireEvent.click(within(row).getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(calls.filter(([c]) => c === "history_undo").map(([, a]) => a)).toEqual([{ batchId: 7, operations: null }]));
    fireEvent.click(screen.getByRole("button", { name: "See all" }));
    expect(onHistory).toHaveBeenCalled();
  });

  it("is all clean when the detectors found nothing", async () => {
    setup({ summary: { detectors: [], count: 0, reclaim_bytes: 0 } });
    expect(await screen.findByRole("heading", { name: "Not a speck of kipple." })).toBeInTheDocument();
    expect(screen.getByText("Kipple looked through 9,000 files and found nothing that can go.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Review cleanup/ })).toBeNull();
  });

  it("asks for a scan first when nothing was scanned", async () => {
    setup({ scanned: { files: 0, bytes: 0 } });
    expect(await screen.findByText("Nothing scanned yet")).toBeInTheDocument();
  });
});

describe("savedSeries", () => {
  it("adds the days up to a running total that ends on the total", () => {
    const stats: StatsView = {
      bytes_reclaimed: 1_000,
      files_tidied: 5,
      since: "2026-01-01",
      days: [
        { day: "2026-12-18", bytes_reclaimed: 300, files_tidied: 1 },
        { day: "2026-12-20", bytes_reclaimed: 200, files_tidied: 1 },
      ],
    };
    // 17th…20th: 500 saved before, then 300 on the 18th, 200 on the 20th.
    expect(savedSeries(stats, "2026-12-20", 4)).toEqual([500, 800, 800, 1_000]);
  });

  it("never goes below zero (an Undo of work from before)", () => {
    const stats: StatsView = { bytes_reclaimed: 0, files_tidied: 0, since: "2026-12-19", days: [{ day: "2026-12-19", bytes_reclaimed: -50, files_tidied: 0 }] };
    expect(savedSeries(stats, "2026-12-20", 3)).toEqual([50, 0, 0]);
  });
});
