// Drag to reorder the todo list (SortableJS), on top of the ↑/↓ buttons that
// work without it. The library's fingerprinted URL comes from the list
// (data-sortable), and import() loads it once per page.

// Each list's setup, as a promise of whether drag works on it, so a list is
// set up once and its handles are shown only once it can be dragged.
const setups = new WeakMap();
// The library, once loaded, to release lists htmx removes.
let Sortable;

// Set up the list `elt` is in or holds, then show its handles, which start
// hidden since they mean nothing without this script. Runs for whatever htmx
// loads: the page, the list swapped in after an add or a move, or a single
// item swapped in after ticking it off (whose handle needs showing too).
async function setUp(elt) {
  const inside = elt.closest("ul[data-sortable]");
  const lists = inside ? [inside] : [...elt.querySelectorAll("ul[data-sortable]")];
  for (const list of lists) {
    if (!setups.has(list)) {
      setups.set(list, create(list));
    }
    if (await setups.get(list)) {
      for (const handle of list.querySelectorAll("[data-handle]")) {
        handle.hidden = false;
      }
    }
  }
}

// Whether drag now works on `list`. If the library can't load, no: the
// handles stay hidden and ↑/↓ still work.
async function create(list) {
  try {
    ({ default: Sortable } = await import(list.dataset.sortable));
    Sortable.create(list, { handle: "[data-handle]", animation: 150, onEnd: save });
    return true;
  } catch (err) {
    console.error("drag to reorder unavailable:", err);
    return false;
  }
}

// After a drop, post the new order; the server answers with the list.
function save(event) {
  if (event.oldIndex === event.newIndex) return;
  const order = [...event.to.children]
    .map((li) => li.dataset.id)
    .filter(Boolean)
    .join(",");
  htmx.ajax("POST", "/todos/order", {
    values: { order },
    target: "#todos",
    swap: "outerHTML",
  });
}

htmx.onLoad(setUp);
// A swap replaces the <details> holding a todo's sub-tasks, which would
// close it: reopen the ones that were open (the server opens the one acted
// on).
let opened = [];
htmx.on("htmx:beforeSwap", () => {
  opened = [...document.querySelectorAll("#todos details[open]")].map((d) => d.id);
});
htmx.on("htmx:afterSwap", () => {
  for (const id of opened) document.getElementById(id)?.setAttribute("open", "");
});
// Sortable keeps every list it set up; release one htmx swaps out.
htmx.on("htmx:beforeCleanupElement", (event) => {
  Sortable?.get(event.detail.elt)?.destroy();
});
// Arriving by a boosted link, this module can run after htmx has already
// fired its load event for the new page, so set up what's there now too.
setUp(document.body);
