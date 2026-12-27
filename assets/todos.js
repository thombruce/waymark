// Drag to reorder the todo list (SortableJS), on top of the ↑/↓ buttons that
// work without it. htmx.onLoad runs for the page and for every swap, so each
// list htmx swaps in is set up again. The library's fingerprinted URL comes
// from the list (data-sortable), and import() loads it once per page.
htmx.onLoad(async (elt) => {
  const lists = elt.matches("ul[data-sortable]")
    ? [elt]
    : [...elt.querySelectorAll("ul[data-sortable]")];
  for (const list of lists) {
    const { default: Sortable } = await import(list.dataset.sortable);
    // The handles mean nothing without this script, so they start hidden.
    for (const handle of list.querySelectorAll("[data-handle]")) {
      handle.hidden = false;
    }
    Sortable.create(list, {
      handle: "[data-handle]",
      animation: 150,
      onEnd: (event) => {
        if (event.oldIndex === event.newIndex) return;
        const order = [...list.children].map((li) => li.dataset.id).join(",");
        htmx.ajax("POST", "/todos/order", {
          values: { order },
          target: "#todos",
          swap: "outerHTML",
        });
      },
    });
  }
});
