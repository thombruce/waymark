// The map on /map (Leaflet, with OpenStreetMap's tiles), above the day's
// list, which works without it: a pin per place in the list
// (li[data-lat]), its popup the place's todos. The slider steps through the
// days by setting the date and submitting the form, which htmx answers by
// swapping the list (#map-day); the pins are redrawn from it. Leaflet's and
// its stylesheet's fingerprinted URLs come from the map's data attributes.

// Each map box's setup, as a promise of its Leaflet map and pin layer (or
// null if Leaflet couldn't load: the list still works).
const maps = new WeakMap();

const TILES = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";
const CREDIT =
  '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a> contributors';

function view(box) {
  if (!maps.has(box)) maps.set(box, create(box));
  return maps.get(box);
}

async function create(box) {
  try {
    if (!window.L) await load(box);
    box.hidden = false;
    const map = L.map(box);
    L.tileLayer(TILES, { maxZoom: 19, attribution: CREDIT }).addTo(map);
    const [s, w, n, e] = box.dataset.bounds.split(",").map(Number);
    map.fitBounds([[s, w], [n, e]], { padding: [32, 32], maxZoom: 15 });
    return { map, pins: L.layerGroup().addTo(map) };
  } catch (err) {
    console.error("map unavailable:", err);
    box.hidden = true;
    return null;
  }
}

// Leaflet's stylesheet and script (a classic script: it sets window.L),
// added once to the head, which boosted swaps leave alone.
function load(box) {
  const css = document.createElement("link");
  css.rel = "stylesheet";
  css.href = box.dataset.leafletCss;
  document.head.append(css);
  return new Promise((resolve, reject) => {
    const script = document.createElement("script");
    script.src = box.dataset.leaflet;
    script.onload = resolve;
    script.onerror = () => reject(new Error(`couldn't load ${script.src}`));
    document.head.append(script);
  });
}

// Pins coloured by the theme: overdue in the error colour, due in the link
// colour, any-time ones quieter.
function style(when) {
  const token = (name) =>
    getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  const colour = {
    overdue: token("--color-error"),
    due: token("--color-link"),
    any: token("--color-muted"),
  }[when];
  return {
    radius: 9,
    color: colour,
    weight: 2,
    fillColor: colour,
    fillOpacity: when === "any" ? 0.25 : 0.7,
  };
}

// Bring the controls and pins in line with the day's list; `announce` after
// a step, so the status line says what changed. A control being used keeps
// its value: an answer to an earlier step mustn't pull it back.
async function update(announce) {
  const day = document.getElementById("map-day");
  const heading = document.getElementById("map-heading")?.textContent;
  // A failed step swaps in only its message: nothing to follow.
  if (!day || !heading) return;
  const date = document.getElementById("day");
  const slider = document.getElementById("day-slider");
  const places = day.querySelectorAll("li[data-lat]");
  if (date !== document.activeElement) date.value = day.dataset.day;
  slider.max = day.dataset.last;
  if (slider !== document.activeElement) {
    slider.value = day.dataset.offset;
    slider.setAttribute("aria-valuetext", heading);
  }
  // Nothing to scrub through: one day.
  slider.hidden = day.dataset.last === "0";
  if (announce) {
    const count = places.length === 1 ? "1 place" : `${places.length} places`;
    document.getElementById("map-status").textContent = `${heading}: ${count}`;
  }
  const box = document.getElementById("map");
  const shown = box && (await view(box));
  if (!shown) return;
  shown.pins.clearLayers();
  for (const place of places) {
    // The place's name and todos, without the list item around them.
    const popup = document.createElement("div");
    popup.append(...[...place.children].map((child) => child.cloneNode(true)));
    L.circleMarker([Number(place.dataset.lat), Number(place.dataset.lon)], style(place.dataset.when))
      .bindPopup(popup)
      .addTo(shown.pins);
  }
}

// Submit the form once input settles for `ms`: a drag or typed date sends
// one request (and one announcement), not one per step or keystroke.
let pending;
function submitSoon(ms) {
  clearTimeout(pending);
  pending = setTimeout(() => document.getElementById("day-form")?.requestSubmit(), ms);
}

// A step of the slider: the day that many days after the span's first, at
// once in the date field and the slider's spoken value, then the form, which
// htmx sends (replacing any step still on its way).
function step(event) {
  const day = document.getElementById("map-day");
  if (!day?.dataset.from) return;
  const date = new Date(`${day.dataset.from}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() + Number(event.target.value));
  const iso = date.toISOString().slice(0, 10);
  document.getElementById("day").value = iso;
  event.target.setAttribute("aria-valuetext", iso);
  submitSoon(150);
}

// The page, or the day's list swapped in.
htmx.onLoad((elt) => {
  if (elt.id === "map-day") update(true);
  else if (elt.querySelector?.("#map-day")) setUp();
});

function setUp() {
  const slider = document.getElementById("day-slider");
  if (!slider || slider.dataset.ready) return;
  slider.dataset.ready = "true";
  slider.addEventListener("input", step);
  // Chrome fires change for each part of a date typed: wait for a pause.
  document.getElementById("day").addEventListener("change", () => submitSoon(600));
  update(false);
}

// Leaflet keeps a map until told; release one htmx swaps out.
htmx.on("htmx:beforeCleanupElement", (event) => {
  const box = event.detail.elt;
  maps.get(box)?.then((shown) => shown?.map.remove());
  maps.delete(box);
});
// Arriving by a boosted link, this module can run after htmx has already
// fired its load event for the new page, so set up what's there now too.
if (document.getElementById("map-day")) setUp();
