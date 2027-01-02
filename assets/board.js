// Drag cards between the board's columns (SortableJS), on top of each
// card's buttons, which work without it. A drop posts the move as a button
// would (/board/{id}/move, `to` the column), and htmx swaps the board in
// its answer. The library's fingerprinted URL comes from the columns
// (data-sortable), and import() loads it once per page.

const made = new WeakMap();

// Make the columns in `elt` draggable: the page, or a board htmx swapped in.
async function setUp(elt) {
  const columns = elt.querySelectorAll("#board ul[data-column]");
  if (!columns.length) return;
  let Sortable;
  try {
    ({ default: Sortable } = await import(columns[0].dataset.sortable));
  } catch (err) {
    console.error("dragging cards unavailable:", err);
    return;
  }
  for (const column of columns) {
    if (made.has(column)) continue;
    made.set(column, Sortable.create(column, {
      group: "board",
      // Only across columns: order within one is the list's.
      sort: false,
      animation: 150,
      // A card's link and buttons still click; history (a repeating todo's
      // ticked copy, no id) doesn't move.
      filter: "a, button, [data-history]",
      preventOnFilter: false,
      onAdd(event) {
        const id = event.item.dataset.id;
        htmx.ajax("POST", `/board/${id}/move`, {
          target: "#board",
          swap: "outerHTML",
          values: { to: event.to.dataset.column },
        });
      },
    }));
  }
}

// A move that fails (refused: its message goes to the status line; or the
// network) leaves a dragged card where it was dropped, unsaved: reload the
// board so it's back where it is.
const isMove = (event) => /^\/board\/\d+\/move$/.test(event.detail.requestConfig?.path ?? "");
for (const failure of ["htmx:responseError", "htmx:sendError"]) {
  document.addEventListener(failure, (event) => {
    if (!isMove(event)) return;
    htmx.ajax("GET", "/board", { target: "#board", select: "#board", swap: "outerHTML" });
  });
}

// A board htmx swaps out is released, as Sortable otherwise keeps it.
document.addEventListener("htmx:beforeCleanupElement", (event) => {
  const sortable = made.get(event.target);
  if (sortable) {
    sortable.destroy();
    made.delete(event.target);
  }
});

htmx.onLoad(setUp);
setUp(document);
