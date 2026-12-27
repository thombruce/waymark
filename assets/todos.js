// Drag to reorder the todo list (SortableJS), on top of the ↑/↓ buttons that
// work without it. The library's fingerprinted URL comes from the list
// (data-sortable), and import() loads it once per page.

// Lists already set up, so a list isn't set up twice.
const ready = new WeakSet();

// Set up the list `elt` is in or holds, and show its handles, which start
// hidden since they mean nothing without this script. Runs for whatever htmx
// loads: the page, the list swapped in after an add or a move, or a single
// item swapped in after ticking it off (whose handle needs showing too).
async function setUp(elt) {
  const inside = elt.closest("ul[data-sortable]");
  const lists = inside ? [inside] : [...elt.querySelectorAll("ul[data-sortable]")];
  for (const list of lists) {
    if (!ready.has(list)) {
      // Marked before the await, so a second call meanwhile skips it.
      ready.add(list);
      try {
        const { default: Sortable } = await import(list.dataset.sortable);
        Sortable.create(list, { handle: "[data-handle]", animation: 150, onEnd: save });
      } catch (err) {
        // No drag, then: the handles stay hidden and ↑/↓ still work.
        console.error("drag to reorder unavailable:", err);
        continue;
      }
    }
    for (const handle of list.querySelectorAll("[data-handle]")) {
      handle.hidden = false;
    }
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
// Arriving by a boosted link, this module can run after htmx has already
// fired its load event for the new page, so set up what's there now too.
setUp(document.body);
