// Drag to reorder the todo list (SortableJS), on top of the ↑/↓ buttons that
// work without it: the list's todos, and each todo's sub-tasks within it
// (a ul[data-sortable][data-parent]; nothing moves between lists). The
// library's fingerprinted URL comes from the list (data-sortable), and
// import() loads it once per page.

// Each list's setup, as a promise of whether drag works on it, so a list is
// set up once and its handles are shown only once it can be dragged.
const setups = new WeakMap();
// The library, once loaded, to release lists htmx removes.
let Sortable;

// The handles a list drags by: its own rows', not its sub-lists'.
const handleOf = (list) => (list.dataset.parent ? '[data-handle="sub"]' : '[data-handle="list"]');

// Set up the list `elt` is in and the lists it holds, then show their
// handles, which start hidden since they mean nothing without this script.
// Runs for whatever htmx loads: the page, the list swapped in after an add
// or a move, or a single item swapped in (after a tick, or a todo with its
// sub-tasks), whose handles need showing too.
async function setUp(elt) {
  const inside = elt.closest("ul[data-sortable]");
  const lists = [...(inside ? [inside] : []), ...elt.querySelectorAll("ul[data-sortable]")];
  for (const list of lists) {
    if (!setups.has(list)) {
      setups.set(list, create(list));
    }
    if (await setups.get(list)) {
      for (const handle of list.querySelectorAll(`:scope > li > ${handleOf(list)}`)) {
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
    Sortable.create(list, {
      handle: handleOf(list),
      animation: 150,
      onEnd(event) {
        save(event);
        // After this drop has finished: destroying inside it would cut it short.
        setTimeout(release);
      },
    });
    return true;
  } catch (err) {
    console.error("drag to reorder unavailable:", err);
    return false;
  }
}

// After a drop, post the new order; the server answers with the list, or
// for sub-tasks with their todo's item.
function save(event) {
  if (event.oldIndex === event.newIndex) return;
  const order = [...event.to.children]
    .map((li) => li.dataset.id)
    .filter(Boolean)
    .join(",");
  const parent = event.to.dataset.parent ?? "";
  htmx.ajax("POST", "/todos/order", {
    values: { order, parent },
    target: parent ? `#todo-${parent}` : "#todos",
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
// Sortable keeps every list it set up; release one htmx swaps out. But
// not while another list is being dragged: SortableJS's drag state is
// shared, so destroying any list ends that drag too (unsaved, though it
// looks done). Those wait for the drag to end.
const doomed = [];
htmx.on("htmx:beforeCleanupElement", (event) => {
  const sortable = Sortable?.get(event.detail.elt);
  if (!sortable) return;
  if (Sortable.active && Sortable.active !== sortable) doomed.push(sortable);
  else sortable.destroy();
});
function release() {
  for (const sortable of doomed.splice(0)) sortable.destroy();
}
// Arriving by a boosted link, this module can run after htmx has already
// fired its load event for the new page, so set up what's there now too.
setUp(document.body);
