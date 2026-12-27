// The Playlist UI against a fake backend: one test (or more) per rule of
// docs/spec/playlists.md the UI carries.
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import App from "../App";
import type { LibraryStatus, QueueView, SongRow } from "../api";
import type { PlaylistNode, PlaylistView } from "./api";

const { invoke, open, save, listeners } = vi.hoisted(() => ({
  invoke: vi.fn(),
  open: vi.fn(),
  save: vi.fn(),
  listeners: new Map<string, Set<(e: { payload: unknown }) => void>>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: (e: { payload: unknown }) => void) => {
    if (!listeners.has(name)) listeners.set(name, new Set());
    listeners.get(name)!.add(handler);
    return () => listeners.get(name)!.delete(handler);
  },
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open, save }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ setTheme: async () => {} }),
}));

function emit(name: string, payload: unknown = null) {
  act(() => listeners.get(name)?.forEach((h) => h({ payload })));
}

const song = (
  id: string,
  title: string,
  over: Partial<SongRow> = {},
): SongRow => ({
  id,
  relPath: `${title}.mp3`,
  title,
  artist: "Someone",
  album: null,
  durationMs: 60_000,
  status: "present",
  cloudOnly: false,
  tagsState: "read",
  ...over,
});

const SONGS = [
  song("s1", "Alpha"),
  song("s2", "Bravo", { status: "missing" }),
  song("s3", "Charlie"),
];

const EMPTY_QUEUE: QueueView = {
  entries: [],
  currentIndex: null,
  repeat: "off",
  shuffle: false,
  canUndo: false,
  status: "stopped",
  positionMs: 0,
  current: null,
};

const open_ = (readOnly: boolean): LibraryStatus => ({
  state: "open",
  libraryId: "lib-1",
  rootFolder: "/music",
  readOnly: readOnly
    ? { reason: "openElsewhere", deviceName: "Desktop" }
    : null,
  divergence: null,
  activity: { kind: "idle" },
});

let status: LibraryStatus;
let tree: PlaylistNode[];
let view: PlaylistView;
/** What `playlist_add` with `ask` answers. */
let alreadyThere: string[];
/** Cover Songs by Playlist id, as `playlist_covers` answers. */
let covers: Record<string, string[]>;
const DELETED = { library: "lib-1", folders: [] };

beforeEach(() => {
  invoke.mockReset();
  open.mockReset();
  save.mockReset();
  listeners.clear();
  status = open_(false);
  alreadyThere = [];
  covers = { "p-mix": ["c1", "c2", "c3", "c4"] };
  tree = [
    {
      type: "folder",
      id: "f-road",
      name: "Road trips",
      children: [
        { type: "folder", id: "f-summer", name: "Summer", children: [] },
        {
          type: "playlist",
          id: "p-drive",
          name: "Drive",
          kind: "manual",
          imported: false,
          songs: 2,
        },
      ],
    },
    {
      type: "playlist",
      id: "p-mix",
      name: "Mix",
      kind: "manual",
      imported: false,
      songs: 3,
    },
  ];
  view = {
    id: "p-mix",
    name: "Mix",
    kind: "manual",
    source: "user",
    folders: [],
    canRestore: false,
    entries: SONGS.map((s, position) => ({ position, song: s })),
  };
  invoke.mockImplementation(
    async (cmd: string, args?: Record<string, unknown>) => {
      switch (cmd) {
        case "core_version":
          return "0.1.0";
        case "library_status":
          return status;
        case "queue_state":
        case "queue_play_folder":
        case "playlist_play":
        case "playlist_play_folder":
        case "queue_add":
        case "queue_play_next":
          return EMPTY_QUEUE;
        case "player_status":
          return {
            state: "stopped",
            path: null,
            positionMs: 0,
            durationMs: null,
            volume: 1,
            outputDevice: null,
          };
        case "folder_listing":
          return { rootName: "music", count: SONGS.length, subfolders: [], files: SONGS.length };
        case "folder_page":
          return SONGS;
        case "playlist_tree":
          return tree;
        case "playlist_covers":
          return (args!.ids as string[]).map((id) => ({
            id,
            covers: covers[id] ?? [],
          }));
        case "playlist_view": {
          const sort = args?.sort as {
            column: string;
            descending: boolean;
          } | null;
          if (!sort) return view;
          const entries = [...view.entries].sort((a, b) =>
            a.song.title! < b.song.title! ? 1 : -1,
          );
          return { ...view, entries };
        }
        case "playlist_add":
          if (args!.duplicates === "ask" && alreadyThere.length > 0) {
            return { outcome: "alreadyThere", songs: alreadyThere };
          }
          return { outcome: "added", added: (args!.songs as string[]).length };
        case "playlist_create":
          return "p-new";
        case "playlist_delete":
        case "playlist_delete_folder":
          return DELETED;
        case "playlist_export_folder":
          return "/out/Road trips";
        default:
          return null;
      }
    },
  );
});

const sidebar = () => screen.getByRole("complementary", { name: "Playlists" });
const calls = (cmd: string) =>
  invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

/** A DataTransfer for jsdom, which has none. */
function dataTransfer() {
  const data = new Map<string, string>();
  return {
    get types() {
      return [...data.keys()];
    },
    setData: (type: string, value: string) => data.set(type, value),
    getData: (type: string) => data.get(type) ?? "",
    effectAllowed: "all",
    dropEffect: "none",
  };
}

async function openMix() {
  render(<App />);
  await userEvent.click(
    await within(sidebar()).findByRole("link", { name: "Mix" }),
  );
  return screen.findByRole("table", { name: "Mix" });
}

describe("Playlists sidebar", () => {
  it("shows folders (nested, folders first) and Playlists; folders open and close", async () => {
    render(<App />);
    const playlists = await within(sidebar()).findByRole("tree", {
      name: "Playlists",
    });
    const top = within(playlists).getAllByRole("treeitem");
    expect(top.map((t) => t.getAttribute("aria-level"))).toEqual(["1", "1"]);
    expect(
      within(sidebar()).queryByRole("link", { name: "Drive" }),
    ).not.toBeInTheDocument();

    await userEvent.click(
      within(sidebar()).getByRole("button", { name: "Road trips folder" }),
    );
    const inside = within(sidebar()).getAllByRole("treeitem");
    expect(inside.map((t) => t.textContent)).toEqual([
      expect.stringContaining("Road trips"),
      expect.stringContaining("Summer"),
      expect.stringContaining("Drive"),
      expect.stringContaining("Mix"),
    ]);
  });

  it("makes a New Playlist and opens it", async () => {
    render(<App />);
    await userEvent.click(
      within(sidebar()).getByRole("button", { name: "New playlist" }),
    );
    const dialog = screen.getByRole("dialog", { name: "New playlist" });
    await userEvent.type(
      within(dialog).getByRole("textbox", { name: "Name" }),
      "Late night{Enter}",
    );
    expect(calls("playlist_create")).toEqual([
      { folder: null, name: "Late night", songs: [] },
    ]);
    await waitFor(() =>
      expect(calls("playlist_view")).toContainEqual({
        id: "p-new",
        sort: null,
      }),
    );
  });

  it("makes a folder inside a folder from its menu", async () => {
    render(<App />);
    await userEvent.click(
      await within(sidebar()).findByRole("button", {
        name: "More for Road trips",
      }),
    );
    await userEvent.click(
      screen.getByRole("menuitem", { name: "New folder…" }),
    );
    await userEvent.type(
      screen.getByRole("textbox", { name: "Name" }),
      "Winter{Enter}",
    );
    expect(calls("playlist_create_folder")).toEqual([
      { parent: "f-road", name: "Winter" },
    ]);
  });

  it("plays or shuffle-plays a folder", async () => {
    render(<App />);
    await userEvent.click(
      await within(sidebar()).findByRole("button", {
        name: "More for Road trips",
      }),
    );
    await userEvent.click(
      screen.getByRole("menuitem", { name: "Shuffle play" }),
    );
    expect(calls("playlist_play_folder")).toEqual([
      { id: "f-road", shuffle: true },
    ]);
  });

  it("reloads when Playlists change", async () => {
    render(<App />);
    await within(sidebar()).findByRole("link", { name: "Mix" });
    tree = [
      ...tree,
      {
        type: "playlist",
        id: "p-2",
        name: "Imported one",
        kind: "manual",
        imported: true,
        songs: 0,
      },
    ];
    emit("playlists-changed");
    expect(
      await within(sidebar()).findByRole("link", { name: "Imported one" }),
    ).toBeInTheDocument();
  });

  it("moves a Playlist into a folder by dragging it there", async () => {
    render(<App />);
    const mix = await within(sidebar()).findByRole("link", { name: "Mix" });
    const folder = within(sidebar()).getByRole("button", {
      name: "Road trips folder",
    });
    const dt = dataTransfer();
    fireEvent.dragStart(mix.parentElement!, { dataTransfer: dt });
    fireEvent.dragOver(folder.parentElement!, { dataTransfer: dt });
    fireEvent.drop(folder.parentElement!, { dataTransfer: dt });
    await waitFor(() =>
      expect(calls("playlist_move")).toEqual([
        { id: "p-mix", folder: "f-road", index: Number.MAX_SAFE_INTEGER },
      ]),
    );
  });

  it("asks before deleting a folder with contents; Move contents out is the default; Undo puts it back", async () => {
    render(<App />);
    await userEvent.click(
      await within(sidebar()).findByRole("button", {
        name: "More for Road trips",
      }),
    );
    await userEvent.click(screen.getByRole("menuitem", { name: "Delete…" }));
    const dialog = screen.getByRole("dialog", { name: "Delete Road trips?" });
    expect(
      within(dialog).getByText(/1 playlist and 1 folder/),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByRole("button", { name: "Move contents out" }),
    ).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    expect(calls("playlist_delete_folder")).toEqual([
      { id: "f-road", how: "moveContentsOut" },
    ]);

    // The Queue's toast region is a status too, so find this toast by its text.
    const toast = (
      await screen.findByText("Deleted Road trips")
    ).closest<HTMLElement>('[role="status"]')!;
    await userEvent.click(within(toast).getByRole("button", { name: "Undo" }));
    expect(calls("playlist_undo_delete")).toEqual([{ deleted: DELETED }]);
  });

  it("can delete everything in a folder", async () => {
    render(<App />);
    await userEvent.click(
      await within(sidebar()).findByRole("button", {
        name: "More for Road trips",
      }),
    );
    await userEvent.click(screen.getByRole("menuitem", { name: "Delete…" }));
    await userEvent.click(
      screen.getByRole("button", { name: "Delete everything" }),
    );
    expect(calls("playlist_delete_folder")).toEqual([
      { id: "f-road", how: "deleteEverything" },
    ]);
  });

  it("deletes a single Playlist with an Undo toast, no question asked", async () => {
    render(<App />);
    await userEvent.click(
      await within(sidebar()).findByRole("button", { name: "More for Mix" }),
    );
    await userEvent.click(screen.getByRole("menuitem", { name: "Delete" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(calls("playlist_delete")).toEqual([{ id: "p-mix" }]);
    expect(
      await screen.findByRole("button", { name: "Undo" }),
    ).toBeInTheDocument();
  });

  it("exports a Playlist as .m3u8 where the user chooses", async () => {
    save.mockResolvedValue("/out/Mix.m3u8");
    render(<App />);
    await userEvent.click(
      await within(sidebar()).findByRole("button", { name: "More for Mix" }),
    );
    await userEvent.click(screen.getByRole("menuitem", { name: "Export…" }));
    await waitFor(() =>
      expect(calls("playlist_export")).toEqual([
        { id: "p-mix", path: "/out/Mix.m3u8" },
      ]),
    );
    expect(save.mock.calls[0][0]).toMatchObject({ defaultPath: "Mix.m3u8" });
  });

  it("exports a folder as one file per Playlist or as one combined playlist", async () => {
    open.mockResolvedValue("/out");
    save.mockResolvedValue("/out/all.m3u8");
    render(<App />);
    const more = await within(sidebar()).findByRole("button", {
      name: "More for Road trips",
    });

    await userEvent.click(more);
    await userEvent.click(screen.getByRole("menuitem", { name: "Export…" }));
    expect(
      screen.getByRole("checkbox", { name: "Keep duplicates" }),
    ).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Export…" }));
    await waitFor(() =>
      expect(calls("playlist_export_folder")).toEqual([
        { id: "f-road", dir: "/out" },
      ]),
    );

    await userEvent.click(more);
    await userEvent.click(screen.getByRole("menuitem", { name: "Export…" }));
    await userEvent.click(
      screen.getByRole("radio", { name: "One combined playlist" }),
    );
    await userEvent.click(
      screen.getByRole("checkbox", { name: "Keep duplicates" }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Export…" }));
    await waitFor(() =>
      expect(calls("playlist_export_folder_combined")).toEqual([
        { id: "f-road", path: "/out/all.m3u8", keepDuplicates: true },
      ]),
    );
  });

  it("refuses changes in a read-only Library", async () => {
    status = open_(true);
    render(<App />);
    await waitFor(() =>
      expect(
        within(sidebar()).getByRole("button", { name: "New playlist" }),
      ).toBeDisabled(),
    );
    await userEvent.click(
      within(sidebar()).getByRole("button", { name: "More for Mix" }),
    );
    expect(screen.getByRole("menuitem", { name: "Delete" })).toBeDisabled();
    expect(screen.getByRole("menuitem", { name: "Play" })).toBeEnabled();
    expect(screen.getByRole("menuitem", { name: "Export…" })).toBeEnabled();
  });
});

describe("Playlists tab", () => {
  const main = () => screen.getByRole("main");

  async function openTab() {
    render(<App />);
    await userEvent.click(
      within(screen.getByRole("navigation", { name: "Library" })).getByRole(
        "link",
        { name: "Playlists" },
      ),
    );
    return within(main()).findByRole("list", { name: "Playlists" });
  }

  it("shows a card per Playlist and folder, with artwork, name and Song count", async () => {
    const grid = await openTab();
    const cards = within(grid).getAllByRole("listitem");
    expect(cards.map((c) => c.textContent)).toEqual([
      expect.stringContaining("Road trips1 playlist · 2 songs"),
      expect.stringContaining("Mix3 songs"),
    ]);
    // Only the Playlists in view are asked for covers, folders never.
    await waitFor(() =>
      expect(calls("playlist_covers")).toEqual([{ ids: ["p-mix"] }]),
    );
    const mix = cards[1];
    await waitFor(() =>
      expect(mix.querySelectorAll(".pl-collage .pl-collage-cell")).toHaveLength(
        4,
      ),
    );
    await waitFor(() =>
      expect(calls("song_artwork")).toEqual(
        expect.arrayContaining([{ id: "c1" }, { id: "c4" }]),
      ),
    );
    expect(cards[0].querySelector(".pl-folder-art")).not.toBeNull();
    // Laid out by the same responsive grid as the Albums grid.
    expect(grid).toHaveClass("tile-grid");
    expect(grid.querySelector<HTMLElement>(".tile-grid-row")!.style.gridTemplateColumns).toMatch(
      /^repeat\(5, minmax\(0(px)?, 1fr\)\)$/,
    );
    // The sidebar keeps its tree.
    expect(
      within(sidebar()).getByRole("tree", { name: "Playlists" }),
    ).toBeInTheDocument();
  });

  it("shows one cover alone when a Playlist has fewer than four Albums", async () => {
    covers = { "p-mix": ["c1"] };
    const grid = await openTab();
    await waitFor(() => expect(calls("playlist_covers")).toHaveLength(1));
    const mix = within(grid).getAllByRole("listitem")[1];
    expect(mix.querySelector(".pl-collage")).toBeNull();
    expect(mix.querySelector(".tile-art")).not.toBeNull();
  });

  it("opens a folder's cards, with a way back, and opens a Playlist from its card", async () => {
    const grid = await openTab();
    await userEvent.click(
      within(grid).getByRole("link", { name: /Road trips/ }),
    );
    const inside = await within(main()).findByRole("list", {
      name: "Road trips",
    });
    expect(
      within(main()).getByRole("heading", { level: 1, name: "Road trips" }),
    ).toBeInTheDocument();
    expect(
      within(inside)
        .getAllByRole("listitem")
        .map((c) => c.textContent),
    ).toEqual([
      expect.stringContaining("Summer"),
      expect.stringContaining("Drive"),
    ]);
    await userEvent.click(
      within(
        within(main()).getByRole("navigation", { name: "Folders" }),
      ).getByRole("link", { name: "Playlists" }),
    );
    const top = await within(main()).findByRole("list", { name: "Playlists" });
    await userEvent.click(within(top).getByRole("link", { name: /Mix/ }));
    expect(await screen.findByRole("table", { name: "Mix" })).toBeInTheDocument();
  });

  it("keeps each item's menu on its card, by button or right-click", async () => {
    const grid = await openTab();
    await userEvent.click(
      within(grid).getByRole("button", { name: "More for Mix" }),
    );
    expect(
      screen.getAllByRole("menuitem").map((m) => m.textContent),
    ).toEqual(["Play", "Shuffle play", "Rename…", "Move to…", "Export…", "Delete"]);
    await userEvent.click(screen.getByRole("menuitem", { name: "Rename…" }));
    const name = screen.getByRole("textbox", { name: "Name" });
    await userEvent.clear(name);
    await userEvent.type(name, "Mixed{Enter}");
    expect(calls("playlist_rename")).toEqual([{ id: "p-mix", name: "Mixed" }]);

    fireEvent.contextMenu(
      within(grid).getByRole("link", { name: /Road trips/ }),
    );
    await userEvent.click(screen.getByRole("menuitem", { name: "Shuffle play" }));
    expect(calls("playlist_play_folder")).toEqual([
      { id: "f-road", shuffle: true },
    ]);
  });
});

describe("Adding Songs", () => {
  // Files opens with the root folder expanded, so its Songs show.
  beforeEach(() => localStorage.setItem("files.expanded", JSON.stringify({ "lib-1": [""] })));

  it("drops Songs onto a Playlist in the sidebar, asking about ones already there", async () => {
    alreadyThere = ["s1"];
    render(<App />);
    await userEvent.click(
      within(screen.getByRole("navigation", { name: "Library" })).getByRole(
        "link",
        { name: "Files" },
      ),
    );
    const row = await screen.findByRole("gridcell", { name: "Alpha" });
    const mix = within(sidebar()).getByRole("link", { name: "Mix" });
    const dt = dataTransfer();
    fireEvent.dragStart(row.parentElement!, { dataTransfer: dt });
    fireEvent.dragOver(mix.parentElement!, { dataTransfer: dt });
    fireEvent.drop(mix.parentElement!, { dataTransfer: dt });

    const ask = await screen.findByRole("dialog", { name: "Already in Mix" });
    expect(calls("playlist_add")).toEqual([
      { id: "p-mix", songs: ["s1"], duplicates: "ask" },
    ]);
    expect(
      within(ask).getByRole("button", { name: "Add anyway" }),
    ).toBeInTheDocument();
    await userEvent.click(within(ask).getByRole("button", { name: "Skip" }));
    expect(calls("playlist_add")[1]).toEqual({
      id: "p-mix",
      songs: ["s1"],
      duplicates: "skip",
    });
  });

  it("offers Add to Playlist… on a selection, with recent Playlists and New Playlist", async () => {
    render(<App />);
    await userEvent.click(
      within(screen.getByRole("navigation", { name: "Library" })).getByRole(
        "link",
        { name: "Files" },
      ),
    );
    await userEvent.click(await screen.findByRole("gridcell", { name: "Alpha" }));
    fireEvent.click(screen.getByRole("gridcell", { name: "Charlie" }), {
      metaKey: true,
    });
    fireEvent.contextMenu(screen.getByRole("gridcell", { name: "Charlie" }));
    // Two Songs: the row menu offers only Add to Playlist….
    expect(screen.queryByRole("menuitem", { name: "Show song details" })).toBeNull();
    await userEvent.click(
      screen.getByRole("menuitem", { name: "Add to playlist…" }),
    );

    const menu = await screen.findByRole("dialog", { name: "Add to playlist" });
    expect(
      within(menu).getByText("Add 2 songs to playlist"),
    ).toBeInTheDocument();
    expect(
      within(menu).getByRole("menuitem", { name: "New playlist…" }),
    ).toBeInTheDocument();
    await userEvent.click(
      await within(menu).findByRole("menuitem", { name: /Drive/ }),
    );
    await waitFor(() =>
      expect(calls("playlist_add")).toEqual([
        { id: "p-drive", songs: ["s1", "s3"], duplicates: "ask" },
      ]),
    );
    expect(
      await screen.findByText("Added 2 songs to Drive"),
    ).toBeInTheDocument();

    // Drive is now the recent one.
    fireEvent.contextMenu(screen.getByRole("gridcell", { name: "Alpha" }));
    await userEvent.click(
      screen.getByRole("menuitem", { name: "Add to playlist…" }),
    );
    const again = await screen.findByRole("dialog", {
      name: "Add to playlist",
    });
    await waitFor(() =>
      expect(
        within(again)
          .getAllByRole("menuitem")
          .map((m) => m.textContent),
      ).toEqual([expect.stringContaining("Drive"), "New playlist…"]),
    );
  });

  it("saves the Queue as a Playlist", async () => {
    const base = invoke.getMockImplementation()!;
    invoke.mockImplementation(
      async (cmd: string, args?: Record<string, unknown>) =>
        cmd === "queue_state"
          ? {
              ...EMPTY_QUEUE,
              entries: [
                {
                  id: "e1",
                  song: "s1",
                  artist: null,
                  origin: { type: "user" },
                },
              ],
            }
          : base(cmd, args),
    );
    render(<App />);
    await userEvent.click(screen.getByRole("tab", { name: /^Queue/ }));
    const button = await screen.findByRole("button", {
      name: "Save queue as playlist",
    });
    await waitFor(() => expect(button).toBeEnabled());
    await userEvent.click(button);
    await userEvent.type(
      screen.getByRole("textbox", { name: "Name" }),
      "Tonight{Enter}",
    );
    expect(calls("playlist_from_queue")).toEqual([
      { name: "Tonight", folder: null },
    ]);
  });
});

describe("A Playlist page", () => {
  it("shows Songs in hand order, Missing ones greyed and marked", async () => {
    const table = await openMix();
    const rows = within(table).getAllByRole("row").slice(1);
    expect(
      rows.map((r) => r.querySelector("[role=cell]")!.textContent),
    ).toEqual(["Alpha", "Bravo (missing)", "Charlie"]);
    expect(rows[1]).toHaveAttribute("data-status", "missing");
  });

  it("plays from a Song in the order shown", async () => {
    await openMix();
    await userEvent.dblClick(screen.getByRole("cell", { name: "Charlie" }));
    expect(calls("playlist_play")).toEqual([
      { id: "p-mix", sort: null, start: 2, shuffle: false },
    ]);
    await userEvent.click(screen.getByRole("button", { name: "Shuffle play" }));
    expect(calls("playlist_play")[1]).toEqual({
      id: "p-mix",
      sort: null,
      start: 0,
      shuffle: true,
    });
  });

  it("sorts the view only, until Apply this order", async () => {
    const table = await openMix();
    await userEvent.click(within(table).getByRole("button", { name: "Title" }));
    expect(calls("playlist_view").at(-1)).toEqual({
      id: "p-mix",
      sort: { column: "title", descending: false },
    });
    expect(calls("playlist_apply_order")).toEqual([]);
    expect(
      within(table).getByRole("columnheader", { name: /Title/ }),
    ).toHaveAttribute("aria-sort", "ascending");

    await userEvent.click(
      screen.getByRole("button", { name: "Apply this order" }),
    );
    expect(calls("playlist_apply_order")).toEqual([
      { id: "p-mix", sort: { column: "title", descending: false } },
    ]);
    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: "Apply this order" }),
      ).not.toBeInTheDocument(),
    );
  });

  it("cycles a column through ascending, descending and hand order", async () => {
    const table = await openMix();
    const title = within(table).getByRole("button", { name: "Title" });
    await userEvent.click(title);
    await userEvent.click(within(table).getByRole("button", { name: /Title/ }));
    expect(
      within(table).getByRole("columnheader", { name: /Title/ }),
    ).toHaveAttribute("aria-sort", "descending");
    await userEvent.click(within(table).getByRole("button", { name: /Title/ }));
    expect(
      within(table).getByRole("columnheader", { name: /Title/ }),
    ).not.toHaveAttribute("aria-sort");
  });

  it("offers Restore previous order once an order was applied", async () => {
    view = { ...view, canRestore: true };
    await openMix();
    await userEvent.click(
      screen.getByRole("button", { name: "Restore previous order" }),
    );
    expect(calls("playlist_restore_order")).toEqual([{ id: "p-mix" }]);
  });

  it("reorders by dragging rows, in hand order only", async () => {
    const table = await openMix();
    const [alpha, charlie] = ["Alpha", "Charlie"].map(
      (n) => within(table).getByRole("cell", { name: n }).parentElement!,
    );
    const dt = dataTransfer();
    fireEvent.dragStart(charlie, { dataTransfer: dt });
    fireEvent.dragOver(alpha, { dataTransfer: dt });
    fireEvent.drop(alpha, { dataTransfer: dt });
    await waitFor(() =>
      expect(calls("playlist_move_entries")).toEqual([
        { id: "p-mix", positions: [2], before: 0 },
      ]),
    );
  });

  it("queues one row or the selection, in the order shown, from the row menu", async () => {
    await openMix();
    fireEvent.contextMenu(screen.getByRole("cell", { name: "Charlie" }));
    await userEvent.click(
      screen.getByRole("menuitem", { name: "Add to queue" }),
    );
    expect(calls("queue_add")).toEqual([{ songs: ["s3"] }]);
    expect(
      await screen.findByText("Added 1 song to the queue"),
    ).toBeInTheDocument();

    await userEvent.click(screen.getByRole("cell", { name: "Charlie" }));
    fireEvent.click(screen.getByRole("cell", { name: "Alpha" }), {
      metaKey: true,
    });
    fireEvent.contextMenu(screen.getByRole("cell", { name: "Alpha" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Play next" }));
    expect(calls("queue_play_next")).toEqual([{ songs: ["s1", "s3"] }]);
    expect(
      await screen.findByText("Playing 2 songs next"),
    ).toBeInTheDocument();
  });

  it("plays from a row and removes it from the row menu, which is the Song menu", async () => {
    await openMix();
    const charlie = () => screen.getByRole("cell", { name: "Charlie" });
    fireEvent.contextMenu(charlie());
    const names = screen.getAllByRole("menuitem").map((i) => i.textContent);
    expect(names).toContain("Go to artist");
    expect(names.at(-1)).toBe("Remove from playlist");
    await userEvent.click(screen.getByRole("menuitem", { name: "Play" }));
    expect(calls("playlist_play")).toEqual([
      expect.objectContaining({ id: "p-mix", start: 2, shuffle: false }),
    ]);
    fireEvent.contextMenu(charlie());
    await userEvent.click(
      screen.getByRole("menuitem", { name: "Remove from playlist" }),
    );
    expect(calls("playlist_remove_entries")).toEqual([
      { id: "p-mix", positions: [2] },
    ]);
  });

  it("removes Songs with Delete, by their place in the hand order", async () => {
    const table = await openMix();
    const bravo = within(table).getByRole("cell", {
      name: /Bravo.*missing/,
    }).parentElement!;
    bravo.focus();
    await userEvent.keyboard("{Delete}");
    expect(calls("playlist_remove_entries")).toEqual([
      { id: "p-mix", positions: [1] },
    ]);
  });
});
